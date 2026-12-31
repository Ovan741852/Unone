//! The 3D world: instance, entity and heightfield batches of the meshes,
//! particles, lighting and the camera, prepared and drawn each frame.
use std::{collections::BTreeMap, sync::Arc};

use unone_engine::{Camera3DData, WorldSnapshot};

use crate::{lod::View, particles::Particles};
use super::{
    clock::GpuClock,
    Gpu, R, Stats, stats::Phase,
    batches::{Batch, Batches, LodCache, RECORD_BYTES, entity_instance},
    gpu::FrameTargets,
    meshes::Meshes,
    scene2d::Scene2d,
    scene_copy::SceneCopy,
    scene_pass::ScenePass,
    textures::Textures,
};

pub(super) struct World3d {
    pass: ScenePass,
    /// Primitives with a material start from white rather than their grey;
    /// the sky binds it too.
    white_texture: Arc<wgpu::BindGroup>,
    /// .hdr data assets by id, decoded when lighting.environment names one.
    environment_sources: BTreeMap<String, Vec<u8>>,
    meshes: Meshes,
    batches: Batches,
    /// Packed mesh-entity records per asset, retained between frames.
    entity_records: BTreeMap<String, Vec<u8>>,
    lod_cache: BTreeMap<String, LodCache>,
    particles: Particles,
    lod_enabled: bool,
    /// The presentation report's rows for this frame's batches.
    rows: serde_json::Value,
    last_view: Option<View>,
    last_particle: Option<(u64, View)>,
}

impl World3d {
    pub(super) fn new(pass: ScenePass, meshes: Meshes, particles: Particles, environment_sources: BTreeMap<String, Vec<u8>>, white_texture: Arc<wgpu::BindGroup>) -> Self {
        Self {
            pass,
            white_texture,
            environment_sources,
            meshes,
            batches: Batches::default(),
            entity_records: BTreeMap::new(),
            lod_cache: BTreeMap::new(),
            particles,
            lod_enabled: true,
            rows: serde_json::json!([]),
            last_view: None,
            last_particle: None,
        }
    }

    pub(super) fn set_lod_enabled(&mut self, enabled: bool) {
        self.lod_enabled = enabled;
    }

    /// This frame's batch rows for the presentation report.
    pub(super) fn rows(&self) -> &serde_json::Value {
        &self.rows
    }

    /// [tan(fov / 2), aspect, near, far] of the last 3D view, for AO and fog.
    pub(super) fn lens(&self) -> [f32; 4] {
        self.last_view.map_or([1., 1., 0.1, 10000.], |view| {
            let values = view.uniform();
            [values[3], values[7], values[11], values[15]]
        })
    }

    /// The world is hidden this frame: report no batches, and zero their
    /// counts so that a capture after a later frame fails before its world
    /// prepare draws no stale instances.
    pub(super) fn hide(&mut self) {
        self.batches.zero_counts();
        self.rows = serde_json::json!([]);
    }

    /// The 2D path draws no world: report no batches, but leave them as they
    /// are for a later 3D frame.
    pub(super) fn clear_rows(&mut self) {
        self.rows = serde_json::json!([]);
    }

    pub(super) fn forget_removed_heightfields(&mut self, s: &WorldSnapshot) {
        self.meshes.forget_removed_heightfields(s);
    }

    /// Prepare a 3D frame (after its sprites): heightfield and instance
    /// batches, mesh entities, particles, lighting and the camera.
    pub(super) fn prepare(&mut self, gpu: &Gpu, s: &WorldSnapshot, camera: &Camera3DData, textures: &Textures, stats: &mut Stats) -> R<()> {
        self.batches.zero_counts();
        let view = View::new(camera, gpu.aspect());
        let lod_start = std::time::Instant::now();
        let mut rows = Vec::new();
        self.prepare_heightfields(gpu, s, textures, stats, &mut rows)?;
        self.prepare_instances(gpu, s, view, stats, &mut rows)?;
        self.rows = serde_json::Value::Array(rows);
        self.lod_cache
            .retain(|id, _| s.instances3d.contains_key(id));
        stats.batched(Some(lod_start));
        self.prepare_entities(gpu, s, stats)?;
        if self.last_particle != Some((s.frame, view)) {
            let particles = crate::particles::arrived(&s.particles, |id| textures.coming(id));
            self.particles
                .prepare(gpu.device(), gpu.queue(), &particles, camera, textures.bind_groups(), textures.dims());
            stats.upload(self.particles.uploaded());
            self.last_particle = Some((s.frame, view));
        }
        self.prepare_environment(gpu, s)?;
        self.pass.lighting.update(gpu.device(), gpu.queue(), s.lighting.as_ref(), [camera.target.x as f32, camera.target.y as f32, camera.target.z as f32]);
        let values = view.uniform();
        if self.last_view != Some(view) {
            gpu.queue()
                .write_buffer(&self.pass.camera, 0, bytemuck::cast_slice(&values));
            self.last_view = Some(view);
        }
        Ok(())
    }

    /// Upload `bytes` as batch `key` of mesh `asset`, which must exist.
    fn upload_batch(&mut self, gpu: &Gpu, key: &str, asset: &str, bytes: &[u8], revision: u64, stats: &mut Stats) -> R<&mut Batch> {
        if !self.meshes.contains(asset) {
            return Err(format!("NATIVE_MESH_MISSING: {asset}"));
        }
        Ok(self.batches.upload(gpu, key, asset, bytes, revision, stats))
    }

    fn prepare_heightfields(&mut self, gpu: &Gpu, s: &WorldSnapshot, textures: &Textures, stats: &mut Stats, rows: &mut Vec<serde_json::Value>) -> R<()> {
        for (id, field) in &s.heightfields {
            if textures.coming(&field.definition().texture) { continue; }
            let asset = self.meshes.sync_heightfield(gpu.device(), id, field, textures, stats)?;
            let definition = field.definition();
            let origin = definition.origin;
            let instance = [origin.x as f32, origin.y as f32, origin.z as f32,
                0., 0., 0., 1., 1., 1., 1.];
            self.upload_batch(gpu, &format!("heightfield:{id}"), &asset, bytemuck::cast_slice(&instance), field.revision(), stats)?;
            rows.push(serde_json::json!({"id":id,"kind":"heightfield","revision":field.revision(),
                "samples":definition.heights.len(),"submitted_triangles":self.meshes.mesh(&asset).count / 3}));
        }
        Ok(())
    }

    /// Each instance batch, frustum-culled and split by level of detail.
    fn prepare_instances(&mut self, gpu: &Gpu, s: &WorldSnapshot, view: View, stats: &mut Stats, rows: &mut Vec<serde_json::Value>) -> R<()> {
        for (id, b) in &s.instances3d {
            let chain = self
                .meshes
                .lods(&b.asset)
                .filter(|_| self.lod_enabled)
                .cloned()
                .unwrap_or_default();
            let radius = self
                .meshes
                .get(&b.asset)
                .ok_or_else(|| format!("NATIVE_MESH_MISSING: {}", b.asset))?
                .radius;
            let cache = self.lod_cache.entry(id.clone()).or_insert_with(LodCache::new);
            if cache.stale(b.revision, &b.asset, view) {
                let classify_started = std::time::Instant::now();
                let distances: Vec<_> = chain.iter().map(|l| l.0).collect();
                cache.split(b.revision, &b.asset, &b.packed, view, radius, &distances);
                stats.ran_again(Phase::Classify, classify_started);
            }
            // Out of the map while its levels upload: a failed upload drops it.
            let cache = self.lod_cache.remove(id).unwrap();
            let mut counts = Vec::new();
            let mut triangles = 0;
            for (level, bytes) in cache.levels().enumerate() {
                if bytes.is_empty() {
                    counts.push(0);
                    continue;
                }
                let asset = if level == 0 { &b.asset } else { &chain[level - 1].1 };
                self.upload_batch(gpu, &format!("batch:{id}:lod:{level}"), asset, bytes, cache.generation(), stats)?.lod = level;
                counts.push(bytes.len() / RECORD_BYTES);
                triangles += self.meshes.mesh(asset).count as u64 / 3 * (bytes.len() / RECORD_BYTES) as u64;
            }
            rows.push(serde_json::json!({"id":id,"asset":b.asset,"input_instances":b.count,"frustum_candidates":counts.iter().sum::<usize>(),"lod_counts":counts,"submitted_triangles":triangles}));
            self.lod_cache.insert(id.clone(), cache);
        }
        Ok(())
    }

    /// Mesh entities draw as one instanced batch per asset and material, like
    /// instance batches: draws scale with distinct assets, not entity count.
    fn prepare_entities(&mut self, gpu: &Gpu, s: &WorldSnapshot, stats: &mut Stats) -> R<()> {
        let mut groups = std::mem::take(&mut self.entity_records);
        for records in groups.values_mut() {
            records.clear();
        }
        for e in s.entities.values() {
            if let (Some(t), Some(m)) = (&e.transform3d, &e.mesh3d) {
                if !m.visible {
                    continue;
                }
                let instance = entity_instance(t);
                let bytes: &[u8] = bytemuck::cast_slice(&instance);
                // One batch per asset and material, keyed "asset\u{1}material".
                let key = match &m.material {
                    Some(material) => format!("{}\u{1}{material}", m.asset),
                    None => m.asset.clone(),
                };
                match groups.get_mut(key.as_str()) {
                    Some(records) => records.extend_from_slice(bytes),
                    None => {
                        groups.insert(key, bytes.to_vec());
                    }
                }
            }
        }
        groups.retain(|_, records| !records.is_empty());
        for (key, records) in &groups {
            let (asset, material) = match key.split_once('\u{1}') {
                Some((asset, material)) => (asset, Some(material.to_string())),
                None => (key.as_str(), None),
            };
            self.upload_batch(gpu, &format!("entities:{key}"), asset, records, 0, stats)?.material = material;
        }
        self.pass.materials.update(gpu.device(), gpu.queue(), &s.materials);
        self.entity_records = groups;
        self.batches.drop_empty();
        Ok(())
    }

    /// Decode and bind the environment map lighting names, when it changed.
    fn prepare_environment(&mut self, gpu: &Gpu, s: &WorldSnapshot) -> R<()> {
        let wanted = s.lighting.as_ref().and_then(|lighting| lighting.environment.as_ref()).map(|environment| environment.map.as_str());
        if wanted == self.pass.lighting.environment_key() {
            return Ok(());
        }
        match wanted {
            Some(id) => {
                let bytes = self.environment_sources.get(id).ok_or_else(|| {
                    format!("NATIVE_ENVIRONMENT_MAP_INVALID: lighting.environment.map '{id}' must be a declared data asset whose source is an .hdr file")
                })?;
                let (width, height, rgb) = crate::environment::decode_hdr(bytes)?;
                let map = crate::environment::prepare(width, height, rgb);
                self.pass.lighting.set_environment(gpu.device(), gpu.queue(), Some((id, &map)));
            }
            None => self.pass.lighting.set_environment(gpu.device(), gpu.queue(), None),
        }
        Ok(())
    }

    /// Every batch into the sun's shadow map.
    fn draw_shadows(&self, encoder: &mut wgpu::CommandEncoder, clock: &GpuClock) {
        let mut pass = self.pass.lighting.begin_shadow_pass(encoder, clock.pass("shadows"));
        for b in self.batches.iter() {
            let m = self.meshes.mesh(&b.asset);
            pass.set_bind_group(1, &*m.texture, &[]);
            pass.set_vertex_buffer(0, m.vertices.slice(..));
            pass.set_vertex_buffer(1, b.instances().slice(..));
            pass.set_index_buffer(m.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..m.count, 0, 0..b.count);
        }
    }

    fn draw_sky(&self, pass: &mut wgpu::RenderPass<'_>, stats: &mut Stats) {
        pass.set_pipeline(&self.pass.sky_pipeline);
        pass.set_bind_group(0, &self.pass.camera_group, &[]);
        pass.set_bind_group(1, &*self.white_texture, &[]);
        pass.set_bind_group(2, self.pass.lighting.bind_group(), &[]);
        pass.set_bind_group(3, self.pass.materials.group(None), &[]);
        pass.draw(0..3, 0..1);
        stats.draw_uncounted(1);
    }
    fn draw_meshes(&self, pass: &mut wgpu::RenderPass<'_>, stats: &mut Stats) {
        for b in self.batches.iter() {
            let m = self.meshes.mesh(&b.asset);
            let primitive = b.asset.starts_with("mesh://primitive/");
            let texture = if primitive && b.material.is_some() { &self.white_texture } else { &m.texture };
            pass.set_bind_group(1, &**texture, &[]);
            pass.set_bind_group(3, self.pass.materials.group(b.material.as_deref()), &[]);
            pass.set_vertex_buffer(0, m.vertices.slice(..));
            pass.set_vertex_buffer(1, b.instances().slice(..));
            pass.set_index_buffer(m.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..m.count, 0, 0..b.count);
            stats.draw(b.count as u64, m.count as u64 / 3 * b.count as u64);
            stats.at_level(b.lod, b.count as u64);
        }
    }
    /// The sun's shadows, then the sky, the batches, the runtime meshes of `scene` and the particles. With `scene_visible`
    /// off (the world hidden or the declared scene pass disabled) the pass only clears. A mesh that reads the picture gets
    /// a copy of what is there before it, and the rest is drawn in a second pass.
    pub(super) fn draw(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        onto: WorldTarget<'_>,
        scene: &Scene2d,
        scene_visible: bool,
        clock: &GpuClock,
        stats: &mut Stats,
    ) {
        let lighting = &self.pass.lighting;
        if lighting.casts_shadows() && scene_visible {
            self.draw_shadows(encoder, clock);
        }
        let copy = onto.copy.filter(|_| scene_visible && scene.reads_picture());
        let mut pass = onto.begin(encoder, true, copy.is_none(), clock);
        if lighting.shows_sky() && scene_visible {
            self.draw_sky(&mut pass, stats);
        }
        pass.set_pipeline(&self.pass.mesh_pipeline);
        pass.set_bind_group(0, &self.pass.camera_group, &[]);
        pass.set_bind_group(2, lighting.bind_group(), &[]);
        if !scene_visible {
            return;
        }
        self.draw_meshes(&mut pass, stats);
        self.draw_runtime(&mut pass, scene, false, stats);
        drop(pass);
        if let Some(copy) = copy {
            copy.take(encoder, onto.view, onto.targets);
            self.draw_runtime(&mut onto.begin(encoder, false, true, clock), scene, true, stats);
        }
    }

    /// The runtime meshes, the effects and the particles before the first mesh that reads the picture, or from it on.
    fn draw_runtime(&self, pass: &mut wgpu::RenderPass<'_>, scene: &Scene2d, after: bool, stats: &mut Stats) {
        scene.draw_world(pass, after, stats, |pass, stats| {
            pass.set_bind_group(0, &self.pass.camera_group, &[]);
            self.particles.draw(pass);
            stats.draw_uncounted(self.particles.draw_calls());
        });
    }
}

/// What the world is drawn into, and what of it is read afterwards.
#[derive(Clone, Copy)]
pub(super) struct WorldTarget<'a> {
    pub(super) targets: &'a FrameTargets,
    pub(super) view: &'a wgpu::TextureView,
    pub(super) clear: wgpu::Color,
    pub(super) keep_color: bool,
    pub(super) keep_depth: bool,
    /// Where meshes that read the picture find it.
    pub(super) copy: Option<&'a SceneCopy>,
}

impl WorldTarget<'_> {
    /// The world pass, or one of its halves.
    fn begin<'e>(&self, encoder: &'e mut wgpu::CommandEncoder, first: bool, last: bool, clock: &GpuClock) -> wgpu::RenderPass<'e> {
        let color = if first { wgpu::LoadOp::Clear(self.clear) } else { wgpu::LoadOp::Load };
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("native-3d-world"),
            color_attachments: &[Some(self.targets.color(self.view, color, self.keep_color || !last))],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: self.targets.pass_depth(),
                depth_ops: Some(wgpu::Operations {
                    load: if first { wgpu::LoadOp::Clear(1.) } else { wgpu::LoadOp::Load },
                    store: if self.keep_depth || !last { wgpu::StoreOp::Store } else { wgpu::StoreOp::Discard },
                }),
                stencil_ops: None,
            }),
            timestamp_writes: clock.pass("world"),
            occlusion_query_set: None,
            multiview_mask: None,
        })
    }
}
