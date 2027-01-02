//! The native UI surface: image leaves draw straight from their pictures (see
//! `pictures`), words from the atlas of letters (see `letters`), and every
//! other leaf from the tile it was rastered into (see `tiles`). Leaves draw in
//! order, one instanced call per run on the same texture (see `runs`).
use unone_engine::{UiCursor, UiNode, UiTree};

use super::{by_line::by_line, ensure_images_supported, kept_batches::{written_out, Contents}, letters::Letters, looks::{live_leaves, shows, Live, Look, Tiled}, page::{self, Cut, Leaf, Offsets}, paints::{Paint, Paints}, pictures::{self, Pictures, Shown}, pointer::{Canvas, Pointer}, quads::{shape, Instance, Sheets, INSTANCE_BYTES}, raster::Rasterizer, runs::{Drawing, Run, Source}, tiles::{Tiles, Workshop}};
use crate::{render::memory::kept, Package, R, beside::Allowance, gpu_code::GpuDevice};

/// A leaf by its place in the tree, and each quad of it with what it samples (nothing for a coloured box).
type Drawn = (usize, Vec<(Option<Source>, Instance)>);
/// For so many frames the page before stays while the new one is made ready; then it comes without the pictures that are
/// still being decoded.
const PATIENCE: u32 = 30;

/// The page as it was last prepared.
struct Page {
    children: Vec<UiNode>,
    contents: Contents,
    size: [u32; 2],
    offsets: Offsets,
}
impl Page {
    fn is(&self, tree: &UiTree, contents: &Contents, size: [u32; 2], offsets: &Offsets) -> bool {
        self.size == size && self.offsets == *offsets && self.children == tree.children && self.contents.len() == contents.len()
            && self.contents.iter().zip(contents).all(|((id, was), (now_id, now))| id == now_id && was.revision() == now.revision())
    }
}
pub struct Surface {
    raster: Rasterizer,
    pictures: Pictures,
    paints: Paints,
    sheets: Sheets,
    letters: Letters,
    tiles: Tiles,
    instances: Option<wgpu::Buffer>,
    instance_bytes: u64,
    runs: Vec<Run>,
    page: Option<Page>,
    /// How far its lists are scrolled.
    offsets: Offsets,
    pointer: Pointer,
    /// How many frames in a row the page was not ready; None when it is.
    waiting: Option<u32>,
    /// A frame's time for what a new page needs. Endless: every page is whole at once.
    allowance: Allowance,
    visible: bool,
    raster_ms: f64,
    upload_bytes: u64,
}
impl Surface {
    pub fn new(device: &GpuDevice, format: wgpu::TextureFormat, package: &Package) -> R<Self> {
        let sheets = Sheets::new(device);
        let paints = Paints::new(device, format, &sheets.layout);
        Ok(Self {
            raster: Rasterizer::new(package)?,
            pictures: Pictures::new(device, wgpu::FilterMode::Linear),
            paints,
            sheets,
            letters: Letters::default(),
            tiles: Tiles::default(),
            instances: None,
            instance_bytes: 0,
            runs: Vec::new(),
            page: None,
            offsets: Offsets::default(),
            pointer: Pointer::new(device),
            waiting: None,
            allowance: Allowance::endless(),
            visible: false,
            raster_ms: 0.,
            upload_bytes: 0,
        })
    }
    /// Take a picture from the embedding app and raster the leaves showing it again.
    #[cfg(any(embedded, test))]
    pub(crate) fn set_host_image(&mut self, id: &str, bytes: &[u8]) -> bool {
        if !self.raster.catalog_mut().set_host_image(id, bytes) { return false; }
        self.show_again(id);
        if bytes.is_empty() { self.pictures.forget(id); }
        true
    }
    /// The files of the pictures shown nodes lack because the app is still downloading them.
    #[cfg(any(embedded, test))]
    pub(crate) fn pictures_coming(&self) -> Vec<String> {
        self.raster.catalog().coming_files()
    }
    /// Raster the leaves with this picture again, and the page with them.
    fn show_again(&mut self, id: &str) {
        self.tiles.show_again(id);
        self.pictures.changed(id);
        self.pointer.changed(id);
        self.page = None;
    }
    /// Interactive play of a released game goes on without a picture that cannot be drawn.
    pub(crate) fn leave_out_bad_pictures(&mut self, lenient: bool) {
        self.raster.catalog_mut().set_lenient(lenient);
    }
    /// Whether a page is whole in the frame that brings it, or the page before stays while it is made ready.
    pub(crate) fn whole_at_once(&mut self, whole: bool) {
        self.allowance = if whole { Allowance::endless() } else { Allowance::default() };
        self.raster.catalog_mut().read_at_once(whole);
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
    fn drawn_whole<'a>(&self, live: &[Live<'a>], size: [u32; 2]) -> R<(Vec<Drawn>, Shown<'a>)> {
        let mut wanted = Shown::new();
        let mut drawn = Vec::new();
        for item in live {
            if let Some(names) = pictures::assets(self.raster.catalog(), item.node) {
                for name in names { wanted.entry(name).or_default(); }
                let quads = pictures::instances(self.raster.catalog(), item.index, item.node, size)?;
                for quad in &quads {
                    let Some(most) = wanted.get_mut(quad.asset.as_str()) else { continue };
                    *most = [0, 1].map(|axis| most[axis].max(quad.shown[axis]));
                }
                drawn.push((item.index, quads.into_iter().map(|quad| (Some(Source::Picture(quad.asset)), quad.instance)).collect()));
            } else if let Some(shape) = shape(item.index, item.node, size) {
                drawn.push((item.index, vec![(None, shape)]));
            }
        }
        Ok((drawn, wanted))
    }

    /// Every picture it has on the GPU, and what it painted there itself.
    pub(crate) fn pictures(&self) -> impl Iterator<Item = &wgpu::Texture> + Clone {
        self.pictures.held().chain(self.tiles.textures()).chain(self.letters.textures())
    }

    pub(crate) fn picture_memory(&self) -> serde_json::Value {
        serde_json::json!({
            "page_pictures": kept(self.pictures.held()),
            "page_tiles": kept(self.tiles.textures()),
            "page_tiles_atlas": self.tiles.room(),
            "letters": kept(self.letters.textures()),
        })
    }

    /// Pictures the page does not show go. Returns their bytes.
    pub(crate) fn let_go_of_idle(&mut self) -> u64 {
        // A page that waits for its pictures holds some already, and the page before is still shown.
        if self.waiting.is_none() { self.pictures.keep_idle(0) } else { 0 }
    }

    pub(crate) fn stop_decoding(&mut self) {
        self.pictures.stop_decoding();
    }

    /// How far the lists of the next page are scrolled.
    pub(crate) fn scrolled(&mut self, offsets: &Offsets) {
        if self.offsets != *offsets { self.offsets.clone_from(offsets); }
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
            // The next page has nothing to wait behind.
            (self.page, self.waiting) = (None, None);
            self.runs.clear();
            return Ok(());
        };
        let limit = 8192.min(device.limits().max_texture_dimension_2d);
        let size = [width.clamp(1, limit), height.clamp(1, limit)];
        for id in self.raster.arrived(package)? { self.show_again(&id); }
        let rested = self.letters.rest();
        if !rested && self.waiting.is_none() && self.pictures.settled() && self.page.as_ref().is_some_and(|page| page.is(tree, contents, size, &self.offsets)) {
            return Ok(());
        }
        let start = std::time::Instant::now();
        let moves = self.page.take().is_some_and(|page| self.offsets.moved_from(&page.offsets));
        self.lay_out(device, queue, &written_out(tree, contents), size, package, moves)?;
        self.page = Some(Page { children: tree.children.clone(), contents: contents.clone(), size, offsets: self.offsets.clone() });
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
        self.pointer.aim(&Canvas { gpu: (device, queue), layout: &self.sheets.layout, size }, self.raster.catalog(), read, cursor, at)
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
        pass.set_pipeline(self.paints.of(Paint::Any));
        self.pointer.draw(pass);
    }
    /// Raster what looks different from before, and place every leaf. `moves`: a list is being scrolled.
    fn lay_out(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, tree: &UiTree, size: [u32; 2], package: &Package, moves: bool) -> R<()> {
        ensure_images_supported(tree)?;
        let page = page::Page::of(tree, &self.offsets.on_pixels(size));
        let leaves = by_line(&self.raster, page.leaves.into_iter().filter(Leaf::shows).collect(), size)?;
        let cuts: Vec<_> = leaves.iter().map(|leaf| leaf.cut_on(size)).collect();
        let mut live = live_leaves(leaves.iter().zip(&cuts).map(|(leaf, cut)| (&*leaf.node, cut.is_some())).collect(), size);
        self.raster.catalog_mut().wait_only_for(|id| live.iter().any(|leaf| shows(leaf.node, id)));
        // What is on the screen stays until the new page is whole: neither a halt nor a page with holes. A list follows the
        // finger all the same, and the pictures of the rows that come in follow when they are there.
        let waited = self.waiting.take().map_or(1, |frames| frames + 1);
        let stays = waited <= PATIENCE && !self.runs.is_empty() && !moves;
        if !self.read_images(&live, package)? {
            self.waiting = Some(waited);
            if stays { return Ok(()); }
        }
        let (mut drawn, wanted) = self.drawn_whole(&live, size)?;
        self.allowance.renew();
        let (uploaded, coming) = self.pictures.load((device, queue), &self.sheets.layout, self.raster.catalog(), &wanted, &mut self.allowance)?;
        self.upload_bytes += uploaded;
        if coming {
            self.waiting = Some(waited);
            if stays { return Ok(()); }
        }
        live.retain(|item| drawn.binary_search_by_key(&item.index, |(index, _)| *index).is_err());
        let live: Vec<_> = live.into_iter().map(|leaf| {
            let (look, strength) = Look::of(&leaf, size);
            Tiled { leaf, look, strength }
        }).collect();
        let mut at_once = Allowance::endless();
        let allowance = if stays { &mut self.allowance } else { &mut at_once };
        let Some((words, live)) = self.letters.lay((device, queue), &self.sheets, &self.raster, live, size, allowance, &mut self.upload_bytes)? else {
            self.waiting = Some(waited);
            return Ok(());
        };
        drawn.extend(words.into_iter().map(|(index, letters)| (index, letters.into_iter().map(|letter| (Some(Source::Letters), letter)).collect())));
        drawn.sort_by_key(|(index, _)| *index);
        self.upload_bytes += self.tiles.raster(Workshop { device, queue, sheets: &self.sheets }, &self.raster, &live, size)?;
        let data = self.instances_and_runs(live, drawn, &cuts, size);
        self.upload_instances(device, queue, &data);
        Ok(())
    }
    /// Look at the pictures of on-demand packages that the page shows for the first time. False while some are being read.
    fn read_images(&mut self, live: &[Live], package: &Package) -> R<bool> {
        let mut here = true;
        for item in live {
            match item.node {
                UiNode::Image { asset, .. } => here &= self.read_image(package, asset)?,
                UiNode::ImageBatch { quads, .. } => {
                    for quad in quads { here &= self.read_image(package, &quad.asset)?; }
                }
                _ => {}
            }
        }
        Ok(here)
    }
    fn read_image(&mut self, package: &Package, id: &str) -> R<bool> {
        let read = self.raster.ensure_image(package, id);
        Ok(self.raster.catalog().leave_out(read)?.unwrap_or(true))
    }
    /// Instances in leaf order, each cut where its scroll view ends, and the draw runs rebuilt alongside.
    fn instances_and_runs(&mut self, live: Vec<Tiled>, drawn: Vec<Drawn>, cuts: &[Option<Cut>], size: [u32; 2]) -> Vec<Instance> {
        let mut drawing = Drawing::new(size, live.len() + drawn.len());
        let mut push = |index: usize, source, instance: Instance| {
            let seen = cuts[index].map_or(Some(instance), |cut| instance.within(cut, size));
            if let Some(instance) = seen { drawing.push(source, instance); }
        };
        let mut pictures = drawn.into_iter().peekable();
        for item in live {
            while let Some((index, list)) = pictures.next_if(|(index, _)| *index < item.leaf.index) {
                for (source, instance) in list { push(index, source, instance); }
            }
            let (index, slot) = (item.leaf.index, item.leaf.slot.clone());
            let (own, instance) = self.tiles.lay(item, size);
            push(index, Some(if own { Source::Own(slot) } else { Source::Atlas }), instance);
        }
        for (index, list) in pictures {
            for (source, instance) in list { push(index, source, instance); }
        }
        let (data, runs) = drawing.done();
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
        self.visible && !self.runs.is_empty() && self.instances.is_some()
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        let (true, Some(buffer)) = (self.shows(), &self.instances) else {
            return;
        };
        pass.set_vertex_buffer(0, buffer.slice(..));
        let mut with = None;
        for run in &self.runs {
            let group = match &run.source {
                Source::Own(slot) => self.tiles.own(slot).map(|sheet| &sheet.group),
                Source::Picture(asset) => self.pictures.group(asset),
                Source::Letters => self.letters.sheet().map(|sheet| &sheet.group),
                Source::Atlas => self.tiles.atlas().map(|sheet| &sheet.group),
            };
            let Some(group) = group else { continue };
            if with.replace(run.paint) != Some(run.paint) {
                pass.set_pipeline(self.paints.of(run.paint));
            }
            pass.set_bind_group(0, group, &[]);
            pass.draw(0..6, run.first..run.first + run.count);
        }
    }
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
            let package = crate::Package { on_demand: None, code: Default::default(), digest: String::new(), files: std::collections::BTreeMap::from([
                ("content/assets.json".into(), br#"{"assets":[]}"#.to_vec()), ("content/presentation.json".into(), b"{}".to_vec())]) };
            let mut surface = super::Surface::new(&device.clone().into(), wgpu::TextureFormat::Rgba8UnormSrgb, &package).unwrap();
            // A 1000x500 surface packs into a 1024 atlas: "back" and "fill"
            // take all but 42 rows, "mover" (100x50) gets a texture of its own
            // and "label" (100x20, then 120x20) a window in the last rows.
            let tree = |mover: [f64; 4], label_width: u32| unone_engine::UiTree::from_json(serde_json::json!({"kind": "screen", "id": "s", "node": "s", "children": [
                {"kind": "text", "text": "-", "id": "back", "rect": {"x": 0, "y": 0, "width": 100, "height": 100}, "style": {"background": [0.1, 0.1, 0.1, 1]}},
                {"kind": "text", "text": "-", "id": "fill", "rect": {"x": 0, "y": 0, "width": 100, "height": 96}, "style": {"background": [0.2, 0.2, 0.2, 1]}},
                {"kind": "text", "text": "-", "id": "mover", "rect": {"x": 0, "y": 0, "width": 10, "height": 10}, "style": {"background": mover}},
                {"kind": "text", "text": "-", "id": "label", "rect": {"x": 0, "y": 0, "width": label_width, "height": 4}, "style": {"background": [1, 1, 1, 1]}}]})).unwrap();
            surface.prepare(&device, &queue, Some(&tree([1., 0., 0., 1.], 10)), &Contents::new(), 1000, 500, &package).unwrap();
            assert!(surface.tiles.own("mover").is_some() && surface.tiles.own("label").is_none());
            // The label outgrows its window (2000 pixels wasted) while the
            // mover changes and still finds no atlas room (5000 pixels).
            surface.prepare(&device, &queue, Some(&tree([0., 1., 0., 1.], 12)), &Contents::new(), 1000, 500, &package).unwrap();
            assert!(surface.upload_bytes() < 100_000, "only the label and the mover raster again, not the whole atlas: {}", surface.upload_bytes());
            assert_eq!(surface.tiles.wasted(), 2000);
        });
    }

    #[test]
    #[ignore = "requires a native GPU; run explicitly on a verified host"]
    fn gpu_an_atlas_grows_and_shrinks_and_rasters_nothing_twice() {
        pollster::block_on(async {
            let (device, queue, package, mut surface) = super::super::pictures::tests::beam().await;
            // Painted corners keep a box from being drawn without a tile.
            let page = |boxes: usize| unone_engine::UiTree::from_json(serde_json::json!({"kind": "screen", "id": "s", "node": "s", "children": (0..boxes).map(|i| serde_json::json!(
                {"kind": "text", "text": "-", "id": format!("b{i}"), "rect": {"x": i % 5 * 20, "y": i / 5 * 20, "width": 15, "height": 15}, "style": {"background": [0.1, 0.1, 0.01 * i as f64, 1]}})).collect::<Vec<_>>()})).unwrap();
            let mut prepare = |boxes: usize| {
                surface.prepare(&device, &queue, Some(&page(boxes)), &Contents::new(), 2400, 1200, &package).unwrap();
                (surface.tiles.room().unwrap()["side"].as_u64().unwrap(), surface.upload_bytes() / (360 * 180 * 4))
            };
            assert_eq!(prepare(2), (1024, 2));
            assert_eq!(prepare(20), (2048, 18), "room for all, and the two that were there are carried over");
            assert_eq!(prepare(1), (1024, 0), "small again for one, which is carried over too");
            assert_eq!(prepare(2), (1024, 1));
        });
    }

    /// A list, down to the edge of the surface, of everything a page draws in another way: a box, a picture, words, words with a shadow in a box, a paragraph.
    fn list_of_all(rows: usize) -> unone_engine::UiTree {
        let children: Vec<_> = (0..rows).flat_map(|row| {
            let at = |x: f64, width: f64, height: f64| serde_json::json!({"x": x, "y": row as f64 * 26. + 1., "width": width, "height": height});
            [
                serde_json::json!({"kind": "panel", "id": format!("box{row}"), "rect": at(1., 20., 22.), "style": {"background": [0.2, 0.5, 0.3, 1], "border_width": 0.8, "border_color": [1, 1, 0, 1], "border_radius": 4}}),
                serde_json::json!({"kind": "image", "id": format!("picture{row}"), "asset": "texture://beam", "fit": "contain", "rect": at(22., 12., 22.)}),
                serde_json::json!({"kind": "text", "id": format!("words{row}"), "text": format!("Row {row}"), "rect": at(35., 14., 10.), "style": {"font_size": 6}}),
                serde_json::json!({"kind": "button", "id": format!("buy{row}"), "action": "buy", "text": "Buy", "rect": at(50., 14., 20.), "style": {"font_size": 6, "background": [0.6, 0.1, 0.1, 1], "border_radius": 3}}),
                serde_json::json!({"kind": "text", "id": format!("note{row}"), "text": "a note of\nthree\nlines", "rect": at(65., 14., 24.), "style": {"font_size": 6}}),
            ]
        }).collect();
        unone_engine::UiTree::from_json(serde_json::json!({"kind": "screen", "id": "s", "node": "s", "children": [
            {"kind": "scroll_view", "id": "all", "rect": {"x": 10, "y": 1, "width": 75, "height": 74}, "children": children, "scroll": {}}]})).unwrap()
    }

    #[test]
    #[ignore = "requires a native GPU; run explicitly on a verified host"]
    fn gpu_a_list_shows_its_rows_cut_at_its_edges_and_nothing_beyond_them() {
        pollster::block_on(async {
            let (device, queue, package, mut surface) = super::super::pictures::tests::beam().await;
            let (tree, size) = (list_of_all(8), [512, 256]);
            let mut offsets = super::Offsets::default();
            for to in [0., 3.7, 17., 30.2, 1e9] {
                offsets.set("all", [0., to]);
                surface.scrolled(&offsets);
                surface.prepare(&device, &queue, Some(&tree), &Contents::new(), size[0], size[1], &package).unwrap();
                let seen = super::super::tests::drawn_over_blue(&device, &queue, &surface).await;
                // The same rows where they lie now, in no list.
                let page = super::page::Page::of(&tree, &offsets.on_pixels(size));
                let [left, top, right, bottom] = page.leaves[0].cut_on(size).unwrap().map(|edge| edge as usize);
                let mut free = tree.clone();
                free.children = page.leaves.iter().map(|leaf| leaf.node.clone().into_owned()).collect();
                let mut other = super::Surface::new(&device.clone().into(), wgpu::TextureFormat::Rgba8UnormSrgb, &package).unwrap();
                other.prepare(&device, &queue, Some(&free), &Contents::new(), size[0], size[1], &package).unwrap();
                let whole = super::super::tests::drawn_over_blue(&device, &queue, &other).await;
                let mut painted = 0;
                for (at, (pixel, expected)) in seen.chunks_exact(4).zip(whole.chunks_exact(4)).enumerate() {
                    let (x, y) = (at % 512, at / 512);
                    let expected = if (left..right).contains(&x) && (top..bottom).contains(&y) { expected } else { &[0, 0, 255, 255] };
                    painted += usize::from(pixel != [0, 0, 255, 255]);
                    assert!(pixel.iter().zip(expected).all(|(a, b)| a.abs_diff(*b) <= 2), "scrolled to {to}, at {x} {y}: {pixel:?} for {expected:?}");
                }
                assert!(painted > 10_000, "{painted}");
            }
        });
    }

    #[test]
    #[ignore = "requires a native GPU; run explicitly on a verified host"]
    fn gpu_a_list_that_scrolls_paints_no_row_again() {
        pollster::block_on(async {
            let (device, queue, package, mut surface) = super::super::pictures::tests::beam().await;
            let (tree, mut offsets) = (list_of_all(40), super::Offsets::default());
            let mut uploads = Vec::new();
            for frame in 0..60 {
                offsets.set("all", [0., f64::from(frame)]);
                surface.scrolled(&offsets);
                surface.prepare(&device, &queue, Some(&tree), &Contents::new(), 1600, 800, &package).unwrap();
                uploads.push((surface.upload_bytes(), surface.raster_ms()));
            }
            uploads.sort_by_key(|(bytes, _)| *bytes);
            assert!(uploads[30].0 < 20_000, "most frames only say where the rows are: {uploads:?}");
            assert!(uploads[50].0 < 200_000, "{uploads:?}");
        });
    }

    #[test]
    #[ignore = "requires a native GPU; run explicitly on a verified host"]
    fn gpu_a_page_that_moves_keeps_telling_which_picture_is_on_its_way() {
        pollster::block_on(async {
            let (device, queue, mut package, _) = super::super::pictures::tests::beam().await;
            let mut png = Vec::new();
            image::RgbaImage::from_pixel(8, 8, image::Rgba([255, 0, 0, 255])).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
            let here = std::sync::Arc::new(std::sync::Mutex::new(None::<Vec<u8>>));
            let disk = std::sync::Arc::clone(&here);
            package.on_demand = Some(crate::package::OnDemandFiles::one("content/card.png", &png, move |_| disk.lock().unwrap().clone().ok_or_else(|| crate::package::ARRIVING.into())));
            package.files.insert("content/assets.json".into(), br#"{"assets":[{"kind":"texture2d","id":"texture://card","source":"card.png"}]}"#.to_vec());
            let mut surface = super::Surface::new(&device.clone().into(), wgpu::TextureFormat::Rgba8UnormSrgb, &package).unwrap();
            surface.whole_at_once(false);
            let mut x = 0.;
            let mut frame = |surface: &mut super::Surface| {
                x += 0.1;
                let page = unone_engine::UiTree::from_json(serde_json::json!({"kind":"screen","id":"s","node":"s","children":[
                    {"kind":"image","id":"c","asset":"texture://card","fit":"stretch","rect":{"x":x,"y":0,"width":20,"height":20}}]})).unwrap();
                surface.prepare(&device, &queue, Some(&page), &Contents::new(), 1600, 800, &package).unwrap();
                std::thread::sleep(std::time::Duration::from_millis(2));
                surface.pictures_coming()
            };
            let begun = std::time::Instant::now();
            while frame(&mut surface).is_empty() { assert!(begun.elapsed().as_secs() < 30, "it is never told"); }
            for _ in 0..30 { assert_eq!(frame(&mut surface), ["content/card.png"]); }
            *here.lock().unwrap() = Some(png);
            while surface.pictures.group("texture://card").is_none() { assert!(begun.elapsed().as_secs() < 30, "it never came"); frame(&mut surface); }
            assert!(frame(&mut surface).is_empty());
        });
    }

    #[test]
    #[ignore = "requires a native GPU; run explicitly on a verified host"]
    fn gpu_a_drawing_that_grows_keeps_no_page_waiting_and_is_sharp_once_it_stands() {
        pollster::block_on(async {
            let (device, queue, package, mut surface) = super::super::pictures::tests::beam().await;
            surface.whole_at_once(false);
            let page = |width: f64| unone_engine::UiTree::from_json(serde_json::json!({"kind":"screen","id":"s","node":"s","children":[
                {"kind":"image","id":"b","asset":"texture://beam","fit":"stretch","rect":{"x":0,"y":0,"width":width,"height":100}}]})).unwrap();
            let mut prepare = |width: f64| {
                surface.prepare(&device, &queue, Some(&page(width)), &Contents::new(), 1600, 800, &package).unwrap();
                (surface.shows() && surface.waiting.is_none(), surface.pictures.group("texture://beam").cloned(), surface.pictures.settled())
            };
            let begun = std::time::Instant::now();
            while !prepare(20.).0 { assert!(begun.elapsed().as_secs() < 30, "it never came"); std::thread::yield_now(); }
            let first = prepare(20.).1;
            for width in [21., 24., 28., 36., 48.] { assert!(prepare(width).0, "shown as it is while it is painted again"); }
            let begun = std::time::Instant::now();
            while !prepare(48.).2 { assert!(begun.elapsed().as_secs() < 30, "it stayed coarse"); std::thread::yield_now(); }
            let (_, sharp, _) = prepare(48.);
            assert!(first != sharp);
            for width in [30., 5., 47.] { assert!(prepare(width) == (true, sharp.clone(), true), "a smaller one is there already"); }
        });
    }
}
