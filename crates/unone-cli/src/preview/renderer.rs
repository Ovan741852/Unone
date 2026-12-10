//! The preview's deliberately small wgpu renderer: flat rectangles for 2D
//! entities, shaded boxes for 3D ones, one pipeline and one vertex buffer.
use std::{borrow::Cow, sync::Arc};

use unone_engine::{Vec2, WorldSnapshot};
use winit::window::Window;

use super::geometry;

mod capture;
pub(super) use capture::CaptureRequest;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Vertex {
    position: [f32; 2],
    color: [f32; 3],
}

impl Vertex {
    const ATTRIBUTES: [wgpu::VertexAttribute; 2] =
        wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x3];

    fn layout<'a>() -> wgpu::VertexBufferLayout<'a> {
        wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Vertex>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &Self::ATTRIBUTES,
        }
    }
}

pub(super) struct Renderer {
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    // Cursor coordinates use physical window pixels, not the bounded render target.
    pub(super) window_size: (u32, u32),
    pipeline: wgpu::RenderPipeline,
    vertex_buffer: wgpu::Buffer,
    vertex_capacity: usize,
}

impl Renderer {
    fn clamp_surface_size(width: u32, height: u32, max: u32) -> (u32, u32) {
        let (width, height, max) = (width.max(1), height.max(1), max.max(1));
        let scale = (f64::from(max) / f64::from(width.max(height))).min(1.0);
        ((f64::from(width) * scale).round().max(1.0) as u32,
         (f64::from(height) * scale).round().max(1.0) as u32)
    }

    fn surface_size(device: &wgpu::Device, width: u32, height: u32) -> (u32, u32) {
        Self::clamp_surface_size(width, height, device.limits().max_texture_dimension_2d)
    }

    pub(super) async fn new(window: Arc<Window>) -> Result<Self, String> {
        let instance = wgpu::Instance::default();
        let (surface, adapter, device, queue) = Self::open_gpu(&instance, &window).await?;
        let size = window.inner_size();
        let config = Self::surface_config(&surface, &adapter, &device, size.width, size.height)?;
        surface.configure(&device, &config);
        let pipeline = Self::pipeline(&device, config.format);
        let vertex_buffer = Self::vertex_buffer(&device, 6);
        Ok(Self {
            surface,
            device,
            queue,
            config,
            window_size: (size.width.max(1), size.height.max(1)),
            pipeline,
            vertex_buffer,
            vertex_capacity: 6,
        })
    }

    /// The window's surface, a high-performance adapter that can present to
    /// it, and a device with downlevel limits.
    async fn open_gpu(
        instance: &wgpu::Instance,
        window: &Arc<Window>,
    ) -> Result<(wgpu::Surface<'static>, wgpu::Adapter, wgpu::Device, wgpu::Queue), String> {
        let surface = instance
            .create_surface(window.clone())
            .map_err(|err| err.to_string())?;
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: Some(&surface),
                force_fallback_adapter: false,
                apply_limit_buckets: false,
            })
            .await
            .map_err(|err| err.to_string())?;
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("unone-preview-device"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::downlevel_defaults(),
                experimental_features: wgpu::ExperimentalFeatures::disabled(),
                memory_hints: wgpu::MemoryHints::Performance,
                trace: wgpu::Trace::Off,
            })
            .await
            .map_err(|err| err.to_string())?;
        Ok((surface, adapter, device, queue))
    }

    /// An sRGB format when the surface has one, the first present and alpha
    /// modes, and a size within the device's limit.
    fn surface_config(
        surface: &wgpu::Surface,
        adapter: &wgpu::Adapter,
        device: &wgpu::Device,
        width: u32,
        height: u32,
    ) -> Result<wgpu::SurfaceConfiguration, String> {
        let capabilities = surface.get_capabilities(adapter);
        let format = capabilities
            .formats
            .iter()
            .copied()
            .find(wgpu::TextureFormat::is_srgb)
            .or_else(|| capabilities.formats.first().copied())
            .ok_or_else(|| "GPU surface reported no supported texture formats".to_string())?;
        let present_mode = capabilities
            .present_modes
            .first()
            .copied()
            .ok_or_else(|| "GPU surface reported no supported present modes".to_string())?;
        let alpha_mode = capabilities
            .alpha_modes
            .first()
            .copied()
            .ok_or_else(|| "GPU surface reported no supported alpha modes".to_string())?;
        let (width, height) = Self::surface_size(device, width, height);
        Ok(wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            color_space: wgpu::SurfaceColorSpace::Auto,
            width,
            height,
            present_mode,
            alpha_mode,
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        })
    }

    fn pipeline(device: &wgpu::Device, format: wgpu::TextureFormat) -> wgpu::RenderPipeline {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("unone-preview-shader"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(SHADER)),
        });
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("unone-preview-pipeline"),
            layout: Some(
                &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("unone-preview-layout"),
                    bind_group_layouts: &[],
                    immediate_size: 0,
                }),
            ),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[Some(Vertex::layout())],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        })
    }

    fn vertex_buffer(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("unone-preview-vertices"),
            size: (std::mem::size_of::<Vertex>() * capacity) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    pub(super) fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        (self.config.width, self.config.height) = Self::surface_size(&self.device, width, height);
        self.window_size = (width, height);
        self.surface.configure(&self.device, &self.config);
    }

    /// World units the camera shows, given what the scene declared.
    fn visible_extent(&self, snapshot: &WorldSnapshot) -> (f64, f64) {
        let zoom = if snapshot.camera.zoom > 0.0 {
            snapshot.camera.zoom
        } else {
            1.0
        };
        let height = snapshot.camera.view_height / zoom;
        (height * self.aspect(), height)
    }

    pub(super) fn screen_to_world(&self, x: f64, y: f64, snapshot: &WorldSnapshot) -> Vec2 {
        let (visible_width, visible_height) = self.visible_extent(snapshot);
        let normalized = normalize_window_pointer(self.window_size, x, y);
        let view_x = normalized.x - 0.5;
        let view_y = normalized.y - 0.5;
        Vec2 {
            x: snapshot.camera.position.x + view_x * visible_width,
            y: snapshot.camera.position.y + view_y * visible_height,
        }
    }

    fn aspect(&self) -> f64 {
        f64::from(self.window_size.0) / f64::from(self.window_size.1)
    }

    fn vertices(&self, snapshot: &WorldSnapshot) -> Vec<Vertex> {
        let mut vertices = Vec::with_capacity(snapshot.entities.len() * 6);
        match &snapshot.camera3d {
            Some(camera) => {
                for (corners, color) in geometry::box_triangles(snapshot, camera, self.aspect()) {
                    vertices.extend(corners.map(|position| Vertex { position, color }));
                }
            }
            None => self.push_entity_rects(snapshot, &mut vertices),
        }
        vertices
    }

    /// Each visible entity as a rectangle of its sprite size (1×1 without a
    /// sprite), coloured by its rigid body type.
    fn push_entity_rects(&self, snapshot: &WorldSnapshot, vertices: &mut Vec<Vertex>) {
        let (visible_width, visible_height) = self.visible_extent(snapshot);
        for entity in snapshot.entities.values() {
            if entity.sprite.as_ref().is_some_and(|sprite| !sprite.visible) {
                continue;
            }
            // Centred on the entity and never clamped, so an entity outside
            // the camera's declared view is visibly outside it.
            let size = entity
                .sprite
                .as_ref()
                .map(|sprite| (sprite.size.x, sprite.size.y))
                .unwrap_or((1.0, 1.0));
            let width = (size.0 / visible_width * 2.0) as f32;
            let height = (size.1 / visible_height * 2.0) as f32;
            let x = ((entity.transform.x - snapshot.camera.position.x) / visible_width * 2.0)
                as f32
                - width / 2.0;
            let y = ((entity.transform.y - snapshot.camera.position.y) / visible_height * 2.0)
                as f32
                - height / 2.0;
            let color = match entity.rigidbody.as_ref().map(|body| body.body_type) {
                Some(unone_engine::RigidBodyType::Dynamic) => [0.9, 0.2, 0.15],
                Some(unone_engine::RigidBodyType::Static) => [0.3, 0.65, 0.9],
                None => [0.9, 0.75, 0.2],
            };
            vertices.extend(rect_vertices([x, y], [width, height], color));
        }
    }

    /// This snapshot's vertices, written to the vertex buffer; returns how many.
    fn upload_vertices(&mut self, snapshot: &WorldSnapshot) -> u32 {
        let vertices = self.vertices(snapshot);
        self.ensure_vertex_buffer(vertices.len());
        if !vertices.is_empty() {
            self.queue
                .write_buffer(&self.vertex_buffer, 0, bytemuck::cast_slice(&vertices));
        }
        vertices.len() as u32
    }

    pub(super) fn render(&mut self, snapshot: &WorldSnapshot) -> Result<(), String> {
        if !snapshot.heightfields.is_empty() {
            return Err("HEIGHTFIELD_BACKEND_UNSUPPORTED: diagnostic CLI preview does not render heightfields; prepare the official Windows native player".into());
        }
        let vertex_count = self.upload_vertices(snapshot);
        let output = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(texture)
            | wgpu::CurrentSurfaceTexture::Suboptimal(texture) => texture,
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                return Ok(());
            }
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.configure(&self.device, &self.config);
                return Ok(());
            }
            wgpu::CurrentSurfaceTexture::Validation => {
                return Err("surface validation failed".to_string());
            }
        };
        let view = output
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("unone-preview-encoder"),
            });
        self.draw_pass(&mut encoder, &view, vertex_count);
        self.queue.submit(Some(encoder.finish()));
        self.queue.present(output);
        Ok(())
    }

    fn draw_pass(&self, encoder: &mut wgpu::CommandEncoder, view: &wgpu::TextureView, vertex_count: u32) {
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("unone-preview-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.04,
                            g: 0.05,
                            b: 0.08,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_vertex_buffer(0, self.vertex_buffer.slice(..));
            pass.draw(0..vertex_count, 0..1);
        }
    }

    fn ensure_vertex_buffer(&mut self, required_vertices: usize) {
        if required_vertices <= self.vertex_capacity {
            return;
        }
        self.vertex_capacity = required_vertices.next_power_of_two();
        self.vertex_buffer = Self::vertex_buffer(&self.device, self.vertex_capacity);
    }
}

/// Two triangles covering the rectangle with its lower left corner at `at`,
/// in clip space.
fn rect_vertices([x, y]: [f32; 2], [width, height]: [f32; 2], color: [f32; 3]) -> [Vertex; 6] {
    [
        [x, y],
        [x + width, y],
        [x + width, y + height],
        [x, y],
        [x + width, y + height],
        [x, y + height],
    ]
    .map(|position| Vertex { position, color })
}

pub(super) fn normalize_window_pointer(size: (u32, u32), x: f64, y: f64) -> Vec2 {
    Vec2 {
        x: x / f64::from(size.0.max(1)),
        y: 1.0 - y / f64::from(size.1.max(1)),
    }
}

const SHADER: &str = r#"
struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec3<f32>,
};

@vertex
fn vs_main(@location(0) position: vec2<f32>, @location(1) color: vec3<f32>) -> VertexOutput {
    var out: VertexOutput;
    out.position = vec4<f32>(position, 0.0, 1.0);
    out.color = color;
    return out;
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    return vec4<f32>(input.color, 1.0);
}
"#;

#[cfg(test)]
mod tests {
    use super::{Renderer, normalize_window_pointer};

    #[test]
    fn surface_size_clamps_large_windows_to_device_limit() {
        assert_eq!(Renderer::clamp_surface_size(2560, 1369, 2048), (2048, 1095));
        assert_eq!(Renderer::clamp_surface_size(1369, 2560, 2048), (1095, 2048));
        assert_eq!(Renderer::clamp_surface_size(3840, 2160, 2048), (2048, 1152));
        assert_eq!(Renderer::clamp_surface_size(0, 0, 2048), (1, 1));
    }

    #[test]
    fn cursor_uses_window_pixels_even_when_render_target_is_capped() {
        for size in [(2560, 1369), (1369, 2560), (3840, 2160), (800, 600)] {
            let center = normalize_window_pointer(size, f64::from(size.0) / 2.0, f64::from(size.1) / 2.0);
            assert_eq!((center.x, center.y), (0.5, 0.5));
            let origin = normalize_window_pointer(size, 0.0, 0.0);
            assert_eq!((origin.x, origin.y), (0.0, 1.0));
            let corner = normalize_window_pointer(size, f64::from(size.0), f64::from(size.1));
            assert_eq!((corner.x, corner.y), (1.0, 0.0));
        }
    }
}
