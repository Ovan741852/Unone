//! The game's picture in place of the mouse pointer (`api.ui.setCursor`): one instance over everything else, at the mouse.
use unone_engine::{CursorFilter, UiCursor, UiRect};

use super::{
    catalog::Catalog,
    pictures::{Gpu, Pictures, window},
    quads::{INSTANCE_BYTES, Instance},
};
use crate::{R, beside::Allowance};

/// What stands where the mouse is.
#[derive(Default, PartialEq)]
enum Shown {
    /// The system's own pointer: the game declared none, its picture is not here yet, or there is no mouse over the window.
    #[default]
    System,
    Nothing,
    Picture(String, CursorFilter),
}

pub(super) struct Pointer {
    shown: Shown,
    smooth: Pictures,
    hard: Pictures,
    instance: wgpu::Buffer,
    /// Why the picture last asked for cannot be drawn. It is asked for in every frame and told once.
    refused: Option<String>,
}

/// The GPU, and what the pictures of a UI are bound with.
pub(super) struct Canvas<'a> {
    pub gpu: Gpu<'a>,
    pub layout: &'a wgpu::BindGroupLayout,
    pub size: [u32; 2],
}

impl Pointer {
    pub(super) fn new(device: &wgpu::Device) -> Self {
        let instance = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("ui pointer"),
            size: INSTANCE_BYTES,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            shown: Shown::System,
            smooth: Pictures::new(device, wgpu::FilterMode::Linear),
            hard: Pictures::new(device, wgpu::FilterMode::Nearest),
            instance,
            refused: None,
        }
    }

    /// Whether the system has to put its own pointer away.
    pub(super) fn replaces_system(&self) -> bool {
        self.shown != Shown::System
    }

    pub(super) fn shows_picture(&self) -> bool {
        matches!(self.shown, Shown::Picture(..))
    }

    /// No picture this frame: `hidden` when the game wants no pointer at all.
    pub(super) fn put_away(&mut self, hidden: bool) {
        self.shown = if hidden { Shown::Nothing } else { Shown::System };
    }

    /// Puts the picture's hotspot at `at`. `read` is what came of reading its file: false while it is being read.
    pub(super) fn aim(&mut self, canvas: &Canvas, catalog: &Catalog, read: R<bool>, cursor: &UiCursor, at: [f64; 2]) -> R<()> {
        self.shown = Shown::System;
        match read.and_then(|here| if here { self.upload(canvas, catalog, cursor, at) } else { Ok(Shown::System) }) {
            Ok(shown) => self.shown = shown,
            Err(error) if self.refused.as_ref() == Some(&error) => {}
            Err(error) => {
                self.refused = Some(error.clone());
                catalog.leave_out::<()>(Err(error))?;
            }
        }
        Ok(())
    }

    fn upload(&mut self, canvas: &Canvas, catalog: &Catalog, cursor: &UiCursor, at: [f64; 2]) -> R<Shown> {
        let UiCursor::Image { asset, filter, .. } = cursor else { return Ok(Shown::System) };
        let Some((width, height)) = catalog.size(asset) else {
            return match catalog.on_its_way(asset) {
                true => Ok(Shown::System),
                false => Err(format!("UI_IMAGE_UNAVAILABLE: {asset}; a cursor needs a declared PNG, JPEG, WebP or KTX2 picture")),
            };
        };
        if catalog.is_drawing(asset) {
            return Err(format!("UI_IMAGE_UNAVAILABLE: {asset} is an SVG; a cursor needs a PNG, JPEG, WebP or KTX2 picture"));
        }
        let instance = instance(cursor, [width, height], at, canvas.size)?;
        // It is small, and there is nothing else to show meanwhile: it is made in the frame that brings it.
        self.pictures_mut(*filter).load(canvas.gpu, canvas.layout, catalog, &[(asset.as_str(), [width, height])].into(), &mut Allowance::endless())?;
        canvas.gpu.1.write_buffer(&self.instance, 0, bytemuck::bytes_of(&instance));
        Ok(Shown::Picture(asset.clone(), *filter))
    }

    fn pictures_mut(&mut self, filter: CursorFilter) -> &mut Pictures {
        match filter {
            CursorFilter::Linear => &mut self.smooth,
            CursorFilter::Nearest => &mut self.hard,
        }
    }

    /// Draws with the UI's pipeline, which the pass has already.
    pub(super) fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        let Shown::Picture(asset, filter) = &self.shown else { return };
        let pictures = if *filter == CursorFilter::Linear { &self.smooth } else { &self.hard };
        let Some(group) = pictures.group(asset) else { return };
        pass.set_vertex_buffer(0, self.instance.slice(..));
        pass.set_bind_group(0, group, &[]);
        pass.draw(0..6, 0..1);
    }

    /// A picture whose file changed is read again.
    pub(super) fn changed(&mut self, asset: &str) {
        self.smooth.changed(asset);
        self.hard.changed(asset);
        self.refused = None;
    }
}

/// The picture stretched away from its hotspot, then turned around it, then moved from the whole pixel at `at`.
fn instance(cursor: &UiCursor, image @ [iw, ih]: [f64; 2], at: [f64; 2], surface: [u32; 2]) -> R<Instance> {
    let UiCursor::Image { asset, width, height, hotspot_x, hotspot_y, source, rotation, scale_x, scale_y, offset_x, offset_y, .. } = cursor
    else {
        return Err("UI_CURSOR_INVALID: only an image is drawn".into());
    };
    let part = source.unwrap_or(UiRect { x: 0., y: 0., width: iw, height: ih });
    if part.x + part.width > iw || part.y + part.height > ih {
        return Err(format!("UI_CURSOR_SOURCE_BOUNDS: {} {} {} {} is not in {asset} ({iw}x{ih})", part.x, part.y, part.width, part.height));
    }
    let unit = cursor.unit(f64::from(surface[1]));
    // Whole pixels, so that a picture at rest is sharp.
    let whole = |declared: u32| (f64::from(declared) * unit).round();
    let (sin, cos) = rotation.sin_cos();
    let (w, hx) = (whole(*width).max(1.) * scale_x, whole(*hotspot_x) * scale_x);
    let (h, hy) = (whole(*height).max(1.) * scale_y, whole(*hotspot_y) * scale_y);
    let [x, y] = [at[0].round() + offset_x * unit, at[1].round() + offset_y * unit];
    let dest = [x - hx * cos + hy * sin, y - hx * sin - hy * cos, w * cos, h * cos];
    let source = [part.x, part.y, part.width, part.height];
    let (shown, limits) = window(image, [w.abs(), h.abs()], source, source, 1.);
    let everywhere = [0., 0., f64::from(surface[0]), f64::from(surface[1])];
    Ok(Instance::picture(surface, dest, [w * sin, -h * sin], shown, limits, everywhere, 0., 1., [1.; 3]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn cursor(more: serde_json::Value) -> UiCursor {
        let mut all = json!({"kind": "image", "asset": "texture://hand", "width": 40, "height": 20, "hotspot_x": 10, "hotspot_y": 5, "filter": "linear"});
        all.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        UiCursor::from_json(all).unwrap()
    }

    #[test]
    fn the_hotspot_stays_at_the_mouse_however_the_picture_is_turned() {
        let place = |more| instance(&cursor(more), [80., 40.], [100.4, 59.6], [200, 100]).unwrap().corners([200, 100]);
        let near = |a: [[f64; 2]; 3], b: [[f64; 2]; 3]| a.iter().flatten().zip(b.iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-3);
        // The top left, top right and bottom left corners.
        assert!(near(place(json!({})), [[90., 55.], [130., 55.], [90., 75.]]), "{:?}", place(json!({})));
        let quarter = std::f64::consts::FRAC_PI_2;
        assert!(near(place(json!({"rotation": quarter})), [[105., 50.], [105., 90.], [85., 50.]]), "clockwise");
        assert!(near(place(json!({"scale_x": -2, "scale_y": 0.5})), [[120., 57.5], [40., 57.5], [120., 67.5]]), "mirrored and flat");
        assert!(near(place(json!({"size": 10})), [[95., 57.], [115., 57.], [95., 67.]]), "a tenth of 100 lines tall");
        assert!(
            near(place(json!({"size": 10, "offset_x": 8, "offset_y": -4})), [[99., 55.], [119., 55.], [99., 65.]]),
            "moved in its own pixels"
        );
    }

    #[test]
    fn a_part_beyond_the_picture_is_an_error() {
        let part = |x: f64| cursor(json!({"source": {"x": x, "y": 0, "width": 40, "height": 40}}));
        assert!(instance(&part(40.), [80., 40.], [0., 0.], [200, 100]).is_ok());
        let error = instance(&part(41.), [80., 40.], [0., 0.], [200, 100]).err().unwrap();
        assert_eq!(error, "UI_CURSOR_SOURCE_BOUNDS: 41 0 40 40 is not in texture://hand (80x40)");
    }

    /// What a surface shows where there is nothing but the pointer.
    fn render(surface: &super::super::Surface, device: &wgpu::Device, queue: &wgpu::Queue, side: u32) -> Vec<u8> {
        let size = wgpu::Extent3d { width: side, height: side, depth_or_array_layers: 1 };
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            view_formats: &[],
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        });
        let row = (side * 4).next_multiple_of(256);
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(row * side),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        surface.draw_pointer(&mut super::super::Surface::over(&mut encoder, &target.create_view(&Default::default()), None));
        encoder.copy_texture_to_buffer(
            target.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(side) },
            },
            size,
        );
        queue.submit([encoder.finish()]);
        buffer.slice(..).map_async(wgpu::MapMode::Read, |result| result.unwrap());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let mapped = buffer.slice(..).get_mapped_range().unwrap();
        mapped.chunks(row as usize).flat_map(|line| line[..(side * 4) as usize].to_vec()).collect()
    }

    #[test]
    #[ignore = "requires a native GPU; run explicitly on a verified host"]
    fn gpu_the_picture_stands_at_the_mouse_and_the_system_pointer_comes_back_without_it() {
        pollster::block_on(async {
            let adapter = wgpu::Instance::default().request_adapter(&wgpu::RequestAdapterOptions::default()).await.unwrap();
            let (device, queue) = adapter.request_device(&wgpu::DeviceDescriptor::default()).await.unwrap();
            // Two cells side by side: red, then one with green over blue.
            let picture = image::RgbaImage::from_fn(40, 20, |x, y| {
                image::Rgba(match (x < 20, y < 10) {
                    (true, _) => [255, 0, 0, 255],
                    (_, true) => [0, 255, 0, 255],
                    _ => [0, 0, 255, 255],
                })
            });
            let mut png = Vec::new();
            picture.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
            let package = crate::Package {
                on_demand: None, code: Default::default(),
                digest: String::new(),
                files: std::collections::BTreeMap::from([
                    (
                        "content/assets.json".into(),
                        br#"{"assets":[{"kind":"texture2d","id":"texture://hand","source":"hand.png"}]}"#.to_vec(),
                    ),
                    ("content/presentation.json".into(), b"{}".to_vec()),
                    ("content/hand.png".into(), png),
                ]),
            };
            let mut surface = super::super::Surface::new(&device.clone().into(), wgpu::TextureFormat::Rgba8UnormSrgb, &package).unwrap();
            let second = cursor(
                json!({"width": 20, "hotspot_x": 0, "hotspot_y": 0, "size": 20, "source": {"x": 20, "y": 0, "width": 20, "height": 20}}),
            );
            let mouse = Some([50., 40.]);
            surface.point(&device, &queue, Some(&second), mouse, [100, 100], &package).unwrap();
            assert!(surface.replaces_pointer() && surface.shows_pointer());
            let pixels = render(&surface, &device, &queue, 100);
            let at = |pixels: &[u8], x: usize, y: usize| <[u8; 4]>::try_from(&pixels[(y * 100 + x) * 4..][..4]).unwrap();
            assert_eq!(
                [at(&pixels, 51, 41), at(&pixels, 68, 58), at(&pixels, 49, 41), at(&pixels, 51, 39), at(&pixels, 71, 41)],
                [[0, 255, 0, 255], [0, 0, 255, 255], [0; 4], [0; 4], [0; 4]],
                "its top left corner at the mouse, and nothing of the other cell"
            );
            let turned = cursor(json!({"width": 20, "hotspot_x": 0, "hotspot_y": 0, "size": 20, "rotation": std::f64::consts::FRAC_PI_2,
                "source": {"x": 20, "y": 0, "width": 20, "height": 20}}));
            surface.point(&device, &queue, Some(&turned), mouse, [100, 100], &package).unwrap();
            let pixels = render(&surface, &device, &queue, 100);
            assert_eq!(
                [at(&pixels, 48, 42), at(&pixels, 32, 58), at(&pixels, 52, 42)],
                [[0, 255, 0, 255], [0, 0, 255, 255], [0; 4]],
                "clockwise"
            );

            surface.point(&device, &queue, Some(&UiCursor::Hidden), mouse, [100, 100], &package).unwrap();
            assert!(surface.replaces_pointer() && !surface.shows_pointer());
            surface.point(&device, &queue, Some(&second), None, [100, 100], &package).unwrap();
            assert!(!surface.replaces_pointer(), "no mouse over the window");
            let wrong = cursor(json!({"source": {"x": 30, "y": 0, "width": 20, "height": 20}}));
            assert!(surface.point(&device, &queue, Some(&wrong), mouse, [100, 100], &package).is_err(), "strict: a tool run stops");
            surface.leave_out_bad_pictures(true);
            for _ in 0..3 {
                surface.point(&device, &queue, Some(&cursor(json!({"asset": "texture://nowhere"}))), mouse, [100, 100], &package).unwrap();
            }
            assert!(!surface.replaces_pointer());
            assert_eq!(surface.picture_errors().picture_errors, 1, "told once");
        });
    }
}
