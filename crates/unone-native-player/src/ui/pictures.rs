//! Image leaves on the GPU: a picture is decoded once into a texture with its
//! smaller sizes, and every image, nine-slice patch and batch quad is one
//! instance reading it. Moving, scaling, fading or tinting a picture costs a
//! few numbers, never another decode or raster.
use std::collections::BTreeMap;

use unone_engine::{UiImageFit, UiNode, UiRect};

use super::{catalog::Catalog, raster::LeafBox};
use super::quads::Instance;
use crate::{R, beside::{Allowance, Beside, Job}, ktx2, package::PackageFile, staging::{Piece, fill, texture}};

/// Texture bytes kept for pictures the current page does not show.
const KEPT_BYTES: u64 = 96 << 20;
/// A larger picture stays with the rasterizer.
const MAX_SIDE: u32 = 4096;

/// A picture of no more pixels than this is decoded within the frames that want it, as far as their time reaches.
const SMALL: f64 = 256. * 256.;

struct Picture {
    group: wgpu::BindGroup,
    bytes: u64,
    used: u64,
}
pub(super) struct Pictures {
    sampler: wgpu::Sampler,
    held: BTreeMap<String, Picture>,
    turn: u64,
    ahead: Option<Beside<R<Decoded>>>,
}

/// The pictures of a leaf that the GPU can draw; None leaves it to the rasterizer.
pub(super) fn assets<'a>(catalog: &Catalog, node: &'a UiNode) -> Option<Vec<&'a str>> {
    let style = node.style();
    if style.is_some_and(|s| s.background.is_some() || s.border_width.is_some_and(|w| w > 0.)) {
        return None;
    }
    let names: Vec<&str> = match node {
        UiNode::Image { asset, .. } => vec![asset],
        UiNode::ImageBatch { quads, .. } => quads.iter().map(|quad| quad.asset.as_str()).collect(),
        _ => return None,
    };
    let drawable = |id: &&str| match catalog.size(id) {
        Some((w, h)) => !catalog.is_svg(id) && w.max(h) <= f64::from(MAX_SIDE),
        // Still on its way from the app, or left out; under the strict policy the rasterizer words the error.
        None => catalog.on_its_way(id) || catalog.leaves_out(),
    };
    names.iter().all(drawable).then_some(names)
}

fn halve(source: &[u8], [w, h]: [u32; 2]) -> Vec<u8> {
    let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
    let mut out = Vec::with_capacity((nw * nh * 4) as usize);
    for y in 0..nh {
        for x in 0..nw {
            let (x0, y0) = (x * 2, y * 2);
            let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
            for c in 0..4 {
                let at = |x: u32, y: u32| u32::from(source[((y * w + x) * 4 + c) as usize]);
                out.push(((at(x0, y0) + at(x1, y0) + at(x0, y1) + at(x1, y1) + 2) / 4) as u8);
            }
        }
    }
    out
}

/// What makes a texture and fills it.
pub(super) type Gpu<'a> = (&'a wgpu::Device, &'a wgpu::Queue);

/// A picture as the GPU has it.
struct Decoded {
    texture: wgpu::Texture,
    bytes: u64,
}

/// Premultiplied pixels of a picture and of each half-size step below it. On any thread.
fn decode(gpu: Gpu, file: &PackageFile, asset: &str) -> R<Decoded> {
    let invalid = |e: String| format!("UI_IMAGE_INVALID: asset={asset}; {e}");
    let bytes = file.read()?;
    let (mut size, mut level) = if ktx2::is_ktx2(&bytes) {
        let (width, height) = ktx2::dimensions(&bytes).map_err(invalid)?;
        ([width, height], ktx2::transcode(&bytes, unone_basisu::Target::Rgba8).map_err(invalid)?)
    } else {
        let picture = image::load_from_memory(&bytes).map_err(|e| invalid(e.to_string()))?.into_rgba8();
        ([picture.width(), picture.height()], picture.into_raw())
    };
    for p in level.chunks_exact_mut(4) {
        let a = u32::from(p[3]);
        for c in &mut p[..3] {
            *c = ((u32::from(*c) * a + 127) / 255) as u8;
        }
    }
    let mut levels = vec![(size, level)];
    while size != [1, 1] {
        let half = halve(&levels.last().expect("a level").1, size);
        size = size.map(|v| (v / 2).max(1));
        levels.push((size, half));
    }
    Ok(give(gpu, &levels))
}

/// Stored colour values, filtered as they are, like the Web hosts and the rasterizer.
fn give((device, queue): Gpu, levels: &[([u32; 2], Vec<u8>)]) -> Decoded {
    let texture = texture(device, "ui picture", wgpu::TextureFormat::Rgba8Unorm, levels[0].0, levels.len() as u32);
    let pieces: Vec<_> = levels.iter().zip(0..).map(|((size, data), level)| Piece { level, origin: [0; 2], size: *size, row_bytes: size[0] * 4, rows: size[1], data }).collect();
    fill(device, queue, &texture, &pieces);
    Decoded { texture, bytes: levels.iter().map(|(_, data)| data.len() as u64).sum() }
}

impl Pictures {
    pub(super) fn new(device: &wgpu::Device, filter: wgpu::FilterMode) -> Self {
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("ui pictures"),
            mag_filter: filter,
            min_filter: filter,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        Self { sampler, held: BTreeMap::new(), turn: 0, ahead: None }
    }
    pub(super) fn group(&self, asset: &str) -> Option<&wgpu::BindGroup> {
        self.held.get(asset).map(|picture| &picture.group)
    }
    pub(super) fn forget(&mut self, asset: &str) {
        self.held.remove(asset);
    }
    /// Decode and upload what the page needs and does not hold yet, as far as the allowance reaches; let go of
    /// the longest unused pictures beyond the budget. Returns uploaded bytes,
    /// and whether some are still to come.
    pub(super) fn load(&mut self, gpu: Gpu, layout: &wgpu::BindGroupLayout, catalog: &Catalog, wanted: &[&str], allowance: &mut Allowance) -> R<(u64, bool)> {
        self.turn += 1;
        let mut missing = std::collections::BTreeSet::new();
        for id in wanted {
            match self.held.get_mut(*id) {
                Some(picture) => picture.used = self.turn,
                None => if catalog.file(id).is_some() { missing.insert(*id); },
            }
        }
        let mut missing: Vec<&str> = missing.into_iter().collect();
        let mut uploaded = 0;
        let mut coming = false;
        if !allowance.is_endless() {
            let small = |id: &&str| catalog.size(id).is_some_and(|(width, height)| width * height <= SMALL);
            let large: Vec<&str> = missing.extract_if(.., |id| !small(&&**id)).collect();
            for id in large {
                match self.fetch(gpu, catalog, id, allowance) {
                    None => coming = true,
                    Some(pixels) => uploaded += allowance.spend(|| self.hold(gpu, layout, catalog, id, pixels))?,
                }
            }
        }
        // A page can bring dozens of pictures. A few at a time bounds the decoded pixels held at once.
        for group in missing.chunks(16) {
            let decoded = allowance.share(group, |id| decode(gpu, catalog.file(id).expect("only pictures that are here are missing"), id));
            for (id, pixels) in group.iter().zip(decoded) {
                match pixels {
                    None => coming = true,
                    Some(pixels) => uploaded += allowance.spend(|| self.hold(gpu, layout, catalog, id, pixels))?,
                }
            }
        }
        if !coming {
            // Until then the page before is still shown.
            self.let_go();
        }
        Ok((uploaded, coming))
    }
    /// A picture from the threads beside the frames; None until one has decoded it and this frame has time for it.
    fn fetch(&mut self, gpu: Gpu, catalog: &Catalog, id: &str, allowance: &Allowance) -> Option<R<Decoded>> {
        let ahead = self.ahead.get_or_insert_with(|| Beside::new("unone-ui-pictures"));
        let file = catalog.file(id).expect("only pictures that are here are missing");
        if !ahead.available() {
            return Some(decode(gpu, file, id));
        }
        if allowance.is_spent() {
            return None;
        }
        let job = || {
            let (device, queue, file, id) = (gpu.0.clone(), gpu.1.clone(), file.clone(), id.to_owned());
            Ok(Box::new(move || decode((&device, &queue), &file, &id)) as Job<_>)
        };
        ahead.take(id, job).transpose().map(|taken| taken.and_then(|pixels| pixels))
    }
    /// Keeps a decoded picture; returns its bytes.
    fn hold(&mut self, gpu: Gpu, layout: &wgpu::BindGroupLayout, catalog: &Catalog, id: &str, decoded: R<Decoded>) -> R<u64> {
        // One that cannot be read is held as a clear pixel, so it is not decoded again.
        let Decoded { texture, bytes } = catalog.leave_out(decoded)?.unwrap_or_else(|| give(gpu, &[([1, 1], vec![0; 4])]));
        let group = gpu.0.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ui picture"),
            layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&texture.create_view(&Default::default())) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
            ],
        });
        self.held.insert(id.to_owned(), Picture { group, bytes, used: self.turn });
        Ok(bytes)
    }
    fn let_go(&mut self) {
        let mut idle: Vec<(u64, String, u64)> = self.held.iter().filter(|(_, p)| p.used != self.turn)
            .map(|(id, p)| (p.used, id.clone(), p.bytes)).collect();
        let mut bytes: u64 = idle.iter().map(|(_, _, bytes)| bytes).sum();
        idle.sort();
        for (_, id, size) in idle {
            if bytes <= KEPT_BYTES { break; }
            bytes -= size;
            self.held.remove(&id);
        }
    }
}

/// The rectangle a whole picture covers and the part of it that shows.
fn fitted(fit: UiImageFit, [iw, ih]: [f64; 2], [x, y, w, h]: [f64; 4]) -> ([f64; 4], [f64; 4]) {
    let whole = [0., 0., iw, ih];
    match fit {
        UiImageFit::Stretch => ([x, y, w, h], whole),
        UiImageFit::Cover => {
            let scale = (w / iw).max(h / ih);
            let (sw, sh) = (w / scale, h / scale);
            ([x, y, w, h], [(iw - sw) / 2., (ih - sh) / 2., sw, sh])
        }
        _ => {
            let scale = (w / iw).min(h / ih);
            let (dw, dh) = (iw * scale, ih * scale);
            ([x + (w - dw) / 2., y + (h - dh) / 2., dw, dh], whole)
        }
    }
}

/// The part of a picture that shows where it is `size` pixels large, and how far it may be read, both as shares of the picture.
pub(super) fn window([iw, ih]: [f64; 2], size: [f64; 2], source: [f64; 4], bounds: [f64; 4]) -> ([f64; 4], [f64; 4]) {
    let edge = |axis: usize| {
        let shrink = (source[axis + 2] / size[axis]).max(1.);
        (shrink * 0.5).min(bounds[axis + 2] / 2.)
    };
    let (ex, ey) = (edge(0), edge(1));
    let window = [source[0] / iw, source[1] / ih, (source[0] + source[2]) / iw, (source[1] + source[3]) / ih];
    let limits = [(bounds[0] + ex) / iw, (bounds[1] + ey) / ih, (bounds[0] + bounds[2] - ex) / iw, (bounds[1] + bounds[3] - ey) / ih];
    (window, limits)
}

struct Pen<'a> {
    leaf: LeafBox,
    opacity: f64,
    surface: [u32; 2],
    out: &'a mut Vec<(String, Instance)>,
}
impl Pen<'_> {
    /// `slant`: how far the top edge falls and the left edge runs sideways, in pixels; a turned picture may have negative sides.
    /// `bounds` is the part of the picture that may be read at all, so a crop never shows its neighbours.
    fn put(&mut self, asset: &str, image: [f64; 2], dest: [f64; 4], slant: [f64; 2], source: [f64; 4], bounds: [f64; 4], opacity: f64, tint: [f64; 3]) {
        let size = [dest[2].hypot(slant[0]), dest[3].hypot(slant[1])];
        if size[0] <= 0. || size[1] <= 0. { return; }
        let (window, limits) = window(image, size, source, bounds);
        self.out.push((asset.to_owned(), Instance::picture(self.surface, dest, slant, window, limits,
            [self.leaf.x, self.leaf.y, self.leaf.w, self.leaf.h], self.leaf.radius, self.opacity * opacity, tint)));
    }
}

/// The instances of an image leaf, in the order they are painted.
pub(super) fn instances(catalog: &Catalog, index: usize, node: &UiNode, surface: [u32; 2]) -> R<Vec<(String, Instance)>> {
    let leaf = LeafBox::new(index, node, surface[0], surface[1]);
    let mut out = Vec::new();
    let mut pen = Pen { leaf, opacity: node.style().and_then(|s| s.opacity).unwrap_or(1.), surface, out: &mut out };
    const PLAIN: [f64; 3] = [1.; 3];
    match node {
        UiNode::Image { id, asset, fit, slice, .. } => {
            let Some((iw, ih)) = catalog.size(asset) else {
                if !catalog.on_its_way(asset) { catalog.picture(asset)?; }
                return Ok(out);
            };
            let [cx, cy, cw, ch] = leaf.content;
            let Some(slice) = slice else {
                let (dest, source) = fitted(*fit, [iw, ih], leaf.content);
                pen.put(asset, [iw, ih], dest, [0.; 2], source, [0., 0., iw, ih], 1., PLAIN);
                return Ok(out);
            };
            let patches = slice.patches(iw, ih, cw.max(f64::EPSILON), ch.max(f64::EPSILON), leaf.surface_height)
                .map_err(|e| format!("{e}; node={id}; asset={asset}"));
            let Some(patches) = catalog.leave_out(patches)? else { return Ok(out) };
            let whole = slice.source.unwrap_or(UiRect { x: 0., y: 0., width: iw, height: ih });
            for (s, d) in patches {
                pen.put(asset, [iw, ih], [cx + d.x, cy + d.y, d.width, d.height], [0.; 2], [s.x, s.y, s.width, s.height],
                    [whole.x, whole.y, whole.width, whole.height], 1., PLAIN);
            }
        }
        UiNode::ImageBatch { id, quads, .. } => {
            let (fw, fh) = (f64::from(surface[0]), f64::from(surface[1]));
            for (at, quad) in quads.iter().enumerate() {
                let Some((iw, ih)) = catalog.size(&quad.asset) else {
                    if !catalog.on_its_way(&quad.asset) { catalog.picture(&quad.asset)?; }
                    continue;
                };
                let s = quad.source_for_size(iw, ih).map_err(|e| format!("{e}; asset={}; quad={at}; batch={id}", quad.asset));
                let Some(s) = catalog.leave_out(s)? else { continue };
                let r = quad.rect;
                let source = [s.x, s.y, s.width, s.height];
                let (dest, slant) = match quad.transform {
                    None => ([r.x * fw / 100., (100. - r.y - r.height) * fh / 100., r.width * fw / 100., r.height * fh / 100.], [0.; 2]),
                    Some(t) => {
                        let (x, y) = t.point(r.x, r.y + r.height);
                        ([x * fw / 100., (100. - y) * fh / 100., t.a * r.width * fw / 100., t.d * r.height * fh / 100.],
                            [-t.b * r.width * fh / 100., -t.c * r.height * fw / 100.])
                    }
                };
                pen.put(&quad.asset, [iw, ih], dest, slant,
                    source, source, quad.opacity.unwrap_or(1.), quad.tint.unwrap_or(PLAIN));
            }
        }
        _ => {}
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::super::surface::Surface;
    use serde_json::json;
    use std::collections::BTreeMap;

    fn render(surface: &mut Surface, device: &wgpu::Device, queue: &wgpu::Queue, package: &crate::Package, children: serde_json::Value, [w, h]: [u32; 2]) -> Vec<u8> {
        let tree = unone_engine::UiTree::from_json(json!({"kind":"screen","id":"s","node":"s","children":children})).unwrap();
        surface.prepare(device, queue, Some(&tree), &BTreeMap::new(), w, h, package).unwrap();
        let size = wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 };
        let target = device.create_texture(&wgpu::TextureDescriptor { label: None, size, mip_level_count: 1, sample_count: 1,
            dimension: wgpu::TextureDimension::D2, format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC, view_formats: &[] });
        let row = (w * 4).next_multiple_of(256);
        let buffer = device.create_buffer(&wgpu::BufferDescriptor { label: None, size: u64::from(row * h),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
        let mut encoder = device.create_command_encoder(&Default::default());
        assert!(surface.shows());
        surface.draw(&mut Surface::over(&mut encoder, &target.create_view(&Default::default()), None));
        encoder.copy_texture_to_buffer(target.as_image_copy(), wgpu::TexelCopyBufferInfo { buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(h) } }, size);
        queue.submit([encoder.finish()]);
        buffer.slice(..).map_async(wgpu::MapMode::Read, |result| result.unwrap());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let mapped = buffer.slice(..).get_mapped_range().unwrap();
        mapped.chunks(row as usize).flat_map(|line| line[..(w * 4) as usize].to_vec()).collect()
    }

    #[test]
    #[ignore = "requires a native GPU; run explicitly on a verified host"]
    fn a_released_game_goes_on_without_a_picture_that_cannot_be_drawn() {
        pollster::block_on(async {
            let adapter = wgpu::Instance::default().request_adapter(&wgpu::RequestAdapterOptions::default()).await.unwrap();
            let (device, queue) = adapter.request_device(&wgpu::DeviceDescriptor::default()).await.unwrap();
            let mut png = Vec::new();
            image::RgbaImage::from_pixel(60, 60, image::Rgba([200, 100, 40, 255])).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
            // Its header reads, its pixels do not.
            let broken = png[..png.len() / 2].to_vec();
            let package = crate::Package { on_demand: None, digest: String::new(), files: BTreeMap::from([
                ("content/assets.json".into(), br#"{"assets":[{"kind":"texture2d","id":"texture://good","source":"good.png"},{"kind":"texture2d","id":"texture://broken","source":"broken.png"}]}"#.to_vec()),
                ("content/presentation.json".into(), b"{}".to_vec()), ("content/good.png".into(), png), ("content/broken.png".into(), broken)]) };
            let page = |x: f64| json!([{"kind":"image_batch","id":"page","rect":{"x":0,"y":0,"width":100,"height":100},"quads":[
                {"asset":"texture://good","rect":{"x":0,"y":0,"width":20,"height":100}},
                {"asset":"texture://good","rect":{"x":20,"y":0,"width":20,"height":100},"source":{"x":0,"y":0,"width":61,"height":60}},
                {"asset":"texture://nowhere","rect":{"x":40,"y":0,"width":20,"height":100}},
                {"asset":"texture://broken","rect":{"x":60,"y":0,"width":20,"height":100}},
                {"asset":"texture://good","rect":{"x":x,"y":0,"width":20,"height":100}}]}]);
            let mut surface = Surface::new(&device, wgpu::TextureFormat::Rgba8UnormSrgb, &package).unwrap();
            let tree = unone_engine::UiTree::from_json(json!({"kind":"screen","id":"s","node":"s","children":page(80.)})).unwrap();
            assert!(surface.prepare(&device, &queue, Some(&tree), &BTreeMap::new(), 100, 40, &package).is_err(), "strict: a tool run stops");
            surface.leave_out_bad_pictures(true);
            for x in [80., 79.9] {
                let pixels = render(&mut surface, &device, &queue, &package, page(x), [100, 40]);
                let shown = [10, 30, 50, 70, 90].map(|column| pixels[(20 * 100 + column) * 4 + 3]);
                assert_eq!(shown, [255, 0, 0, 0, 255], "the good pictures before and after the bad ones");
            }
            let seen = surface.picture_errors();
            assert_eq!(seen.picture_errors, 5, "the unreadable file once, the other two with each page: {seen:?}");
            assert!(seen.last_picture_error.unwrap().starts_with("UI_IMAGE_UNAVAILABLE: texture://nowhere"));
        });
    }

    #[test]
    #[ignore = "requires a native GPU; run explicitly on a verified host"]
    fn gpu_frames_have_no_seams_and_a_moving_picture_uploads_nothing() {
        pollster::block_on(async {
            let adapter = wgpu::Instance::default().request_adapter(&wgpu::RequestAdapterOptions::default()).await.unwrap();
            let (device, queue) = adapter.request_device(&wgpu::DeviceDescriptor::default()).await.unwrap();
            let mut png = Vec::new();
            image::RgbaImage::from_pixel(60, 60, image::Rgba([200, 100, 40, 255])).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
            let package = crate::Package { on_demand: None, digest: String::new(), files: BTreeMap::from([
                ("content/assets.json".into(), br#"{"assets":[{"kind":"texture2d","id":"texture://frame","source":"frame.png"}]}"#.to_vec()),
                ("content/presentation.json".into(), b"{}".to_vec()), ("content/frame.png".into(), png)]) };
            let mut surface = Surface::new(&device, wgpu::TextureFormat::Rgba8UnormSrgb, &package).unwrap();
            let frame = |x: f64, opacity: f64| json!([{"kind":"image","id":"frame","asset":"texture://frame","rect":{"x":x,"y":7.3,"width":71.7,"height":80.9},
                "style":{"opacity":opacity},"slice":{"left":13,"top":13,"right":13,"bottom":13,"pixels_per_unit":1.37}}]);
            for x in [10.13, 10.47, 11.91] {
                let pixels = render(&mut surface, &device, &queue, &package, frame(x, 1.), [333, 217]);
                assert!(x < 10.2 || surface.upload_bytes() < 4096, "only numbers travel: {}", surface.upload_bytes());
                for y in 45..195 {
                    for column in 45..265 {
                        let p = &pixels[(y * 333 + column) * 4..][..4];
                        assert!(p.iter().zip([200, 100, 40, 255]).all(|(a, b)| a.abs_diff(b) <= 1), "seam at {column},{y}: {p:?}");
                    }
                }
            }
            let pixels = render(&mut surface, &device, &queue, &package, frame(10., 0.5), [333, 217]);
            assert!(pixels[(100 * 333 + 150) * 4 + 3].abs_diff(128) <= 1, "opacity");
            // A coloured box costs numbers, whatever changes about it, and looks as the rasterizer draws it.
            for alpha in [1., 0.6] {
                let boxed = json!([{"kind":"panel","id":"p","rect":{"x":10.1,"y":12.3,"width":61.7,"height":70.9},
                    "style":{"background":[0.8,0.3,0.1,alpha],"border_color":[0.1,0.5,0.9,alpha],"border_width":4,"border_radius":12}}]);
                let pixels = render(&mut surface, &device, &queue, &package, boxed.clone(), [300, 200]);
                assert!(surface.upload_bytes() < 4096);
                let tree = unone_engine::UiTree::from_json(json!({"kind":"screen","id":"s","node":"s","children":boxed})).unwrap();
                let expected = super::super::raster::Rasterizer::new(&package).unwrap().rasterize_tree(&tree, 300, 200).unwrap();
                for (at, (a, b)) in pixels.chunks(4).zip(expected.chunks(4)).enumerate() {
                    // The rasterizer softens an edge up to three times (box, border and clip), so there it is fainter.
                    assert!((-24..=100).contains(&(i32::from(a[3]) - i32::from(b[3]))), "edge at {},{}: {a:?} {b:?}", at % 300, at / 300);
                }
                for (x, y) in [(150, 100), (60, 100), (33, 100), (150, 37), (45, 50)] {
                    let (a, b) = (&pixels[(y * 300 + x) * 4..][..4], &expected[(y * 300 + x) * 4..][..4]);
                    // A translucent colour lies on the test's black target, so only its alpha compares.
                    let from = if alpha < 1. { 3 } else { 0 };
                    assert!(a[from..].iter().zip(&b[from..]).all(|(a, b)| a.abs_diff(*b) <= 3), "colour at {x},{y}: {a:?} {b:?}");
                }
            }
        });
    }

    #[test]
    #[ignore = "requires a native GPU; run explicitly on a verified host"]
    fn gpu_turned_quads_look_as_the_rasterizer_draws_them() {
        pollster::block_on(async {
            let adapter = wgpu::Instance::default().request_adapter(&wgpu::RequestAdapterOptions::default()).await.unwrap();
            let (device, queue) = adapter.request_device(&wgpu::DeviceDescriptor::default()).await.unwrap();
            let picture = image::RgbaImage::from_fn(64, 64, |x, y| image::Rgba([if x < 32 { 230 } else { 30 }, if y < 32 { 220 } else { 40 }, 90, 255]));
            let mut png = Vec::new();
            picture.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
            let package = crate::Package { on_demand: None, digest: String::new(), files: BTreeMap::from([
                ("content/assets.json".into(), br#"{"assets":[{"kind":"texture2d","id":"texture://p","source":"p.png"}]}"#.to_vec()),
                ("content/presentation.json".into(), b"{}".to_vec()), ("content/p.png".into(), png)]) };
            let mut surface = Surface::new(&device, wgpu::TextureFormat::Rgba8UnormSrgb, &package).unwrap();
            // turned, slanted, mirrored, and leaving the batch
            for [a, b, c, d, tx, ty] in [[20., 30., -15., 40., 40., 20.], [30., 0., 12., 50., 30., 25.], [-40., 9., 0., 45., 70., 25.], [60., 50., -25., 60., 65., 30.]] {
                let node = json!([{"kind":"image_batch","id":"q","rect":{"x":0,"y":0,"width":80,"height":100},"quads":[
                    {"asset":"texture://p","rect":{"x":0,"y":0,"width":1,"height":1},"transform":{"a":a,"b":b,"c":c,"d":d,"tx":tx,"ty":ty}}]}]);
                let pixels = render(&mut surface, &device, &queue, &package, node.clone(), [300, 200]);
                let tree = unone_engine::UiTree::from_json(json!({"kind":"screen","id":"s","node":"s","children":node})).unwrap();
                let expected = super::super::raster::Rasterizer::new(&package).unwrap().rasterize_tree(&tree, 300, 200).unwrap();
                let (mut inside, mut off) = (0, 0);
                for (a, b) in pixels.chunks(4).zip(expected.chunks(4)) {
                    inside += usize::from(b[3] == 255);
                    off += usize::from(a.iter().zip(b).any(|(a, b)| a.abs_diff(*b) > 24));
                }
                // Only the pixels along edges may differ.
                assert!(inside > 2000 && off * 12 < inside, "{off} of {inside} pixels differ for {a} {b} {c} {d}");
            }
        });
    }
}
