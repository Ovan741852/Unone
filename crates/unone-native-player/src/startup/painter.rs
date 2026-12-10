//! Drawing the startup screen: its SVG rasterized on the CPU, uploaded as
//! one window-sized texture and drawn over the whole surface.
use resvg::usvg;

use super::screen::{Fonts, Look, Screen, markup};
use crate::{R, render::Target};

/// Rasterizes the screen and draws it as one full-window texture.
#[derive(Default)]
pub(super) struct Painter {
    gpu: Option<PainterGpu>,
}
struct PainterGpu {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    texture: Option<(wgpu::Texture, wgpu::BindGroup, [u32; 2])>,
}

const SHADER: &str = "
@group(0) @binding(0) var screen_texture: texture_2d<f32>;
@group(0) @binding(1) var screen_sampler: sampler;
struct Out { @builtin(position) position: vec4f, @location(0) uv: vec2f };
@vertex fn vs(@builtin(vertex_index) index: u32) -> Out {
    let uv = vec2f(f32((index << 1u) & 2u), f32(index & 2u));
    var out: Out;
    out.position = vec4f(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    out.uv = uv;
    return out;
}
@fragment fn fs(input: Out) -> @location(0) vec4f { return textureSample(screen_texture, screen_sampler, input.uv); }
";

impl PainterGpu {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("startup screen"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry { binding: 1, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None },
            ],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("startup screen"), source: wgpu::ShaderSource::Wgsl(SHADER.into()) });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("startup screen"),
            layout: Some(&device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[Some(&layout)], immediate_size: 0 })),
            vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs"), buffers: &[], compilation_options: Default::default() },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                targets: &[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                compilation_options: Default::default(),
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor::default());
        Self { pipeline, layout, sampler, texture: None }
    }
}

/// What became of a startup screen frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Shown {
    /// Presented, or skipped while the window is occluded (the system asks
    /// for a redraw once it shows again).
    Yes,
    /// Skipped on a timed-out surface, or an outdated one now configured again: draw again.
    Retry,
    /// Skipped on a lost surface: make it again, then draw again.
    Lost,
}

impl Painter {
    /// Drop startup-only GPU objects once the device or startup screen is retired.
    pub(super) fn reset(&mut self) { self.gpu = None; }
    pub(super) fn draw(&mut self, target: Target<'_>, scale: f64, screen: &Screen, look: &Look, fonts: &mut Fonts) -> R<Shown> {
        let [width, height] = [target.config.width.max(1), target.config.height.max(1)];
        let pixmap = render_screen(screen, look, fonts, [width, height], scale)?;
        let gpu = self.gpu.get_or_insert_with(|| PainterGpu::new(target.device, target.config.format));
        gpu.ensure_texture(target.device, [width, height]);
        let (texture, group, _) = gpu.texture.as_ref().unwrap();
        // The background rectangle makes every pixel opaque, so premultiplied
        // and straight alpha are the same here.
        target.queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            pixmap.data(),
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(width * 4), rows_per_image: Some(height) },
            wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        );
        gpu.present(&target, group)
    }
}

/// The screen rasterized at the window size. Text waits for the system
/// fonts only when an error must be readable.
fn render_screen(screen: &Screen, look: &Look, fonts: &mut Fonts, [width, height]: [u32; 2], scale: f64) -> R<resvg::tiny_skia::Pixmap> {
    let options = fonts.get(screen.failed()).map(|fonts| {
        let mut options = usvg::Options::default();
        options.fontdb = fonts;
        options.image_href_resolver.resolve_string = Box::new(|_, _| None);
        options
    });
    let svg = markup(screen, look, width, height, scale.max(0.25), options.as_ref())?;
    let options = options.unwrap_or_else(|| { let mut options = usvg::Options::default(); options.image_href_resolver.resolve_string = Box::new(|_, _| None); options });
    let tree = usvg::Tree::from_str(&svg, &options).map_err(|e| format!("NATIVE_STARTUP_SCREEN_FAILED: {e}"))?;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height).ok_or("NATIVE_STARTUP_SCREEN_FAILED: window size")?;
    resvg::render(&tree, resvg::tiny_skia::Transform::identity(), &mut pixmap.as_mut());
    Ok(pixmap)
}

impl PainterGpu {
    /// The screen texture and its bind group, made again when the window
    /// size changes.
    fn ensure_texture(&mut self, device: &wgpu::Device, [width, height]: [u32; 2]) {
        if self.texture.as_ref().is_none_or(|texture| texture.2 != [width, height]) {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("startup screen"),
                size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8UnormSrgb,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("startup screen"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&texture.create_view(&Default::default())) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                ],
            });
            self.texture = Some((texture, group, [width, height]));
        }
    }
    /// Draw the screen texture over the whole surface and present it. An
    /// outdated surface is configured again and the frame skipped; the caller
    /// makes a lost one again (see Shown).
    fn present(&self, target: &Target<'_>, group: &wgpu::BindGroup) -> R<Shown> {
        let output = match target.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(texture) | wgpu::CurrentSurfaceTexture::Suboptimal(texture) => texture,
            wgpu::CurrentSurfaceTexture::Occluded => return Ok(Shown::Yes),
            wgpu::CurrentSurfaceTexture::Timeout => return Ok(Shown::Retry),
            wgpu::CurrentSurfaceTexture::Outdated => { target.surface.configure(target.device, target.config); return Ok(Shown::Retry); }
            wgpu::CurrentSurfaceTexture::Lost => return Ok(Shown::Lost),
            _ => return Err("NATIVE_SURFACE_INVALID".into()),
        };
        let view = output.texture.create_view(&Default::default());
        let mut encoder = target.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("startup screen"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &view, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store } })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, group, &[]);
            pass.draw(0..3, 0..1);
        }
        target.queue.submit([encoder.finish()]);
        target.queue.present(output);
        Ok(Shown::Yes)
    }
}
