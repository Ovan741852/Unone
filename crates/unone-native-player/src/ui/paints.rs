//! What a rectangle of the page needs the GPU to work out for each pixel. Most of a page is pictures that no rounded box
//! cuts and no neighbour in their file can show in: working that out all the same took more than half of a page's time.
use super::quads::{Instance, tile_pipeline};
use crate::gpu_code::{GpuDevice, Group};

/// The functions of ui.wgsl that draw a rectangle. All show the same where more than one can draw it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Paint {
    /// Everything there is: tiles, borders, and what a box cuts softly.
    Any,
    /// A picture that no box cuts.
    Part,
    /// The same where no pixel reads beyond what may be read of it.
    Whole,
    /// A letter that no box cuts.
    Letter,
    /// One colour.
    Fill,
}

/// A paint for a rectangle, and the share of the screen it covers.
#[derive(Clone, Copy)]
pub(super) struct Painted {
    pub(super) paint: Paint,
    pub(super) share: f64,
}

/// So much of a pixel makes no difference to see.
const NOTHING: f64 = 1e-3;

/// The first and the last middle of a pixel between two edges, on a screen of so many; None when there is none.
fn middles(from: f64, to: f64, screen: u32) -> Option<[f64; 2]> {
    let first = (from.min(to) - 0.5 - NOTHING).ceil().max(0.) + 0.5;
    let last = (from.max(to) - 0.5 + NOTHING).floor().min(f64::from(screen) - 1.) + 0.5;
    (first <= last).then_some([first, last])
}

impl Painted {
    /// What draws `instance` on a screen of that size. Only pixels' middles count: no other place of it is ever asked for.
    pub(super) fn of(instance: &Instance, screen: [u32; 2]) -> Self {
        let edges = instance.edges(screen);
        let around = instance.around(screen);
        let [Some(x), Some(y)] = [0, 1].map(|axis| middles(around[axis][0], around[axis][1], screen[axis])) else {
            return Self { paint: Paint::Any, share: 0. };
        };
        let seen = [x, y];
        let share = seen.iter().zip(screen).map(|([first, last], size)| (last - first + 1.) / f64::from(size)).product();
        let uncut = || seen.iter().zip(instance.cut()).all(|([first, last], [from, to])| *first >= from - NOTHING && *last <= to + NOTHING);
        let within = || !instance.is_turned() && (0..2).all(|axis| {
            let [from, to] = edges[axis];
            let (window, [least, most]) = instance.read(axis);
            let at = |middle: f64| window[0] + (middle - from) / (to - from) * (window[1] - window[0]);
            let slack = (window[1] - window[0]).abs() / (to - from).abs() * NOTHING;
            seen[axis].iter().all(|middle| (least - slack..=most + slack).contains(&at(*middle)))
        });
        let paint = match instance.kind() {
            Kind::Picture if uncut() => if within() { Paint::Whole } else { Paint::Part },
            Kind::Letter if uncut() => Paint::Letter,
            Kind::Box { border: false } if uncut() => Paint::Fill,
            _ => Paint::Any,
        };
        Self { paint, share }
    }
}

/// What an instance shows; ui.wgsl tells them apart by the same number.
pub(super) enum Kind {
    Tile,
    Picture,
    Box { border: bool },
    Letter,
}

/// A pipeline for each paint.
pub(super) struct Paints([wgpu::RenderPipeline; 5]);

impl Paints {
    pub(super) fn new(device: &GpuDevice, format: wgpu::TextureFormat, layout: &Group) -> Self {
        let program = device.wgsl("ui", include_str!("../ui.wgsl"), &[layout]);
        Self([["vs", "fs"], ["vs_picture", "fs_part"], ["vs_picture", "fs_whole"], ["vs_ink", "fs_letter"], ["vs_ink", "fs_fill"]]
            .map(|functions| tile_pipeline(device, &program, functions, format)))
    }

    pub(super) fn of(&self, paint: Paint) -> &wgpu::RenderPipeline {
        &self.0[paint as usize]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::quads::Sheets;

    const SCREEN: [u32; 2] = [64, 48];
    const EVERYWHERE: [f64; 4] = [-9., -9., 99., 99.];

    fn picture(dest: [f64; 4], slant: [f64; 2], limits: [f64; 4], cut: [f64; 4], radius: f64) -> Instance {
        Instance::picture(SCREEN, dest, slant, [0.25, 0.25, 0.75, 0.75], limits, cut, radius, 0.8, [1., 0.5, 0.25])
    }

    fn paint(instance: Instance) -> Paint {
        Painted::of(&instance, SCREEN).paint
    }

    #[test]
    fn a_rectangle_gets_the_least_that_draws_it_right() {
        let (all, tight) = ([0., 0., 1., 1.], [0.3, 0.3, 0.7, 0.7]);
        let screen = [0., 0., 64., 48.];
        assert_eq!(paint(picture(screen, [0.; 2], all, screen, 0.)), Paint::Whole);
        assert_eq!(paint(picture(screen, [0.; 2], tight, screen, 0.)), Paint::Part, "a neighbour in the file would show");
        assert_eq!(paint(picture([8., 8., 32., 32.], [3., 0.], all, EVERYWHERE, 0.)), Paint::Part, "a turned one");
        assert_eq!(paint(picture([8., 8., 32., 32.], [0.; 2], all, [8., 8., 32., 32.], 6.)), Paint::Any, "round corners");
        assert_eq!(paint(picture([16., 16., 8., 8.], [0.; 2], all, [8., 8., 32., 32.], 6.)), Paint::Whole, "far from the corners");
        assert_eq!(paint(picture([8.3, 8., 32., 32.], [0.; 2], all, [8.3, 8., 32., 32.], 0.)), Paint::Any, "an edge inside a pixel is soft");
        assert_eq!(paint(Instance::letter(SCREEN, [4., 4., 8., 8.], [0., 0., 1., 1.], EVERYWHERE, [1.; 4], 1.)), Paint::Letter);
        assert_eq!(paint(Instance::letter(SCREEN, [4., 4., 8., 8.], [0., 0., 1., 1.], [6., 4., 9., 9.], [1.; 4], 1.)), Paint::Any, "cut");
        assert_eq!(paint(Instance::tile(SCREEN, screen, [0., 0., 1., 1.], 1.)), Paint::Any);
        let gone = Painted::of(&picture([-40., 0., 20., 20.], [0.; 2], all, EVERYWHERE, 0.), SCREEN);
        assert_eq!((gone.paint, gone.share), (Paint::Any, 0.));
        assert_eq!(Painted::of(&picture([0., 0., 32., 24.], [0.; 2], all, EVERYWHERE, 0.), SCREEN).share, 0.25);
    }

    /// Numbers that come again the same.
    struct Dice(u64);
    impl Dice {
        fn between(&mut self, from: f64, to: f64) -> f64 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            from + (self.0 >> 40) as f64 / (1u64 << 24) as f64 * (to - from)
        }
        fn is(&mut self, chance: f64) -> bool {
            self.between(0., 1.) < chance
        }
    }

    fn any_rectangle(dice: &mut Dice) -> Instance {
        // Between the pixels or on their edges, the picture a part of its file or all of it.
        let [between, all] = [0.4, 0.5].map(|chance| dice.is(chance));
        let mut place = |from, to| { let at = dice.between(from, to); if between { at } else { f64::round(at) } };
        let dest = [place(-20., 50.), place(-20., 40.), place(1., 80.), place(1., 60.)];
        let source = if all { [0., 0., 64., 64.] } else { [place(0., 20.), place(0., 20.), place(4., 40.), place(4., 40.)] };
        let cut = if dice.is(0.5) { EVERYWHERE } else { dest };
        let colour = [0; 4].map(|_| dice.between(0., 1.));
        let [red, green, blue, strength] = colour;
        if dice.is(0.25) {
            return Instance::letter(SCREEN, dest, [0.1, 0.1, 0.9, 0.9], cut, colour.map(|value| value as f32), strength);
        }
        if dice.is(0.25) {
            return Instance::shape(SCREEN, dest, colour, ([0.; 4], 0.), 0., strength);
        }
        let slant = if dice.is(0.2) { [dice.between(-9., 9.), dice.between(-9., 9.)] } else { [0.; 2] };
        let (window, limits) = crate::ui::pictures::window([64., 64.], [dest[2].hypot(slant[0]), dest[3].hypot(slant[1])], source, source, 1.);
        Instance::picture(SCREEN, dest, slant, window, limits, cut, 0., strength, [red, green, blue])
    }

    #[test]
    #[ignore = "requires a native GPU; run explicitly on a verified host"]
    fn gpu_every_paint_shows_what_the_one_for_everything_shows() {
        pollster::block_on(async {
            let adapter = wgpu::Instance::default().request_adapter(&wgpu::RequestAdapterOptions::default()).await.unwrap();
            let (device, queue) = adapter.request_device(&wgpu::DeviceDescriptor::default()).await.unwrap();
            let gpu: GpuDevice = device.clone().into();
            let (format, sheets, mut dice) = (wgpu::TextureFormat::Rgba8UnormSrgb, Sheets::new(&gpu), Dice(7));
            let paints = Paints::new(&gpu, format, &sheets.layout);
            let sheet = sheets.sheet(&device, wgpu::TextureFormat::Rgba8Unorm, [64, 64]);
            let pixels: Vec<u8> = (0..64 * 64).flat_map(|_| {
                let alpha = if dice.is(0.5) { 255. } else { dice.between(0., 255.) };
                let colour = [0; 3].map(|_| dice.between(0., alpha) as u8);
                [colour[0], colour[1], colour[2], alpha as u8]
            }).collect();
            sheet.write(&queue, [0; 2], [64, 64], &pixels);
            let (mut seen, mut most) = (std::collections::BTreeMap::<String, u32>::new(), 0);
            for _ in 0..600 {
                let instance = any_rectangle(&mut dice);
                let paint = paint(instance);
                *seen.entry(format!("{paint:?}")).or_default() += 1;
                if paint == Paint::Any { continue; }
                let [thin, full] = [paint, Paint::Any].map(|paint| shown(&device, &queue, format, (paints.of(paint), &sheet.group), &instance));
                let off = thin.iter().zip(&full).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
                assert!(off <= 1, "{paint:?} differs by {off}");
                most = most.max(off);
            }
            assert!(["Any", "Part", "Whole", "Letter", "Fill"].iter().all(|paint| seen.get(*paint).is_some_and(|times| *times > 20)), "{seen:?}");
            println!("{seen:?}, at most {most} of 255 apart");
        });
    }

    /// What one rectangle leaves on a grey screen.
    fn shown(
        device: &wgpu::Device, queue: &wgpu::Queue, format: wgpu::TextureFormat, (pipeline, group): (&wgpu::RenderPipeline, &wgpu::BindGroup), instance: &Instance,
    ) -> Vec<u8> {
        let size = wgpu::Extent3d { width: SCREEN[0], height: SCREEN[1], depth_or_array_layers: 1 };
        let target = device.create_texture(&wgpu::TextureDescriptor { label: None, size, mip_level_count: 1, sample_count: 1,
            dimension: wgpu::TextureDimension::D2, format, usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC, view_formats: &[] });
        let buffer = |size, usage| device.create_buffer(&wgpu::BufferDescriptor { label: None, size, usage, mapped_at_creation: false });
        let bytes = bytemuck::bytes_of(instance);
        let corners = buffer(bytes.len() as u64, wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST);
        queue.write_buffer(&corners, 0, bytes);
        let read = buffer(256 * u64::from(SCREEN[1]), wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST);
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &target.create_view(&Default::default()), depth_slice: None, resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color { r: 0.2, g: 0.2, b: 0.2, a: 1. }), store: wgpu::StoreOp::Store } })],
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, group, &[]);
            pass.set_vertex_buffer(0, corners.slice(..));
            pass.draw(0..6, 0..1);
        }
        encoder.copy_texture_to_buffer(target.as_image_copy(), wgpu::TexelCopyBufferInfo { buffer: &read,
            layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(256), rows_per_image: None } }, size);
        queue.submit([encoder.finish()]);
        read.slice(..).map_async(wgpu::MapMode::Read, |result| result.unwrap());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        read.slice(..).get_mapped_range().unwrap().to_vec()
    }
}
