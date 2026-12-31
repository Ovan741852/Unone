//! The native UI surface: image leaves draw straight from their pictures (see
//! `pictures`); every other leaf rasterizes into its own tile of a GPU atlas.
//! Leaves draw in order, one instanced call per run on the same texture. A
//! leaf rasters again only when its look (see `looks`) changes or its tile
//! moves: the atlas side changed, or the atlas was packed again. A changing
//! label re-rasterizes and uploads its own small tile, not the whole screen.
use std::collections::BTreeMap;

use unone_engine::{UiCursor, UiNode, UiTree};

use super::{ensure_images_supported, kept_batches::{written_out, Contents}, leaves, looks::{live_leaves, Live, Look}, pictures::{self, Pictures}, pointer::{Canvas, Pointer}, quads::{shape, tile_layout, tile_pipeline, Instance, INSTANCE_BYTES}, raster::Rasterizer};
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
    /// The look last rastered here.
    look: Option<Look>,
    /// The window rastered here: its size, and where the leaf's corner lay in it.
    size: [u32; 2],
    inset: [f64; 2],
}
impl Tile {
    fn new(own: Option<Texture>, at: [u32; 2], capacity: [u32; 2]) -> Self {
        Self { own, at, capacity, look: None, size: capacity, inset: [0.; 2] }
    }
}
/// A leaf by its place in the tree, and each quad of it with the picture it samples (none for a coloured box).
type Drawn = (usize, Vec<(String, Instance)>);
/// A leaf that needs a tile, how it looks, and how strongly it shows.
struct Tiled<'a> {
    leaf: Live<'a>,
    look: Look,
    strength: f64,
}
/// The page as it was last prepared.
struct Page {
    children: Vec<UiNode>,
    contents: Contents,
    size: [u32; 2],
}
impl Page {
    fn is(&self, tree: &UiTree, contents: &Contents, size: [u32; 2]) -> bool {
        self.size == size && self.children == tree.children && self.contents.len() == contents.len()
            && self.contents.iter().zip(contents).all(|((id, was), (now_id, now))| id == now_id && was.revision() == now.revision())
    }
}
pub struct Surface {
    raster: Rasterizer,
    pictures: Pictures,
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
    page: Option<Page>,
    pointer: Pointer,
    visible: bool,
    raster_ms: f64,
    upload_bytes: u64,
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
/// The texture a run of consecutive instances reads.
#[derive(PartialEq)]
enum Source {
    Atlas,
    Own(String),
    Picture(String),
}
struct Run {
    source: Source,
    first: u32,
    count: u32,
}
/// The pixels of the stale leaves, in their order. A new page brings dozens of
/// leaves, each with its own picture to decode and scale, so the processor's
/// cores share them: a leaf depends on nothing but the read-only rasterizer.
fn raster_leaves(raster: &Rasterizer, live: &[Tiled], stale: &[usize], [width, height]: [u32; 2]) -> Vec<R<Vec<u8>>> {
    let one = |i: usize| {
        let item = &live[i].leaf;
        raster.leaf(item.index, item.node, [width, height], item.origin, item.size)
    };
    share(stale, |&i| one(i))
}
/// The work on each item, spread over the processor's cores; results in item order.
pub(crate) fn share<T: Sync, O: Send + Sync>(items: &[T], one: impl Fn(&T) -> O + Sync) -> Vec<O> {
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get()).min(items.len());
    if workers < 2 {
        return items.iter().map(one).collect();
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let done: Vec<std::sync::OnceLock<O>> = items.iter().map(|_| std::sync::OnceLock::new()).collect();
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let at = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(item) = items.get(at) else { break };
                    let _ = done[at].set(one(item));
                }
            });
        }
    });
    done.into_iter().map(|cell| cell.into_inner().expect("every item was taken")).collect()
}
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
            pictures: Pictures::new(device, wgpu::FilterMode::Linear),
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
            page: None,
            pointer: Pointer::new(device),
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
    fn place(&mut self, device: &wgpu::Device, live: &[Tiled]) -> Vec<usize> {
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
            .filter(|(_, item)| self.tiles[&item.leaf.slot].look.as_ref() != Some(&item.look))
            .map(|(i, _)| i)
            .collect()
    }
    /// An unchanged leaf keeps its tile, and a changed atlas leaf keeps its
    /// window while it fits; the rest get a new atlas window. A changed leaf
    /// leaving the atlas window it had wastes that window. Returns the pixels
    /// of the leaves that found no room but would fit an empty atlas.
    fn reuse_or_allocate(&mut self, live: &[Tiled]) -> u64 {
        let side = self.atlas.as_ref().map_or(0, |atlas| atlas.side);
        let mut overflow = 0;
        for Tiled { leaf: item, look, .. } in live {
            if let Some(tile) = self.tiles.get(&item.slot) {
                let fits = tile.capacity[0] >= item.size[0] && tile.capacity[1] >= item.size[1];
                if tile.look.as_ref() == Some(look) || (tile.own.is_none() && fits) {
                    continue;
                }
                if tile.own.is_none() { self.wasted += area(tile.capacity); }
            }
            match self.allocate(item.size) {
                Some(at) => {
                    self.tiles.insert(item.slot.clone(), Tile::new(None, at, item.size));
                }
                None if item.size[0] <= side && item.size[1] <= side => overflow += area(item.size),
                None => {}
            }
        }
        overflow
    }
    /// Pack the atlas again from empty with only the live leaves; tiles with
    /// a texture of their own stay.
    fn repack(&mut self, live: &[Tiled]) {
        self.shelves.clear();
        self.top = 0;
        self.wasted = 0;
        self.tiles.retain(|_, tile| tile.own.is_some());
        for Tiled { leaf: item, .. } in live {
            if !self.tiles.contains_key(&item.slot) {
                if let Some(at) = self.allocate(item.size) {
                    self.tiles.insert(item.slot.clone(), Tile::new(None, at, item.size));
                }
            }
        }
    }
    /// A leaf with no usable tile (larger than the atlas, or no room even
    /// after packing again) gets a texture of its own, sized to it.
    fn place_misfits(&mut self, device: &wgpu::Device, live: &[Tiled]) {
        for Tiled { leaf: item, look, .. } in live {
            let usable = self.tiles.get(&item.slot).is_some_and(|tile| tile.look.as_ref() == Some(look) || match tile.own {
                Some(_) => tile.capacity == item.size,
                None => tile.capacity[0] >= item.size[0] && tile.capacity[1] >= item.size[1],
            });
            if !usable {
                let own = self.texture(device, item.size);
                self.tiles.insert(item.slot.clone(), Tile::new(Some(own), [0, 0], item.size));
            }
        }
    }
    /// Take a picture from the embedding app and raster the leaves showing it again.
    #[cfg(any(embedded, test))]
    pub(crate) fn set_host_image(&mut self, id: &str, bytes: &[u8]) -> bool {
        if !self.raster.catalog_mut().set_host_image(id, bytes) { return false; }
        self.show_again(id);
        true
    }
    /// The files of the pictures shown nodes lack because the app is still downloading them.
    #[cfg(any(embedded, test))]
    pub(crate) fn pictures_coming(&self) -> Vec<String> {
        self.raster.catalog().coming_files()
    }
    /// Raster the leaves with this picture again, and the page with them.
    fn show_again(&mut self, id: &str) {
        for tile in self.tiles.values_mut() {
            tile.look.take_if(|look| look.shows(id));
        }
        self.pictures.forget(id);
        self.pointer.forget(id);
        self.page = None;
    }
    /// Interactive play of a released game goes on without a picture that cannot be drawn.
    pub(crate) fn leave_out_bad_pictures(&mut self, lenient: bool) {
        self.raster.catalog_mut().set_lenient(lenient);
    }
    pub(crate) fn picture_errors(&self) -> crate::recovery::PictureErrors {
        self.raster.catalog().errors()
    }
    /// How long the last prepare rastered and decoded; none when the page stayed as it was.
    pub fn raster_ms(&self) -> f64 {
        self.raster_ms
    }
    /// Bytes the last prepare uploaded.
    pub fn upload_bytes(&self) -> u64 {
        self.upload_bytes
    }
    /// Leaves the GPU draws from their pictures or as a coloured box need no tile: what draws them, and the pictures.
    fn drawn_whole<'a>(&self, live: &[Live<'a>], size: [u32; 2]) -> R<(Vec<Drawn>, Vec<&'a str>)> {
        let mut wanted = Vec::new();
        let mut drawn = Vec::new();
        for item in live {
            if let Some(names) = pictures::assets(self.raster.catalog(), item.node) {
                wanted.extend(names);
                drawn.push((item.index, pictures::instances(self.raster.catalog(), item.index, item.node, size)?));
            } else if let Some(shape) = shape(item.index, item.node, size) {
                drawn.push((item.index, vec![(String::new(), shape)]));
            }
        }
        Ok((drawn, wanted))
    }
    /// Tiles of leaves that are not `live` any more are free.
    fn release_others(&mut self, live: &[Tiled]) {
        let slots: std::collections::BTreeSet<&str> = live.iter().map(|item| item.leaf.slot.as_str()).collect();
        let gone = self.tiles.iter().filter(|(slot, tile)| tile.own.is_none() && !slots.contains(slot.as_str()));
        self.wasted += gone.map(|(_, tile)| area(tile.capacity)).sum::<u64>();
        self.tiles.retain(|slot, _| slots.contains(slot.as_str()));
    }
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        tree: Option<&UiTree>,
        contents: &Contents,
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
        let limit = 8192.min(device.limits().max_texture_dimension_2d);
        let size = [width.clamp(1, limit), height.clamp(1, limit)];
        for id in self.raster.arrived(package)? { self.show_again(&id); }
        if self.page.as_ref().is_some_and(|page| page.is(tree, contents, size)) {
            return Ok(());
        }
        let start = std::time::Instant::now();
        self.page = None;
        self.lay_out(device, queue, &written_out(tree, contents), size, package)?;
        self.page = Some(Page { children: tree.children.clone(), contents: contents.clone(), size });
        self.raster_ms = start.elapsed().as_secs_f64() * 1000.;
        Ok(())
    }
    /// The game's own mouse pointer for this frame; `mouse` is where the mouse is, in pixels, if it is over the window.
    pub(crate) fn point(
        &mut self, device: &wgpu::Device, queue: &wgpu::Queue, cursor: Option<&UiCursor>, mouse: Option<[f64; 2]>, size: [u32; 2],
        package: &Package,
    ) -> R<()> {
        let (Some(cursor), Some(at)) = (cursor, mouse) else {
            self.pointer.put_away(false);
            return Ok(());
        };
        let UiCursor::Image { asset, .. } = cursor else {
            self.pointer.put_away(*cursor == UiCursor::Hidden);
            return Ok(());
        };
        if self.raster.catalog().on_its_way(asset) {
            for id in self.raster.arrived(package)? { self.show_again(&id); }
        }
        let read = self.raster.ensure_image(package, asset);
        self.pointer.aim(&Canvas { device, queue, layout: &self.layout, size }, self.raster.catalog(), read, cursor, at)
    }
    /// Whether the system has to put its own pointer away.
    pub(crate) fn replaces_pointer(&self) -> bool {
        self.pointer.replaces_system()
    }
    pub(crate) fn shows_pointer(&self) -> bool {
        self.pointer.shows_picture()
    }
    /// The pointer is drawn after everything else.
    pub(crate) fn draw_pointer(&self, pass: &mut wgpu::RenderPass<'_>) {
        pass.set_pipeline(&self.pipeline);
        self.pointer.draw(pass);
    }
    /// Raster what looks different from before, and place every leaf.
    fn lay_out(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, tree: &UiTree, size: [u32; 2], package: &Package) -> R<()> {
        ensure_images_supported(tree)?;
        let leaves = leaves(tree);
        if leaves.iter().any(|n| matches!(n, UiNode::ScrollView { .. })) {
            return Err("UI_HOST_CAPABILITY_UNSUPPORTED: scroll_view currently requires the Web scroll host; native scrolling is not implemented".into());
        }
        self.raster.catalog_mut().forget_coming();
        let side = size[0].max(size[1]).next_power_of_two().clamp(1024, 4096.min(device.limits().max_texture_dimension_2d));
        self.ensure_atlas(device, side);
        let mut live = live_leaves(leaves, size);
        self.read_images(&live, package)?;
        let (drawn, wanted) = self.drawn_whole(&live, size)?;
        self.upload_bytes += self.pictures.load(device, queue, &self.layout, self.raster.catalog(), &wanted)?;
        live.retain(|item| drawn.binary_search_by_key(&item.index, |(index, _)| *index).is_err());
        let live: Vec<_> = live.into_iter().map(|leaf| {
            let (look, strength) = Look::of(&leaf, size);
            Tiled { leaf, look, strength }
        }).collect();
        self.release_others(&live);
        let stale = self.place(device, &live);
        self.raster_tiles(queue, &live, &stale, size)?;
        let data = self.instances_and_runs(live, drawn, side, size);
        self.upload_instances(device, queue, &data);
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
    /// Read the pictures of on-demand packages that the page shows for the first time.
    fn read_images(&mut self, live: &[Live], package: &Package) -> R<()> {
        for item in live {
            match item.node {
                UiNode::Image { asset, .. } => self.read_image(package, asset)?,
                UiNode::ImageBatch { quads, .. } => {
                    for quad in quads { self.read_image(package, &quad.asset)?; }
                }
                _ => {}
            }
        }
        Ok(())
    }
    fn read_image(&mut self, package: &Package, id: &str) -> R<()> {
        let read = self.raster.ensure_image(package, id);
        self.raster.catalog().leave_out(read).map(|_| ())
    }
    /// Raster the stale leaves and upload each into its tile.
    fn raster_tiles(&mut self, queue: &wgpu::Queue, live: &[Tiled], stale: &[usize], size: [u32; 2]) -> R<()> {
        for (&i, pixels) in stale.iter().zip(raster_leaves(&self.raster, live, stale, size)) {
            let (item, pixels) = (&live[i].leaf, pixels?);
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
            tile.look = None;
            tile.size = item.size;
            tile.inset = [item.corner[0] - f64::from(item.origin[0]), item.corner[1] - f64::from(item.origin[1])];
        }
        Ok(())
    }
    /// Instances in leaf order, and the draw runs rebuilt alongside:
    /// consecutive instances on one texture share a run.
    fn instances_and_runs(&mut self, live: Vec<Tiled>, drawn: Vec<Drawn>, side: u32, size: [u32; 2]) -> Vec<Instance> {
        let mut data: Vec<Instance> = Vec::with_capacity(live.len() + drawn.len());
        let mut runs: Vec<Run> = Vec::new();
        // A coloured box names no picture; it goes with the words around it.
        let source_of = |asset: String| if asset.is_empty() { Source::Atlas } else { Source::Picture(asset) };
        let mut push = |source: Source, instance: Instance| {
            match runs.last_mut() {
                Some(run) if run.source == source => run.count += 1,
                _ => runs.push(Run { source, first: data.len() as u32, count: 1 }),
            }
            data.push(instance);
        };
        let mut pictures = drawn.into_iter().peekable();
        for Tiled { leaf: item, look, strength } in live {
            while let Some((_, list)) = pictures.next_if(|(index, _)| *index < item.index) {
                for (asset, instance) in list { push(source_of(asset), instance); }
            }
            let tile = self.tiles.get_mut(&item.slot).expect("placed tile");
            tile.look = Some(look);
            let (texture, source) = match &tile.own {
                Some(_) => (tile.capacity, Source::Own(item.slot.clone())),
                None => ([side, side], Source::Atlas),
            };
            let at = if tile.own.is_some() { [0, 0] } else { tile.at };
            let [w, h] = tile.size.map(f64::from);
            let [tw, th] = texture.map(f64::from);
            let [u, v] = at.map(f64::from);
            // A moved leaf shows the pixels it has, on whole pixels, so words stay sharp.
            let (x, y) = ((item.corner[0] - tile.inset[0]).round(), (item.corner[1] - tile.inset[1]).round());
            push(source, Instance::tile(size, [x, y, w, h], [u / tw, v / th, (u + w) / tw, (v + h) / th], strength));
        }
        for (_, list) in pictures {
            for (asset, instance) in list { push(source_of(asset), instance); }
        }
        self.runs = runs;
        data
    }
    fn upload_instances(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, data: &[Instance]) {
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
    /// A pass that draws over the picture in `view`.
    pub fn over<'a>(encoder: &'a mut wgpu::CommandEncoder, view: &wgpu::TextureView, timestamp_writes: Option<wgpu::RenderPassTimestampWrites<'_>>) -> wgpu::RenderPass<'a> {
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("ui"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
            })],
            timestamp_writes,
            ..Default::default()
        })
    }

    /// Whether there is anything to draw.
    pub fn shows(&self) -> bool {
        self.visible && !self.runs.is_empty() && self.instances.is_some() && self.atlas.is_some()
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        let (true, Some(buffer), Some(Atlas { texture: atlas, .. })) = (self.shows(), &self.instances, &self.atlas) else {
            return;
        };
        pass.set_pipeline(&self.pipeline);
        pass.set_vertex_buffer(0, buffer.slice(..));
        for run in &self.runs {
            let group = match &run.source {
                Source::Own(slot) => self.tiles.get(slot).and_then(|tile| tile.own.as_ref()).map(|own| &own.group),
                Source::Picture(asset) => self.pictures.group(asset),
                Source::Atlas => Some(&atlas.group),
            };
            let Some(group) = group else { continue };
            pass.set_bind_group(0, group, &[]);
            pass.draw(0..6, run.first..run.first + run.count);
        }
    }
}

/// The pixels of a window.
fn area([width, height]: [u32; 2]) -> u64 {
    u64::from(width) * u64::from(height)
}

#[cfg(test)]
mod tests {
    use super::Contents;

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
                {"kind": "text", "text": "-", "id": "back", "rect": {"x": 0, "y": 0, "width": 100, "height": 100}, "style": {"background": [0.1, 0.1, 0.1, 1]}},
                {"kind": "text", "text": "-", "id": "fill", "rect": {"x": 0, "y": 0, "width": 100, "height": 96}, "style": {"background": [0.2, 0.2, 0.2, 1]}},
                {"kind": "text", "text": "-", "id": "mover", "rect": {"x": 0, "y": 0, "width": 10, "height": 10}, "style": {"background": mover}},
                {"kind": "text", "text": "-", "id": "label", "rect": {"x": 0, "y": 0, "width": label_width, "height": 4}, "style": {"background": [1, 1, 1, 1]}}]})).unwrap();
            surface.prepare(&device, &queue, Some(&tree([1., 0., 0., 1.], 10)), &Contents::new(), 1000, 500, &package).unwrap();
            assert!(surface.tiles["mover"].own.is_some() && surface.tiles["label"].own.is_none());
            // The label outgrows its window (2000 pixels wasted) while the
            // mover changes and still finds no atlas room (5000 pixels).
            surface.prepare(&device, &queue, Some(&tree([0., 1., 0., 1.], 12)), &Contents::new(), 1000, 500, &package).unwrap();
            assert!(surface.upload_bytes() < 100_000, "only the label and the mover raster again, not the whole atlas: {}", surface.upload_bytes());
            assert_eq!(surface.wasted, 2000);
        });
    }
}
