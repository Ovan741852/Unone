//! The world's GPU textures by asset id, and which of them stay resident.
use std::{cell::RefCell, collections::{BTreeMap, BTreeSet, HashMap}, sync::Arc};

use wgpu::util::DeviceExt;
use unone_engine::{
    Geometry3DAddress, Geometry3DFilter, PresentationResourceInput, ShaderMaterialDefinition, ShaderTextureSource, SpriteResourcePlan,
    SpriteResourcePlanUpdate, WorldSnapshot,
};

use crate::{Package, gpu_code::{GpuDevice, Group}, package::{PackageFile, is_arriving}, asset_groups::{AssetGroups, Fetched}, beside::{Allowance, Beside}, sprite_resources::{Budget, Resources, TextureCatalog, next_epoch}};
use super::{Gpu, R, Stats, assets::indexed_texture, material_samplers::MaterialSamplers, scene_copy::SceneCopy, texture_decode::{PixelTexture, Pixels, read_texture}};

/// A decoded picture: its size, GPU bytes and pixels, which one over the budget comes without.
type Decoded = ((u32, u32), u64, Option<PixelTexture>);

/// How a mesh or an effect part reads its picture; sprites read it nearest and clamped.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Sampling {
    pub(super) filter: Geometry3DFilter,
    pub(super) address: Geometry3DAddress,
}

impl Sampling {
    fn key(self) -> u8 {
        u8::from(self.filter == Geometry3DFilter::Linear) | u8::from(self.address == Geometry3DAddress::Repeat) << 1
    }
}

/// An uploaded picture: its bind group for sprites, and what another sampling needs.
struct Uploaded {
    group: Arc<wgpu::BindGroup>,
    view: wgpu::TextureView,
    rows: wgpu::Buffer,
}

/// Texture bytes kept for pictures nothing draws with at the moment. The frames
/// of an animation take turns; without this each would be decoded every time.
const IDLE_BYTES: u64 = 64 << 20;

/// Uploaded textures by asset id, with what each costs.
pub(super) struct Textures {
    /// The texture, its sampler and its row order, which every textured pipeline binds.
    layout: Group,
    catalog: TextureCatalog,
    /// Bind groups of the resident textures.
    bound: BTreeMap<String, Arc<wgpu::BindGroup>>,
    /// Each resident texture and its row order, for another sampling.
    views: BTreeMap<String, (wgpu::TextureView, wgpu::Buffer)>,
    /// Resident textures as meshes and effects read them; the empty id is plain white.
    sampled: HashMap<(String, u8), Arc<wgpu::BindGroup>>,
    materials: MaterialSamplers,
    /// GPU bytes of each resident texture.
    bytes: BTreeMap<String, u64>,
    /// GPU bytes of every texture whose size is known, resident or not.
    estimates: BTreeMap<String, u64>,
    /// Width and height of every texture whose size is known (image particles
    /// size by the image's aspect ratio).
    dims: BTreeMap<String, (u32, u32)>,
    /// Mesh atlases. Meshes hold their own bind groups, so these stay resident.
    pinned: BTreeSet<String>,
    /// Resident textures nothing needs now, with the sync that last needed them.
    idle: BTreeMap<String, u64>,
    /// How many bytes of them stay after the next frame: IDLE_BYTES, or none when the system is short of memory.
    idle_limit: u64,
    turn: u64,
    ahead: Option<Beside<R<Decoded>>>,
    /// Whether the game goes on without a picture that is not decoded yet.
    patient: bool,
    /// What this frame still gives to uploads of pictures that can wait.
    allowance: Allowance,
    /// Pictures asked for before the app had downloaded them, until they are resident. What reads one is not drawn.
    coming: BTreeSet<String>,
    /// Those the frame would have drawn.
    missed: RefCell<BTreeSet<String>>,
}

impl Textures {
    /// The bind group layout of a texture, its sampler and its row order.
    pub(super) fn create_layout(device: &GpuDevice) -> Group {
        device.group(
            "native-texture",
            &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(16),
                    },
                    count: None,
                },
                ],
        )
    }

    pub(super) fn new(layout: Group, catalog: TextureCatalog) -> Self {
        Self {
            layout,
            catalog,
            bound: BTreeMap::new(),
            views: BTreeMap::new(),
            sampled: HashMap::new(),
            materials: MaterialSamplers::default(),
            bytes: BTreeMap::new(),
            estimates: BTreeMap::new(),
            dims: BTreeMap::new(),
            pinned: BTreeSet::new(),
            idle: BTreeMap::new(),
            idle_limit: IDLE_BYTES,
            turn: 0,
            ahead: None,
            patient: false,
            allowance: Allowance::default(),
            coming: BTreeSet::new(),
            missed: RefCell::default(),
        }
    }

    pub(super) fn layout(&self) -> &Group {
        &self.layout
    }

    /// The bind group of resident texture `id`.
    pub(super) fn bind_group(&self, id: &str) -> Option<&Arc<wgpu::BindGroup>> {
        self.bound.get(id)
    }

    /// Every resident texture's bind group by id.
    pub(super) fn bind_groups(&self) -> &BTreeMap<String, Arc<wgpu::BindGroup>> {
        &self.bound
    }

    /// Width and height of every texture whose size is known.
    pub(super) fn dims(&self) -> &BTreeMap<String, (u32, u32)> {
        &self.dims
    }

    /// The atlas `texture_id` of a mesh loading from the package, uploaded and
    /// pinned the first time a mesh names it. Many frame meshes may share one
    /// atlas, so each declared texture has a single bind group.
    pub(super) fn mesh_atlas(&mut self, gpu: &Gpu, index: &HashMap<&str, &serde_json::Value>, texture_id: &str, package: &Package) -> R<Arc<wgpu::BindGroup>> {
        if let Some(shared) = self.bound.get(texture_id) {
            return Ok(shared.clone());
        }
        let texture = indexed_texture(index, texture_id)?;
        let bytes = package.get(&format!(
            "content/{}",
            texture["source"].as_str().ok_or("TEXTURE_SOURCE_MISSING")?
        ))?;
        let (group, bytes, size) = load_texture(gpu.device(), gpu.queue(), &self.layout, &bytes, u64::MAX)
            .map_err(|error| format!("{error}; asset={}", texture["id"]))?;
        let Uploaded { group, view, rows } = group.ok_or("NATIVE_TEXTURE_BUDGET_PENDING")?;
        self.views.insert(texture_id.to_owned(), (view, rows));
        self.bound.insert(texture_id.to_owned(), group.clone());
        self.bytes.insert(texture_id.to_owned(), bytes);
        self.estimates.insert(texture_id.to_owned(), bytes);
        self.dims.insert(texture_id.to_owned(), size);
        self.pinned.insert(texture_id.to_owned());
        Ok(group)
    }

    /// Whether pictures that are missing from now on are decoded beside the frames, and drawn once they are there. A game
    /// that has begun would rather show one a moment later than stand still; what a tool draws has to be whole.
    pub(super) fn wait_for_pictures(&mut self, wait: bool) {
        self.patient = !wait;
    }

    /// Every picture on the GPU.
    pub(super) fn resident(&self) -> impl Iterator<Item = &wgpu::Texture> + Clone {
        self.views.values().map(|(view, _)| view.texture())
    }

    /// Drops what the decoder is at; who still wants it asks again.
    pub(super) fn stop_decoding(&mut self) {
        self.ahead = None;
    }

    fn is_coming(&self, id: &str) -> bool {
        self.coming.contains(id) && !self.bound.contains_key(id)
    }

    /// Whether picture `id`, which this frame would draw, is still on its way from the app or the decoder.
    pub(super) fn coming(&self, id: &str) -> bool {
        let coming = self.is_coming(id);
        if coming { self.missed.borrow_mut().insert(id.to_owned()); }
        coming
    }

    /// The files of the pictures the last frame would have drawn if they had been there.
    #[cfg(any(embedded, test))]
    pub(super) fn missed(&self) -> Vec<String> {
        self.missed.borrow().iter().filter_map(|id| self.catalog.texture_source(id).ok()).map(|source| format!("content/{source}")).collect()
    }

    /// Upload texture `id` unless it is resident. Some(bytes) when it is
    /// resident within `max_bytes`; None while it is over them or on its way.
    fn ensure(&mut self, gpu: &Gpu, package: &Package, id: &str, max_bytes: u64) -> R<Option<u64>> {
        // Always validate kind/id, including an asset already owned by a mesh.
        let source = self.catalog.texture_source(id)?;
        if self.estimates.get(id).is_some_and(|bytes| *bytes > max_bytes) {return Ok(None);}
        if self.bound.contains_key(id) {return Ok(self.bytes.get(id).copied().filter(|bytes| *bytes <= max_bytes));}
        let path = format!("content/{source}");
        if self.patient && let Some(fetched) = self.fetch(gpu, package, id, &path, max_bytes)? {
            if matches!(fetched, Fetched::Later) {
                self.coming.insert(id.into());
            }
            return Ok(if let Fetched::Ready(bytes) = fetched { Some(bytes) } else { None });
        }
        let bytes = match package.get(&path) {
            Err(error) if is_arriving(&error) => {
                self.coming.insert(id.into());
                return Ok(None);
            }
            bytes => bytes?,
        };
        let loaded = load_texture(gpu.device(), gpu.queue(), &self.layout, &bytes, max_bytes)?;
        Ok(self.keep(id, loaded))
    }

    /// Decode the pictures of `ids` that are not resident on every core at once, and upload them: a scene opens with
    /// dozens, and one after another they are most of what the player waits for. A picture that cannot be read is
    /// left to `ensure`, which says why.
    fn ensure_together(&mut self, gpu: &Gpu, package: &Package, ids: &BTreeSet<String>) {
        if self.patient { return; }
        let missing: Vec<(&str, PackageFile)> = ids.iter().filter(|id| !self.bound.contains_key(*id) && !self.coming.contains(*id)).filter_map(|id| {
            let source = self.catalog.texture_source(id).ok()?;
            Some((id.as_str(), package.file(&format!("content/{source}")).ok()?))
        }).collect();
        if missing.len() < 2 { return; }
        for group in missing.chunks(16) { // so many wait as pixels at once
            let decoded = crate::beside::share(group, |(_, file)| decode(gpu.device(), gpu.queue(), &file.read()?, u64::MAX));
            for ((id, _), decoded) in group.iter().zip(decoded) {
                let Ok((size, bytes, texture)) = decoded else { continue };
                let texture = texture.map(|texture| bind(gpu.device(), &self.layout, &texture, "native-texture-bind-group"));
                self.keep(id, (texture, bytes, size));
            }
        }
    }

    /// `ensure` for a picture that can wait: it is decoded on another thread and uploaded in a later frame.
    fn ensure_soon(&mut self, gpu: &Gpu, package: &Package, id: &str, max_bytes: u64) -> R<Fetched> {
        if self.bound.contains_key(id) || self.estimates.get(id).is_some_and(|bytes| *bytes > max_bytes) {
            return self.ensure_now(gpu, package, id, max_bytes);
        }
        let path = format!("content/{}", self.catalog.texture_source(id)?);
        match self.fetch(gpu, package, id, &path, max_bytes)? {
            Some(fetched) => Ok(fetched),
            None => self.ensure_now(gpu, package, id, max_bytes),
        }
    }

    /// Picture `id` from the threads beside the frames: later until one has decoded it and a frame has time to upload it.
    /// None without a thread.
    fn fetch(&mut self, gpu: &Gpu, package: &Package, id: &str, path: &str, max_bytes: u64) -> R<Option<Fetched>> {
        let ahead = self.ahead.get_or_insert_with(|| Beside::new("unone-pictures"));
        if !ahead.available() {
            return Ok(None);
        }
        if self.allowance.is_spent() {
            return Ok(Some(Fetched::Later));
        }
        let decoded = ahead.take(id, || {
            let (file, device, queue) = (package.file(path)?, gpu.device().clone(), gpu.queue().clone());
            Ok(Box::new(move || decode(&device, &queue, &file.read()?, max_bytes)))
        })?;
        let (size, bytes, texture) = match decoded {
            None => return Ok(Some(Fetched::Later)),
            Some(Err(error)) if is_arriving(&error) => {
                self.coming.insert(id.into());
                return Ok(Some(Fetched::Later));
            }
            Some(decoded) => decoded?,
        };
        let texture = texture.filter(|_| bytes <= max_bytes);
        let texture = texture.map(|texture| self.allowance.spend(|| bind(gpu.device(), &self.layout, &texture, "native-texture-bind-group")));
        Ok(Some(self.keep(id, (texture, bytes, size)).map_or(Fetched::OverBudget, Fetched::Ready)))
    }

    /// `ensure`, telling a picture that is still on its way from one over the budget.
    fn ensure_now(&mut self, gpu: &Gpu, package: &Package, id: &str, max_bytes: u64) -> R<Fetched> {
        Ok(match self.ensure(gpu, package, id, max_bytes)? {
            Some(bytes) => Fetched::Ready(bytes),
            None if self.is_coming(id) => Fetched::Later,
            None => Fetched::OverBudget,
        })
    }

    /// A picture that arrived while the game runs is decoded beside it like a held group's, not within a frame.
    fn ensure_needed(&mut self, gpu: &Gpu, package: &Package, id: &str) -> R<()> {
        if self.is_coming(id) { self.ensure_soon(gpu, package, id, u64::MAX)?; } else { self.ensure(gpu, package, id, u64::MAX)?; }
        if self.bound.contains_key(id) { self.coming.remove(id); }
        Ok(())
    }

    /// Note a loaded texture's cost and size, and hold it unless it was over the budget.
    fn keep(&mut self, id: &str, (texture, bytes, size): (Option<Uploaded>, u64, (u32, u32))) -> Option<u64> {
        self.estimates.insert(id.into(), bytes);
        self.dims.insert(id.into(), size);
        let texture = texture?;
        self.views.insert(id.into(), (texture.view, texture.rows));
        self.bound.insert(id.into(), texture.group);
        self.bytes.insert(id.into(), bytes);
        Some(bytes)
    }

    /// Keep the textures in `needed` and, within IDLE_BYTES, the others needed most recently.
    fn retain(&mut self, needed: &BTreeSet<String>) {
        self.turn += 1;
        self.coming.retain(|id| needed.contains(id));
        self.missed.get_mut().clear();
        let turn = self.turn;
        self.idle.retain(|id, _| !needed.contains(id));
        for id in self.bound.keys().filter(|id| !needed.contains(*id)) {
            if !self.idle.contains_key(id) { self.idle.insert(id.clone(), turn); }
        }
        let limit = std::mem::replace(&mut self.idle_limit, IDLE_BYTES);
        if self.idle_bytes() <= limit { return; }
        let kept = recent(&self.idle, &self.bytes, limit);
        let gone: BTreeSet<String> = self.idle.keys().filter(|id| !kept.contains(*id)).cloned().collect();
        self.idle.retain(|id, _| kept.contains(id));
        self.bound.retain(|id, _| !gone.contains(id));
        self.views.retain(|id, _| !gone.contains(id));
        self.sampled.retain(|(id, _), _| !gone.contains(id));
        self.materials.retain_assets(|id| !gone.contains(id));
        self.bytes.retain(|id, _| !gone.contains(id));
    }

    /// The next frame keeps only what it needs. Returns the bytes of the others.
    pub(super) fn let_go_of_idle(&mut self) -> u64 {
        self.idle_limit = 0;
        self.idle_bytes()
    }

    fn idle_bytes(&self) -> u64 {
        self.idle.keys().filter_map(|id| self.bytes.get(id)).sum()
    }

    /// Resident texture `id` read as `sampling` says, or white without an id. None when it is not resident.
    pub(super) fn sampled(&mut self, gpu: &Gpu, id: Option<&str>, sampling: Sampling) -> Option<Arc<wgpu::BindGroup>> {
        let key = (id.unwrap_or_default().to_owned(), sampling.key());
        if let Some(group) = self.sampled.get(&key) {
            return Some(group.clone());
        }
        let group = match id {
            None => solid_texture(gpu, &self.layout, [255; 4]),
            Some(id) => {
                let (view, rows) = self.views.get(id)?;
                texture_group(gpu.device(), &self.layout, view, rows, sampling, Some("native-sampled-texture"))
            }
        };
        self.sampled.insert(key, group.clone());
        Some(group)
    }

    /// Bring the data textures materials read to this frame's.
    pub(super) fn sync_data(&mut self, gpu: &Gpu, s: &WorldSnapshot, stats: &mut Stats) {
        self.materials.sync(gpu, s, stats);
    }

    /// Keep a copy of the picture for materials that read it, or let it go.
    pub(super) fn keep_scene_copy(&mut self, gpu: &Gpu, wanted: bool) {
        self.materials.keep_scene_copy(gpu, wanted);
    }

    pub(super) fn scene_copy(&self) -> Option<&SceneCopy> {
        self.materials.scene_copy()
    }

    /// Group 3 of a material with samplers.
    pub(super) fn material_group(&mut self, gpu: &Gpu, material: &ShaderMaterialDefinition) -> R<Arc<wgpu::BindGroup>> {
        let views = &self.views;
        self.materials.group(gpu, material, |id| views.get(id).map(|(view, rows)| (view, rows)))
    }
}

/// Which textures stay resident: the sprite resource plan's, held asset groups', visible sprites',
/// projected geometry's, heightfields', particles' and the pinned mesh atlases. Only the
/// plan's managed sprites count against its budget.
pub(super) struct TextureResidency {
    resources: Resources,
    plan_revision: Option<u64>,
    plan: Vec<SpriteResourcePlan>,
    /// Images particles have used; they stay resident like scene-declared art
    /// while the particle registry still names them (see `note_particles`).
    particle: BTreeSet<String>,
    groups: AssetGroups,
}

impl TextureResidency {
    pub(super) fn new(budget: Budget, groups: AssetGroups) -> Self {
        Self { resources: Resources::new(next_epoch(), budget), plan_revision: None, plan: Vec::new(), particle: BTreeSet::new(), groups }
    }

    /// The game's asset group requests; their revision tells what this renderer already has.
    pub(super) fn groups_mut(&mut self) -> &mut AssetGroups {
        &mut self.groups
    }

    pub(super) fn plan_revision(&self) -> Option<u64> {
        self.plan_revision
    }

    /// Upload incoming demand before retiring outgoing owners. What nothing
    /// needs any more stays while the idle textures fit IDLE_BYTES.
    pub(super) fn sync(&mut self, gpu: &Gpu, textures: &mut Textures, s: &WorldSnapshot, update: SpriteResourcePlanUpdate, package: &Package) -> R<()> {
        if let Some(plan) = update.resources {self.plan = plan;}
        self.plan_revision = Some(update.revision);
        self.note_particles(s);
        textures.allowance.renew();
        textures.ensure_together(gpu, package, &self.groups.missing_at_start());
        self.groups.advance(package, |id, limit, soon| match soon {
            true => textures.ensure_soon(gpu, package, id, limit),
            false => textures.ensure_now(gpu, package, id, limit),
        })?;
        self.resources.reconcile(&self.plan, |id, limit| textures.ensure(gpu, package, id, limit));
        let needed = self.needed(&textures.pinned, s);
        textures.ensure_together(gpu, package, &needed);
        for id in &needed {textures.ensure_needed(gpu, package, id)?;}
        textures.retain(&needed);
        Ok(())
    }

    /// Add the images live particles draw with. An image used before stays
    /// between bursts while an effect of the particle registry names it; once
    /// the registry no longer does (a scene load or patch replaced it) it goes
    /// with its last live particle. The images of an effect over the UI come
    /// with the registry: its first burst may be any frame of the game.
    fn note_particles(&mut self, s: &WorldSnapshot) {
        if !self.particle.is_empty() {
            let declared: BTreeSet<&str> = s.particle_effects.values()
                .flat_map(|effect| &effect.emitters)
                .filter_map(|emitter| emitter.texture.as_deref())
                .collect();
            self.particle.retain(|id| declared.contains(id.as_str()));
        }
        let over_ui = s.particle_effects.values()
            .filter(|effect| effect.layer == unone_engine::ParticleLayer::Overlay)
            .flat_map(|effect| &effect.emitters)
            .filter_map(|emitter| emitter.texture.as_ref());
        for id in over_ui {
            if !self.particle.contains(id) {self.particle.insert(id.clone());}
        }
        self.particle.extend(s.particles.iter().filter_map(|p| p.texture.clone()));
    }

    /// The textures resident after this sync: the plan's ready ones, the
    /// `pinned` mesh atlases and what visible sprites, projected geometry,
    /// heightfields and particles draw with. A heightfield builds its mesh
    /// from its texture on every new revision, so the texture stays while the
    /// heightfield does.
    fn needed(&self, pinned: &BTreeSet<String>, s: &WorldSnapshot) -> BTreeSet<String> {
        let mut needed = self.resources.ready_assets();
        needed.extend(pinned.iter().cloned());
        needed.extend(self.groups.pictures().cloned());
        for entity in s.entities.values().filter(|e| self.resources.drawable(e)) {
            if let Some(sprite) = &entity.sprite && sprite.visible {needed.insert(sprite.asset.clone());}
        }
        needed.extend(s.projected_geometry.values().map(|batch| batch.texture.clone()));
        needed.extend(s.heightfields.values().map(|field| field.definition().texture.clone()));
        needed.extend(self.particle.iter().cloned());
        needed.extend(s.geometry3d.values().filter_map(|mesh| mesh.texture.clone()));
        let materials = s.geometry3d.values().filter_map(|mesh| s.shader_materials.get(mesh.material.shader.as_deref()?));
        needed.extend(materials.flat_map(|material| material.samplers.values()).filter_map(|sampler| match &sampler.source {
            Some(ShaderTextureSource::Asset(id)) => Some(id.clone()),
            _ => None,
        }));
        needed.extend(s.fx_kinds.values().flat_map(|kind| kind.parts.values()).filter_map(|part| part.texture.clone()));
        needed
    }

    /// Whether the entity's sprite may draw: managed appearances only once ready.
    pub(super) fn drawable(&self, entity: &unone_engine::EntitySnapshot) -> bool {
        self.resources.drawable(entity)
    }

    pub(super) fn submitted(&mut self, s: &WorldSnapshot, scene_drawn: bool) {
        self.resources.submitted(s, scene_drawn);
    }

    pub(super) fn feedback(&mut self, s: &WorldSnapshot) -> PresentationResourceInput {
        PresentationResourceInput { image_groups: self.groups.receipts(), ..self.resources.feedback(s) }
    }

    pub(super) fn report(&self, textures: &Textures) -> serde_json::Value {
        serde_json::json!({"resident_textures":textures.bound.len(),"resident_rgba_bytes_estimate":textures.bytes.values().sum::<u64>(),
            "mesh_pinned_textures":textures.pinned.len(),"unused_sprite_cache_entries":textures.idle.len(),"unused_sprite_cache_bytes":textures.idle_bytes(),
            "prepared":self.resources.report(),"groups":self.groups.report(),"known_image_size_entries":textures.estimates.len(),
            "managed_sprite_budget":{"max_bytes":self.resources.budget().max_bytes,"max_entries":self.resources.budget().max_entries},
            "managed_budget_excludes":"ordinary unprepared sprites, mesh/projected/UI owners and temporary incoming/outgoing overlap",
            "scope":"native world texture owners; excludes UI encoded images, render targets and driver/in-flight allocations",
            "readiness":"texture upload commands queued in current renderer epoch; submitted appearance requires successful surface draw submission"})
    }
}

/// The most recently needed of `idle` that fit `limit` bytes together.
fn recent(idle: &BTreeMap<String, u64>, bytes: &BTreeMap<String, u64>, limit: u64) -> BTreeSet<String> {
    let mut order: Vec<_> = idle.iter().collect();
    order.sort_by_key(|(_, turn)| std::cmp::Reverse(**turn));
    let mut used = 0;
    order.into_iter()
        .take_while(|(id, _)| { used += bytes.get(*id).copied().unwrap_or(0); used <= limit })
        .map(|(id, _)| id.clone()).collect()
}

fn texture_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    view: &wgpu::TextureView,
    rows: &wgpu::Buffer,
    sampling: Sampling,
    label: Option<&str>,
) -> Arc<wgpu::BindGroup> {
    let filter = match sampling.filter {
        Geometry3DFilter::Nearest => wgpu::FilterMode::Nearest,
        Geometry3DFilter::Linear => wgpu::FilterMode::Linear,
    };
    let address = match sampling.address {
        Geometry3DAddress::Clamp => wgpu::AddressMode::ClampToEdge,
        Geometry3DAddress::Repeat => wgpu::AddressMode::Repeat,
    };
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        mag_filter: filter, min_filter: filter, address_mode_u: address, address_mode_v: address, ..Default::default()
    });
    Arc::new(device.create_bind_group(&wgpu::BindGroupDescriptor {
        label, layout,
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(view) },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&sampler) },
            wgpu::BindGroupEntry { binding: 2, resource: rows.as_entire_binding() },
        ],
    }))
}

/// What draws read a picture with, sampled nearest. `label` names it for graphics debuggers.
fn bind(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, PixelTexture { texture, bottom_row_first }: &PixelTexture, label: &str) -> Uploaded {
    let rows = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("texture-rows"), usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_SRC,
        contents: bytemuck::cast_slice(&[f32::from(u8::from(*bottom_row_first)), 0., 0., 0.]),
    });
    let view = texture.create_view(&Default::default());
    let nearest = Sampling { filter: Geometry3DFilter::Nearest, address: Geometry3DAddress::Clamp };
    Uploaded { group: texture_group(device, layout, &view, &rows, nearest, Some(label)), view, rows }
}

/// A 1x1 texture of one colour.
pub(super) fn solid_texture(gpu: &Gpu, layout: &wgpu::BindGroupLayout, rgba: [u8; 4]) -> Arc<wgpu::BindGroup> {
    let texture = Pixels::rgba((1, 1), rgba.to_vec()).texture(gpu.device(), gpu.queue(), "native-solid-texture");
    bind(gpu.device(), layout, &texture, "native-solid-texture-bind-group").group
}

/// A picture as the GPU has it, unless it is over `max_bytes`. On any thread.
fn decode(device: &wgpu::Device, queue: &wgpu::Queue, bytes: &[u8], max_bytes: u64) -> R<Decoded> {
    let (size, byte_length, pixels) = read_texture(bytes, device.features(), max_bytes, device.limits().max_texture_dimension_2d)?;
    Ok((size, byte_length, pixels.map(|pixels| pixels.texture(device, queue, "native-texture"))))
}

/// Decode and upload a texture within `max_bytes`: its bind group (None while
/// over budget), GPU byte length and size.
fn load_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    layout: &wgpu::BindGroupLayout,
    bytes: &[u8],
    max_bytes:u64,
) -> R<(Option<Uploaded>,u64,(u32,u32))> {
    let (size, byte_length, texture) = decode(device, queue, bytes, max_bytes)?;
    Ok((texture.map(|texture| bind(device, layout, &texture, "native-texture-bind-group")), byte_length, size))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::TextureResidency;
    use crate::sprite_resources::Budget;

    fn snapshot() -> unone_engine::WorldSnapshot {
        unone_engine::EngineRuntime::load_source("native-textures", "main.luau", "return {start=function()end,update=function()end}", None)
            .unwrap().observe()
    }

    #[test]
    fn a_heightfield_keeps_its_texture_resident_while_it_exists() {
        let residency = TextureResidency::new(Budget::default(), crate::asset_groups::AssetGroups::none());
        let mut s = snapshot();
        let field = unone_engine::Heightfield::new(unone_engine::HeightfieldDefinition {
            width: 2, depth: 2, heights: vec![0.; 4], cell_size: 1.,
            origin: unone_engine::Vec3 { x: 0., y: 0., z: 0. }, texture: "texture://ground".into(),
        }).unwrap();
        s.heightfields.insert("terrain".into(), field);
        // Nothing else draws with the texture; the next revision rebuilds from it.
        assert!(residency.needed(&BTreeSet::new(), &s).contains("texture://ground"));
        s.heightfields.clear();
        assert!(!residency.needed(&BTreeSet::new(), &s).contains("texture://ground"));
    }

    #[test]
    fn idle_textures_stay_newest_first_within_the_limit() {
        let map = |rows: &[(&str, u64)]| rows.iter().map(|(id, n)| ((*id).to_owned(), *n)).collect::<std::collections::BTreeMap<_, _>>();
        let bytes = map(&[("walk1", 40), ("walk2", 40), ("old", 40)]);
        let kept = super::recent(&map(&[("walk1", 9), ("walk2", 8), ("old", 1)]), &bytes, 100);
        assert_eq!(kept, BTreeSet::from(["walk1".to_owned(), "walk2".to_owned()]));
    }

    #[test]
    fn particle_images_stay_between_bursts_until_the_registry_drops_their_effect() {
        let effect: unone_engine::ParticleDefinition = serde_json::from_value(serde_json::json!({"version": 1, "duration_frames": 1,
            "emitters": [{"id": "sparks", "count": 1, "interval_frames": 1, "lifetime_frames": 10, "size_start": 1, "size_end": 1,
                "color_start": [1, 1, 1, 1], "color_end": [1, 1, 1, 0], "texture": "texture://spark"}]})).unwrap();
        let over_ui = unone_engine::ParticleDefinition { layer: unone_engine::ParticleLayer::Overlay, ..effect.clone() };
        let spark = unone_engine::ParticleSnapshot {
            id: "p".into(), instance: "i".into(), emitter: "sparks".into(), position: unone_engine::Vec3 { x: 0., y: 0., z: 0. },
            size: 1., color: [1.; 4], rotation: 0., sprite_shape: unone_engine::ParticleSpriteShape::Diamond,
            texture: Some("texture://spark".into()), uv: None, uv_next: None, frame_blend: 0., erosion: None, additive: false,
            layer: unone_engine::ParticleLayer::World,
        };
        let mut residency = TextureResidency::new(Budget::default(), crate::asset_groups::AssetGroups::none());
        let mut resident = |s: &unone_engine::WorldSnapshot| {
            residency.note_particles(s);
            residency.needed(&BTreeSet::new(), s).contains("texture://spark")
        };
        let mut s = snapshot();
        s.particle_effects = unone_engine::Shared::new(std::collections::BTreeMap::from([("burst".to_owned(), effect)]));
        s.particles = vec![spark];
        assert!(resident(&s));
        s.particles.clear();
        assert!(resident(&s), "kept between bursts while the registry declares the effect");
        s.particle_effects = Default::default();
        assert!(!resident(&s), "a registry without the effect releases its image");
        s.particle_effects = unone_engine::Shared::new(std::collections::BTreeMap::from([("burst".to_owned(), over_ui)]));
        assert!(resident(&s), "an effect over the UI has its image before it first plays");
    }
}
