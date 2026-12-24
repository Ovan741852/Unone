//! The native UI surface: each leaf rasterizes into its own tile of a GPU
//! atlas, and the tiles draw in leaf order, one instanced call per run of
//! consecutive tiles on the same texture. A leaf rasters again only when its
//! fingerprint (the leaf and the surface size) changes or its tile moves:
//! the atlas side changed, or the atlas was packed again. A changing label
//! re-rasterizes and uploads its own small tile, not the whole screen.
use std::collections::BTreeMap;

use unone_engine::{UiNode, UiTree};

use super::{ensure_retained_images_supported, leaves, raster::Rasterizer};
use crate::{Package, R};

struct Texture {
    texture: wgpu::Texture,
    group: wgpu::BindGroup,
}
struct Tile {
    /// None: a window of the shared atlas at `at`. Some: a texture of its
    /// own, for a leaf larger than the atlas or one that found no room even
    /// after the atlas was packed again.
    own: Option<Texture>,
    at: [u32; 2],
    capacity: [u32; 2],
    /// The fingerprint of the leaf last rastered here.
    fingerprint: Vec<u8>,
}
struct Live<'a> {
    slot: String,
    index: usize,
    node: &'a UiNode,
    origin: [u32; 2],
    size: [u32; 2],
    /// The leaf's JSON and the surface size: what its pixels depend on.
    fingerprint: Vec<u8>,
}
pub struct Surface {
    raster: Rasterizer,
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    atlas: Option<Atlas>,
    /// Atlas rows, top to bottom; the next row starts at `top`.
    shelves: Vec<Shelf>,
    top: u32,
    /// Atlas pixels freed or outgrown since it was last packed. Packing
    /// again waits until they could hold the leaves that found no room.
    wasted: u64,
    tiles: BTreeMap<String, Tile>,
    instances: Option<wgpu::Buffer>,
    instance_bytes: u64,
    runs: Vec<Run>,
    /// The whole tree's JSON when last prepared.
    tree_key: Vec<u8>,
    size: [u32; 2],
    visible: bool,
    pub raster_ms: f64,
    pub upload_bytes: u64,
}
struct Atlas {
    texture: Texture,
    side: u32,
}
/// A row of the atlas: its top, its height, and where its next window goes.
struct Shelf {
    y: u32,
    height: u32,
    next_x: u32,
}
/// Consecutive instances drawn with one bind group: an own-texture tile's
/// slot, or None for the atlas.
struct Run {
    own: Option<String>,
    first: u32,
    count: u32,
}
/// The pixels of the stale leaves, in their order. A new page brings dozens of
/// leaves, each with its own picture to decode and scale, so the processor's
/// cores share them: a leaf depends on nothing but the read-only rasterizer.
fn raster_leaves(raster: &Rasterizer, live: &[Live], stale: &[usize], [width, height]: [u32; 2]) -> Vec<R<Vec<u8>>> {
    let one = |i: usize| {
        let item = &live[i];
        let markup = raster.node_markup(item.index, item.node, width, height)?;
        raster.rasterize(&markup, item.origin, item.size)
    };
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get()).min(stale.len());
    if workers < 2 {
        return stale.iter().map(|&i| one(i)).collect();
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let done: Vec<std::sync::OnceLock<R<Vec<u8>>>> = stale.iter().map(|_| std::sync::OnceLock::new()).collect();
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let at = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(&i) = stale.get(at) else { break };
                    let _ = done[at].set(one(i));
                }
            });
        }
    });
    done.into_iter().map(|cell| cell.into_inner().expect("every leaf was taken")).collect()
}
const INSTANCE_BYTES: u64 = 32;
impl Surface {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat, package: &Package) -> R<Self> {
        let layout = tile_layout(device);
        let pipeline = tile_pipeline(device, format, &layout);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Ok(Self {
            raster: Rasterizer::new(package)?,
            pipeline,
            layout,
            sampler,
            atlas: None,
            shelves: Vec::new(),
            top: 0,
            wasted: 0,
            tiles: BTreeMap::new(),
            instances: None,
            instance_bytes: 0,
            runs: Vec::new(),
            tree_key: Vec::new(),
            size: [0, 0],
            visible: false,
            raster_ms: 0.,
            upload_bytes: 0,
        })
    }
    fn texture(&self, device: &wgpu::Device, size: [u32; 2]) -> Texture {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("ui tiles"),
            size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ui tiles"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&texture.create_view(&Default::default())),
                },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
            ],
        });
        Texture { texture, group }
    }
    // Shelf packing with a one-pixel gutter; None when the atlas is full.
    fn allocate(&mut self, size: [u32; 2]) -> Option<[u32; 2]> {
        let side = self.atlas.as_ref()?.side;
        if size[0] > side || size[1] > side {
            return None;
        }
        for shelf in &mut self.shelves {
            if size[1] <= shelf.height && shelf.height <= size[1] * 3 / 2 + 8 && shelf.next_x + size[0] <= side {
                let at = [shelf.next_x, shelf.y];
                shelf.next_x += size[0] + 1;
                return Some(at);
            }
        }
        let height = size[1].div_ceil(4) * 4;
        if self.top + height > side {
            return None;
        }
        self.shelves.push(Shelf { y: self.top, height, next_x: size[0] + 1 });
        let at = [0, self.top];
        self.top += height + 1;
        Some(at)
    }
    /// Give every live leaf a tile; return the leaves whose tile is stale
    /// (new, moved, or rastered from another fingerprint).
    fn place(&mut self, device: &wgpu::Device, live: &[Live]) -> Vec<usize> {
        // Packing again rasters every atlas leaf anew, so it waits until the
        // space it frees could hold what found no room; a full atlas would
        // otherwise pack again on every change.
        let overflow = self.reuse_or_allocate(live);
        if overflow > 0 && self.wasted >= overflow {
            self.repack(live);
        }
        self.place_misfits(device, live);
        live.iter()
            .enumerate()
            .filter(|(_, item)| self.tiles[&item.slot].fingerprint != item.fingerprint)
            .map(|(i, _)| i)
            .collect()
    }
    /// An unchanged leaf keeps its tile, and a changed atlas leaf keeps its
    /// window while it fits; the rest get a new atlas window. A changed leaf
    /// leaving the atlas window it had wastes that window. Returns the pixels
    /// of the leaves that found no room but would fit an empty atlas.
    fn reuse_or_allocate(&mut self, live: &[Live]) -> u64 {
        let side = self.atlas.as_ref().map_or(0, |atlas| atlas.side);
        let mut overflow = 0;
        for item in live {
            if let Some(tile) = self.tiles.get(&item.slot) {
                let fits = tile.capacity[0] >= item.size[0] && tile.capacity[1] >= item.size[1];
                if tile.fingerprint == item.fingerprint || (tile.own.is_none() && fits) {
                    continue;
                }
                if tile.own.is_none() { self.wasted += area(tile.capacity); }
            }
            match self.allocate(item.size) {
                Some(at) => {
                    self.tiles.insert(item.slot.clone(), Tile { own: None, at, capacity: item.size, fingerprint: Vec::new() });
                }
                None if item.size[0] <= side && item.size[1] <= side => overflow += area(item.size),
                None => {}
            }
        }
        overflow
    }
    /// Pack the atlas again from empty with only the live leaves; tiles with
    /// a texture of their own stay.
    fn repack(&mut self, live: &[Live]) {
        self.shelves.clear();
        self.top = 0;
        self.wasted = 0;
        self.tiles.retain(|_, tile| tile.own.is_some());
        for item in live {
            if !self.tiles.contains_key(&item.slot) {
                if let Some(at) = self.allocate(item.size) {
                    self.tiles.insert(item.slot.clone(), Tile { own: None, at, capacity: item.size, fingerprint: Vec::new() });
                }
            }
        }
    }
    /// A leaf with no usable tile (larger than the atlas, or no room even
    /// after packing again) gets a texture of its own, sized to it.
    fn place_misfits(&mut self, device: &wgpu::Device, live: &[Live]) {
        for item in live {
            let usable = self.tiles.get(&item.slot).is_some_and(|tile| match tile.own {
                Some(_) => tile.capacity == item.size,
                None => tile.capacity[0] >= item.size[0] && tile.capacity[1] >= item.size[1],
            });
            if !usable {
                let own = self.texture(device, item.size);
                self.tiles.insert(item.slot.clone(), Tile { own: Some(own), at: [0, 0], capacity: item.size, fingerprint: Vec::new() });
            }
        }
    }
    /// Take a picture from the embedding app and raster the leaves showing it again.
    #[cfg(any(target_os = "ios", test))]
    pub(crate) fn set_host_image(&mut self, id: &str, bytes: &[u8]) -> bool {
        if !self.raster.set_host_image(id, bytes) { return false; }
        let name = serde_json::to_vec(id).expect("a string is JSON");
        for tile in self.tiles.values_mut() {
            if tile.fingerprint.windows(name.len()).any(|part| part == name) { tile.fingerprint.clear(); }
        }
        self.tree_key.clear();
        true
    }
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        tree: Option<&UiTree>,
        width: u32,
        height: u32,
        package: &Package,
    ) -> R<()> {
        self.raster_ms = 0.;
        self.upload_bytes = 0;
        self.visible = tree.is_some();
        let Some(tree) = tree else {
            return Ok(());
        };
        ensure_retained_images_supported(tree)?;
        let leaves = leaves(tree);
        if leaves.iter().any(|n| matches!(n, UiNode::ScrollView { .. })) {
            return Err("UI_HOST_CAPABILITY_UNSUPPORTED: scroll_view currently requires the Web scroll host; native scrolling is not implemented".into());
        }
        let limit = 8192.min(device.limits().max_texture_dimension_2d);
        let width = width.clamp(1, limit);
        let height = height.clamp(1, limit);
        let key = serde_json::to_vec(tree).map_err(|e| e.to_string())?;
        if key == self.tree_key && self.size == [width, height] {
            return Ok(());
        }
        let start = std::time::Instant::now();
        let side = width.max(height).next_power_of_two().clamp(1024, 4096.min(limit));
        self.ensure_atlas(device, side);
        let live = live_leaves(leaves, width, height)?;
        let slots: std::collections::BTreeSet<&str> = live.iter().map(|item| item.slot.as_str()).collect();
        let gone = self.tiles.iter().filter(|(slot, tile)| tile.own.is_none() && !slots.contains(slot.as_str()));
        self.wasted += gone.map(|(_, tile)| area(tile.capacity)).sum::<u64>();
        self.tiles.retain(|slot, _| slots.contains(slot.as_str()));
        let stale = self.place(device, &live);
        self.raster_tiles(queue, &live, &stale, [width, height], package)?;
        let data = self.instances_and_runs(&live, side, [width, height]);
        self.upload_instances(device, queue, &data);
        self.raster_ms = start.elapsed().as_secs_f64() * 1000.;
        self.tree_key = key;
        self.size = [width, height];
        Ok(())
    }
    /// A new atlas side starts the atlas and every tile over.
    fn ensure_atlas(&mut self, device: &wgpu::Device, side: u32) {
        if self.atlas.as_ref().is_none_or(|atlas| atlas.side != side) {
            self.atlas = Some(Atlas { texture: self.texture(device, [side, side]), side });
            self.shelves.clear();
            self.top = 0;
            self.wasted = 0;
            self.tiles.clear();
        }
    }
    /// Raster the stale leaves and upload each into its tile.
    fn raster_tiles(&mut self, queue: &wgpu::Queue, live: &[Live], stale: &[usize], size: [u32; 2], package: &Package) -> R<()> {
        for &i in stale {
            match live[i].node {
                UiNode::Image { asset, .. } => self.raster.ensure_image(package, asset)?,
                UiNode::ImageBatch { quads, .. } => {
                    for quad in quads { self.raster.ensure_image(package, &quad.asset)?; }
                }
                _ => {}
            }
        }
        for (&i, pixels) in stale.iter().zip(raster_leaves(&self.raster, live, stale, size)) {
            let (item, pixels) = (&live[i], pixels?);
            let tile = self.tiles.get_mut(&item.slot).expect("placed tile");
            let target = tile.own.as_ref().map_or(&self.atlas.as_ref().expect("atlas").texture.texture, |own| &own.texture);
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: target,
                    mip_level: 0,
                    origin: wgpu::Origin3d { x: tile.at[0], y: tile.at[1], z: 0 },
                    aspect: wgpu::TextureAspect::All,
                },
                &pixels,
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(item.size[0] * 4), rows_per_image: Some(item.size[1]) },
                wgpu::Extent3d { width: item.size[0], height: item.size[1], depth_or_array_layers: 1 },
            );
            self.upload_bytes += pixels.len() as u64;
            tile.fingerprint = item.fingerprint.clone();
        }
        Ok(())
    }
    /// Instances in leaf order (clip-space rectangle, then texture window),
    /// and the draw runs rebuilt alongside: consecutive atlas tiles share a
    /// run, and each own-texture tile is a run of its own.
    fn instances_and_runs(&mut self, live: &[Live], side: u32, size: [u32; 2]) -> Vec<f32> {
        let (fw, fh) = (f64::from(size[0]), f64::from(size[1]));
        let mut data: Vec<f32> = Vec::with_capacity(live.len() * 8);
        self.runs.clear();
        for item in live {
            let tile = &self.tiles[&item.slot];
            let (texture_size, at) = match &tile.own {
                Some(_) => (tile.capacity, [0, 0]),
                None => ([side, side], tile.at),
            };
            let own = tile.own.as_ref().map(|_| item.slot.clone());
            match self.runs.last_mut() {
                Some(run) if run.own.is_none() && own.is_none() => run.count += 1,
                _ => self.runs.push(Run { own, first: (data.len() / 8) as u32, count: 1 }),
            }
            let [x, y] = item.origin.map(|v| v as f32);
            let [w, h] = item.size.map(|v| v as f32);
            let [tw, th] = texture_size.map(|v| v as f32);
            let [u, v] = at.map(|v| v as f32);
            data.extend_from_slice(&[
                x / fw as f32 * 2. - 1., 1. - y / fh as f32 * 2., (x + w) / fw as f32 * 2. - 1., 1. - (y + h) / fh as f32 * 2.,
                u / tw, v / th, (u + w) / tw, (v + h) / th,
            ]);
        }
        data
    }
    fn upload_instances(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, data: &[f32]) {
        let bytes: &[u8] = bytemuck::cast_slice(data);
        if !bytes.is_empty() {
            if self.instances.is_none() || self.instance_bytes < bytes.len() as u64 {
                self.instance_bytes = (bytes.len() as u64).next_power_of_two().max(INSTANCE_BYTES * 64);
                self.instances = Some(device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("ui tile instances"),
                    size: self.instance_bytes,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                }));
            }
            queue.write_buffer(self.instances.as_ref().unwrap(), 0, bytes);
            self.upload_bytes += bytes.len() as u64;
        }
    }
    pub fn draw(&self, encoder: &mut wgpu::CommandEncoder, view: &wgpu::TextureView) -> bool {
        if !self.visible || self.runs.is_empty() {
            return false;
        }
        let (Some(buffer), Some(Atlas { texture: atlas, .. })) = (&self.instances, &self.atlas) else {
            return false;
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("ui"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_vertex_buffer(0, buffer.slice(..));
        for run in &self.runs {
            let group = match &run.own {
                Some(slot) => match self.tiles.get(slot).and_then(|tile| tile.own.as_ref()) {
                    Some(own) => &own.group,
                    None => continue,
                },
                None => &atlas.group,
            };
            pass.set_bind_group(0, group, &[]);
            pass.draw(0..6, run.first..run.first + run.count);
        }
        true
    }
}

/// One tile texture and its sampler, read by the fragment shader.
fn tile_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("ui"),
        entries: &[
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
        ],
    })
}

/// Instanced tiles: each instance a clip-space rectangle and a texture
/// window, alpha-blended over the frame.
fn tile_pipeline(device: &wgpu::Device, format: wgpu::TextureFormat, layout: &wgpu::BindGroupLayout) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("ui"),
        source: wgpu::ShaderSource::Wgsl(include_str!("../ui.wgsl").into()),
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("ui tiles"),
        layout: Some(
            &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: None,
                bind_group_layouts: &[Some(layout)],
                immediate_size: 0,
            }),
        ),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs"),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: INSTANCE_BYTES,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4],
            })],
            compilation_options: Default::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs"),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: Default::default(),
        }),
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}

/// The leaves that cover pixels, in leaf order, with their windows in the
/// surface. A slot names a leaf's tile: its id, counted when ids repeat.
fn live_leaves(leaves: Vec<&UiNode>, width: u32, height: u32) -> R<Vec<Live<'_>>> {
    let (fw, fh) = (f64::from(width), f64::from(height));
    let mut live = Vec::with_capacity(leaves.len());
    let mut seen: BTreeMap<&str, u32> = BTreeMap::new();
    for (index, node) in leaves.into_iter().enumerate() {
        if matches!(node, UiNode::InputRegion { .. }) {
            continue;
        }
        let r = node.rect();
        let x0 = (r.x * fw / 100.).floor().clamp(0., fw) as u32;
        let y0 = ((100. - r.y - r.height) * fh / 100.).floor().clamp(0., fh) as u32;
        let x1 = ((r.x + r.width) * fw / 100.).ceil().clamp(0., fw) as u32;
        let y1 = ((100. - r.y) * fh / 100.).ceil().clamp(0., fh) as u32;
        if x1 <= x0 || y1 <= y0 {
            continue;
        }
        let n = seen.entry(node.id()).or_insert(0);
        *n += 1;
        let slot = if *n == 1 { node.id().to_string() } else { format!("{}\u{0}{n}", node.id()) };
        let mut fingerprint = serde_json::to_vec(node).map_err(|e| e.to_string())?;
        fingerprint.extend_from_slice(&width.to_le_bytes());
        fingerprint.extend_from_slice(&height.to_le_bytes());
        live.push(Live { slot, index, node, origin: [x0, y0], size: [x1 - x0, y1 - y0], fingerprint });
    }
    Ok(live)
}

/// The pixels of a window.
fn area([width, height]: [u32; 2]) -> u64 {
    u64::from(width) * u64::from(height)
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "requires a native GPU; run explicitly on a verified host"]
    fn gpu_a_full_atlas_packs_again_only_once_freed_space_could_help() {
        pollster::block_on(async {
            let adapter = wgpu::Instance::default().request_adapter(&wgpu::RequestAdapterOptions::default()).await.unwrap();
            let (device, queue) = adapter.request_device(&wgpu::DeviceDescriptor::default()).await.unwrap();
            let package = crate::Package { on_demand: None, digest: String::new(), files: std::collections::BTreeMap::from([
                ("content/assets.json".into(), br#"{"assets":[]}"#.to_vec()), ("content/presentation.json".into(), b"{}".to_vec())]) };
            let mut surface = super::Surface::new(&device, wgpu::TextureFormat::Rgba8UnormSrgb, &package).unwrap();
            // A 1000x500 surface packs into a 1024 atlas: "back" and "fill"
            // take all but 42 rows, "mover" (100x50) gets a texture of its own
            // and "label" (100x20, then 120x20) a window in the last rows.
            let tree = |mover: [f64; 4], label_width: u32| unone_engine::UiTree::from_json(serde_json::json!({"kind": "screen", "id": "s", "node": "s", "children": [
                {"kind": "panel", "id": "back", "rect": {"x": 0, "y": 0, "width": 100, "height": 100}, "style": {"background": [0.1, 0.1, 0.1, 1]}},
                {"kind": "panel", "id": "fill", "rect": {"x": 0, "y": 0, "width": 100, "height": 96}, "style": {"background": [0.2, 0.2, 0.2, 1]}},
                {"kind": "panel", "id": "mover", "rect": {"x": 0, "y": 0, "width": 10, "height": 10}, "style": {"background": mover}},
                {"kind": "panel", "id": "label", "rect": {"x": 0, "y": 0, "width": label_width, "height": 4}, "style": {"background": [1, 1, 1, 1]}}]})).unwrap();
            surface.prepare(&device, &queue, Some(&tree([1., 0., 0., 1.], 10)), 1000, 500, &package).unwrap();
            assert!(surface.tiles["mover"].own.is_some() && surface.tiles["label"].own.is_none());
            // The label outgrows its window (2000 pixels wasted) while the
            // mover changes and still finds no atlas room (5000 pixels).
            surface.prepare(&device, &queue, Some(&tree([0., 1., 0., 1.], 12)), 1000, 500, &package).unwrap();
            assert!(surface.upload_bytes < 100_000, "only the label and the mover raster again, not the whole atlas: {}", surface.upload_bytes);
            assert_eq!(surface.wasted, 2000);
        });
    }
}
