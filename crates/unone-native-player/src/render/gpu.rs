//! The window's GPU context and the targets the world and sprite passes draw
//! through: depth and, with antialias, 4x MSAA.
use std::sync::Arc;

use unone_engine::WindowsGpuMemory;

use crate::host::SharedWindow;
use super::{R, clock::GpuClock, pipeline::srgb_to_linear, program_store::ProgramStore};

pub(super) const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// Keeps light brighter than white until the post passes ran, as the Web player's half-float targets do.
pub(super) const BRIGHT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// 4x MSAA targets for the world and sprite passes (presentation
/// `"antialias": true`), and the pass that copies sample 0 of the multisampled
/// depth into the single-sample depth AO, fog and projected geometry read.
pub(super) struct Msaa {
    color: wgpu::TextureView,
    depth: wgpu::TextureView,
    resolve_layout: wgpu::BindGroupLayout,
    resolve_group: wgpu::BindGroup,
    resolve_pipeline: wgpu::RenderPipeline,
    format: wgpu::TextureFormat,
}

impl Msaa {
    const SAMPLES: u32 = 4;

    fn targets(device: &wgpu::Device, [width, height]: [u32; 2], format: wgpu::TextureFormat) -> (wgpu::TextureView, wgpu::TextureView) {
        let target = |label, format, usage| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: Self::SAMPLES,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        };
        (
            target("native-msaa-color", format, wgpu::TextureUsages::RENDER_ATTACHMENT),
            target("native-msaa-depth", DEPTH_FORMAT, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING),
        )
    }

    fn resolve_group(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, depth: &wgpu::TextureView) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("native-msaa-depth-resolve"),
            layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(depth) }],
        })
    }

    pub(super) fn new(device: &wgpu::Device, size: [u32; 2], format: wgpu::TextureFormat) -> Self {
        let (color, depth) = Self::targets(device, size, format);
        let resolve_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("native-msaa-depth-resolve"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: true,
                },
                count: None,
            }],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("native-msaa-depth-resolve"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../depth_resolve.wgsl").into()),
        });
        let resolve_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("native-msaa-depth-resolve"),
            layout: Some(&device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("native-msaa-depth-resolve"),
                bind_group_layouts: &[Some(&resolve_layout)],
                immediate_size: 0,
            })),
            vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs"), buffers: &[], compilation_options: Default::default() },
            fragment: Some(wgpu::FragmentState { module: &shader, entry_point: Some("fs"), targets: &[], compilation_options: Default::default() }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let resolve_group = Self::resolve_group(device, &resolve_layout, &depth);
        Self { color, depth, resolve_layout, resolve_group, resolve_pipeline, format }
    }

    fn resize(&mut self, device: &wgpu::Device, size: [u32; 2]) {
        (self.color, self.depth) = Self::targets(device, size, self.format);
        self.resolve_group = Self::resolve_group(device, &self.resolve_layout, &self.depth);
    }

    fn resolve_depth(&self, encoder: &mut wgpu::CommandEncoder, depth: &wgpu::TextureView) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("native-msaa-depth-resolve"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.), store: wgpu::StoreOp::Store }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.resolve_pipeline);
        pass.set_bind_group(0, &self.resolve_group, &[]);
        pass.draw(0..3, 0..1);
    }
}

/// The GPU without a window, and the programs built for it: what is made ready before a game opens (super::ahead) is
/// drawn with once there is a window.
#[derive(Clone)]
pub(crate) struct Device {
    instance: wgpu::Instance,
    pub(super) adapter: wgpu::Adapter,
    pub(super) device: wgpu::Device,
    queue: wgpu::Queue,
    pub(super) programs: Arc<ProgramStore>,
}

impl Device {
    /// `surface`: what the adapter has to be able to draw into.
    pub(super) async fn open(instance: wgpu::Instance, surface: Option<&wgpu::Surface<'static>>, memory_profile: WindowsGpuMemory) -> R<Self> {
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: surface,
                force_fallback_adapter: false,
                apply_limit_buckets: false,
            })
            .await
            .map_err(|e| e.to_string())?;
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("Unone native player"),
                required_features: crate::ktx2::features(&adapter) | adapter.features() & GpuClock::FEATURE,
                required_limits: wgpu::Limits::downlevel_defaults()
                    .using_resolution(adapter.limits()),
                experimental_features: wgpu::ExperimentalFeatures::disabled(),
                memory_hints: match memory_profile {
                    WindowsGpuMemory::Performance => wgpu::MemoryHints::Performance,
                    WindowsGpuMemory::MemoryUsage => wgpu::MemoryHints::MemoryUsage,
                },
                trace: wgpu::Trace::Off,
            })
            .await
            .map_err(|e| e.to_string())?;
        Ok(Self { instance, adapter, device, queue, programs: Arc::default() })
    }
}

/// BRIGHT_FORMAT where the adapter can draw the scene in it.
pub(super) fn bright_format(adapter: &wgpu::Adapter) -> Option<wgpu::TextureFormat> {
    let bright = adapter.get_texture_format_features(BRIGHT_FORMAT);
    let usages = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
    let flags = wgpu::TextureFormatFeatureFlags::BLENDABLE | wgpu::TextureFormatFeatureFlags::FILTERABLE;
    (bright.allowed_usages.contains(usages) && bright.flags.contains(flags)).then_some(BRIGHT_FORMAT)
}

/// 4x when the presentation asks for antialias and this adapter can
/// multisample the scene and depth formats; otherwise 1. Fixed until
/// relaunch like the Web context option.
pub(super) fn samples(adapter: &wgpu::Adapter, scene_format: wgpu::TextureFormat, antialias: bool) -> u32 {
    let supports = |format: wgpu::TextureFormat| adapter.get_texture_format_features(format).flags.sample_count_supported(Msaa::SAMPLES);
    if antialias && supports(scene_format) && supports(DEPTH_FORMAT) { Msaa::SAMPLES } else { 1 }
}

/// The window's GPU context: created first, so the startup screen can draw
/// while the package loads, then handed to the renderer.
pub struct Gpu {
    surface: wgpu::Surface<'static>,
    /// What the surface was made from, to make it again once it is lost.
    instance: wgpu::Instance,
    window: SharedWindow,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    programs: Arc<ProgramStore>,
    config: wgpu::SurfaceConfiguration,
    /// What the world and the sprites draw into: the surface's own format, or BRIGHT_FORMAT with a post chain after them.
    scene_format: wgpu::TextureFormat,
    /// How large the scene is drawn, of the surface: with less than 1 a post chain brings it to the surface's size.
    scene_share: f64,
    /// The adapter's description, for reports.
    name: String,
    memory_profile: WindowsGpuMemory,
}
impl Gpu {
    pub async fn new(window: SharedWindow, memory_profile: WindowsGpuMemory) -> R<Self> {
        Self::on(window, memory_profile, None).await
    }
    /// The same on a device that was opened before the window.
    pub(crate) async fn on(window: SharedWindow, memory_profile: WindowsGpuMemory, ready: Option<Device>) -> R<Self> {
        let instance = ready.as_ref().map_or_else(wgpu::Instance::default, |ready| ready.instance.clone());
        let surface = instance
            .create_surface(window.clone())
            .map_err(|e| e.to_string())?;
        let Device { instance, adapter, device, queue, programs } = match ready {
            Some(ready) => ready,
            None => Device::open(instance, Some(&surface), memory_profile).await?,
        };
        let name = format!("{:?}", adapter.get_info());
        let size = window.inner_size();
        let caps = surface.get_capabilities(&adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(wgpu::TextureFormat::is_srgb)
            .or_else(|| caps.formats.first().copied())
            .ok_or_else(|| format!("{name} cannot draw into this window"))?;
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            color_space: wgpu::SurfaceColorSpace::Auto,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode: wgpu::PresentMode::AutoVsync,
            alpha_mode: caps.alpha_modes[0],
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&device, &config);
        Ok(Self { surface, instance, window, adapter, device, queue, programs, config, scene_format: format, scene_share: 1., name, memory_profile })
    }
    /// Make the window surface again after it reported Lost, which
    /// configuring the old surface cannot recover (wgpu::CurrentSurfaceTexture::Lost).
    pub fn recreate_surface(&mut self) -> R<()> {
        self.surface = self.instance.create_surface(self.window.clone()).map_err(|e| e.to_string())?;
        self.surface.configure(&self.device, &self.config);
        Ok(())
    }
    pub fn target(&self) -> Target<'_> {
        Target { device: &self.device, queue: &self.queue, surface: &self.surface, config: &self.config }
    }
    pub fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 { return; }
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(&self.device, &self.config);
    }
    pub(super) fn device(&self) -> &wgpu::Device {
        &self.device
    }
    pub(super) fn queue(&self) -> &wgpu::Queue {
        &self.queue
    }
    pub(super) fn programs(&self) -> &Arc<ProgramStore> {
        &self.programs
    }
    /// The surface's format, which the last passes draw into.
    pub(super) fn format(&self) -> wgpu::TextureFormat {
        self.config.format
    }
    /// The surface's size.
    pub(super) fn size(&self) -> [u32; 2] {
        [self.config.width, self.config.height]
    }
    pub(super) fn scene_format(&self) -> wgpu::TextureFormat {
        self.scene_format
    }
    pub(super) fn name(&self) -> &str {
        &self.name
    }
    pub(super) fn memory_profile(&self) -> WindowsGpuMemory {
        self.memory_profile
    }
    /// The surface texture to draw this frame; None to skip the frame.
    pub(super) fn acquire(&mut self) -> R<Option<wgpu::SurfaceTexture>> {
        match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => Ok(Some(t)),
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => Ok(None),
            wgpu::CurrentSurfaceTexture::Outdated => {
                self.surface.configure(&self.device, &self.config);
                Ok(None)
            }
            wgpu::CurrentSurfaceTexture::Lost => {
                self.recreate_surface()?;
                Ok(None)
            }
            _ => Err("NATIVE_SURFACE_INVALID".into()),
        }
    }
    /// Draws the scene at `share` of the surface from now on; true when that is another size.
    pub(super) fn share_scene(&mut self, share: f64) -> bool {
        let changes = share != self.scene_share;
        self.scene_share = share;
        changes
    }
    /// Whether what the world and the sprites draw into can be shown as it is.
    pub(super) fn scene_is_surface(&self) -> bool {
        self.scene_format == self.config.format && self.scene_share == 1.
    }
    /// Draws the scene in BRIGHT_FORMAT where the adapter can; call it before anything is built for the scene.
    pub(super) fn keep_bright_light(&mut self) {
        self.scene_format = bright_format(&self.adapter).unwrap_or(self.scene_format);
    }
    /// The samples of the world and sprite passes (`samples` above).
    pub(super) fn samples(&self, antialias: bool) -> u32 {
        samples(&self.adapter, self.scene_format, antialias)
    }
    /// The size of what the world and the sprites draw into.
    pub(super) fn scene_size(&self) -> [u32; 2] {
        [self.config.width, self.config.height].map(|side| ((f64::from(side) * self.scene_share).round() as u32).max(1))
    }
    /// The surface's pixels to a point.
    pub(super) fn pixel_ratio(&self) -> f64 {
        self.window.scale_factor()
    }
    /// Width over height of the surface.
    pub(super) fn aspect(&self) -> f32 {
        self.config.width as f32 / self.config.height as f32
    }
}
/// What the startup screen draws through.
pub struct Target<'a> {
    pub device: &'a wgpu::Device,
    pub queue: &'a wgpu::Queue,
    pub surface: &'a wgpu::Surface<'static>,
    pub config: &'a wgpu::SurfaceConfiguration,
}
pub(super) fn depth(device: &wgpu::Device, [width, height]: [u32; 2]) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("depth"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            // TEXTURE_BINDING: AO and fog read the scene depth after the world pass. COPY_SRC: super::scene_copy.
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        })
        .create_view(&Default::default())
}
/// The Web renderer's #111827 sRGB clear colour. wgpu clear values are linear
/// and an sRGB target encodes them (BRIGHT_FORMAT holds them as they are), so convert first; writing the sRGB bytes
/// as linear made native backgrounds visibly lighter than Web.
pub(super) fn clear_color(format: wgpu::TextureFormat) -> wgpu::Color {
    let channel = |byte: u8| {
        let value = byte as f32 / 255.;
        (if format.is_srgb() || format == BRIGHT_FORMAT { srgb_to_linear(value) } else { value }) as f64
    };
    wgpu::Color { r: channel(0x11), g: channel(0x18), b: channel(0x27), a: 1. }
}

/// The depth the world pass writes and, with antialias, the multisampled
/// targets the world and sprite passes draw into first.
pub(super) struct FrameTargets {
    /// Single-sample depth: AO, fog and projected geometry read it after the
    /// world pass (resolved from the multisampled depth with antialias).
    depth: wgpu::TextureView,
    /// Present when presentation "antialias": true selected 4x MSAA.
    msaa: Option<Msaa>,
}

impl FrameTargets {
    pub(super) fn new(device: &wgpu::Device, size: [u32; 2], msaa: Option<Msaa>) -> Self {
        Self { depth: depth(device, size), msaa }
    }

    pub(super) fn resize(&mut self, device: &wgpu::Device, size: [u32; 2]) {
        self.depth = depth(device, size);
        if let Some(msaa) = &mut self.msaa {
            msaa.resize(device, size);
        }
    }

    pub(super) fn depth(&self) -> &wgpu::TextureView {
        &self.depth
    }

    /// A colour attachment that ends in `view`. MSAA draws into its
    /// multisampled target and resolves to view; only `more` to draw into it keeps that target.
    pub(super) fn color<'a>(&'a self, view: &'a wgpu::TextureView, load: wgpu::LoadOp<wgpu::Color>, more: bool) -> wgpu::RenderPassColorAttachment<'a> {
        wgpu::RenderPassColorAttachment {
            view: self.msaa.as_ref().map_or(view, |msaa| &msaa.color),
            depth_slice: None,
            resolve_target: self.msaa.as_ref().map(|_| view),
            ops: wgpu::Operations { load, store: if more || self.msaa.is_none() { wgpu::StoreOp::Store } else { wgpu::StoreOp::Discard } },
        }
    }

    /// The depth the world pass tests and writes.
    pub(super) fn pass_depth(&self) -> &wgpu::TextureView {
        self.msaa.as_ref().map_or(&self.depth, |msaa| &msaa.depth)
    }

    pub(super) fn multisampled(&self) -> bool {
        self.msaa.is_some()
    }

    /// After the world pass: copy the multisampled depth into `depth`.
    pub(super) fn resolve_depth(&self, encoder: &mut wgpu::CommandEncoder) {
        self.resolve_depth_into(encoder, &self.depth);
    }

    /// The multisampled depth into `depth`; nothing without antialias.
    pub(super) fn resolve_depth_into(&self, encoder: &mut wgpu::CommandEncoder, depth: &wgpu::TextureView) {
        if let Some(msaa) = &self.msaa {
            msaa.resolve_depth(encoder, depth);
        }
    }
}
