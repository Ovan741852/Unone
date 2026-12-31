//! The post chain: Bloom, the declared look (AO, fog, tone, grade, vignette)
//! and FXAA, drawn from the rendered scene.
use wgpu::util::DeviceExt;

use super::{
    clock::GpuClock,
    gpu::BRIGHT_FORMAT,
    pipeline::{LOOK_FLOATS, PostSettings},
    program_store::in_parallel,
};

/// Native equivalent of the Web renderer's quarter-resolution Bloom pass.
///
/// The effect is deliberately kept in the renderer: it consumes the rendered
/// scene only and has no knowledge of gameplay entities or Luau rules.
pub(super) struct PostChain {
    sampler: wgpu::Sampler,
    params_extract: wgpu::Buffer,
    params_blur_h: wgpu::Buffer,
    params_blur_v: wgpu::Buffer,
    params_composite: wgpu::Buffer,
    params_fxaa: wgpu::Buffer,
    look: wgpu::Buffer,
    programs: PostPrograms,
    /// One texel, bound where no depth is read.
    no_depth: wgpu::TextureView,
    /// Always Some after new(); an Option only so new() can build it from self.
    targets: Option<PostTargets>,
    /// Settings last written by configure; None keeps the creation defaults.
    settings: Option<PostSettings>,
    /// The look uniform last uploaded.
    look_values: [f32; LOOK_FLOATS],
}

/// The passes' programs, for a scene in one format and a surface in another.
#[derive(Clone)]
pub(super) struct PostPrograms {
    layout: wgpu::BindGroupLayout,
    look_layout: wgpu::BindGroupLayout,
    extract: wgpu::RenderPipeline,
    blur: wgpu::RenderPipeline,
    composite: wgpu::RenderPipeline,
    fxaa: wgpu::RenderPipeline,
    scene_format: wgpu::TextureFormat,
    surface_format: wgpu::TextureFormat,
}

impl PostPrograms {
    pub(super) fn new(device: &wgpu::Device, scene_format: wgpu::TextureFormat, surface_format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("native-bloom"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../bloom.wgsl").into()),
        });
        let (layout, look_layout) = PostChain::layouts(device);
        let glow_format = PostChain::glow_format(scene_format);
        let (plain, look) = (&[&layout][..], &[&layout, &look_layout][..]);
        let passes = [
            (plain, "extract", glow_format, "native-bloom-extract-pipeline"),
            (plain, "blur", glow_format, "native-bloom-blur-pipeline"),
            (look, "composite", surface_format, "native-bloom-composite-pipeline"),
            (plain, "fxaa", surface_format, "native-fxaa-pipeline"),
        ];
        let built = in_parallel(passes.len(), usize::MAX, |i| {
            let (layouts, entry, format, label) = passes[i];
            PostChain::pipeline(device, layouts, &shader, entry, format, label)
        });
        let [extract, blur, composite, fxaa] = built.try_into().expect("one program a pass");
        Self { extract, blur, composite, fxaa, layout, look_layout, scene_format, surface_format }
    }
}

/// The post chain's targets, sized to the scene or the surface, and the bind
/// groups that read them. Rebuilt on resize, or when the depth view changes.
struct PostTargets {
    scene_view: wgpu::TextureView,
    bright_a_view: wgpu::TextureView,
    bright_b_view: wgpu::TextureView,
    /// The composite's target when FXAA follows it.
    post_view: wgpu::TextureView,
    extract_group: wgpu::BindGroup,
    blur_h_group: wgpu::BindGroup,
    blur_v_group: wgpu::BindGroup,
    composite_group: wgpu::BindGroup,
    look_group: wgpu::BindGroup,
    /// Without the scene's depth, for a look that does not read it.
    flat_look_group: wgpu::BindGroup,
    fxaa_group: wgpu::BindGroup,
}

/// How large the scene is drawn, and what it is shown on. The composite brings one to the other.
#[derive(Clone, Copy)]
pub(super) struct Sizes {
    pub(super) scene: [u32; 2],
    pub(super) surface: [u32; 2],
}

impl Sizes {
    /// One texel of the surface, as the FXAA pass reads it.
    fn surface_texel(self) -> [f32; 4] {
        let [width, height] = self.surface.map(|side| side as f32);
        [1. / width, 1. / height, 0., 0.]
    }
}

impl PostChain {
    /// Presentation Bloom's extract params: threshold and threshold + 0.4.
    const PRESENTATION_EXTRACT: [f32; 4] = [0.55, 0.95, 0., 0.];
    /// Presentation Bloom's composite params: strength, and no tone mapping.
    const PRESENTATION_COMPOSITE: [f32; 4] = [0.75, 0., 0., 0.];

    /// The glow of a scene in `scene_format`.
    fn glow_format(scene_format: wgpu::TextureFormat) -> wgpu::TextureFormat {
        if scene_format == BRIGHT_FORMAT { BRIGHT_FORMAT } else { wgpu::TextureFormat::Rgba8Unorm }
    }

    fn texture(
        device: &wgpu::Device,
        label: &'static str,
        width: u32,
        height: u32,
        format: wgpu::TextureFormat,
    ) -> wgpu::TextureView {
        device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: width.max(1),
                    height: height.max(1),
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                // COPY_SRC: super::scene_copy.
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            })
            .create_view(&Default::default())
    }

    fn uniform(device: &wgpu::Device, label: &'static str, values: &[f32]) -> wgpu::Buffer {
        device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some(label),
            contents: bytemuck::cast_slice(values),
            // COPY_DST: a declared render pipeline rewrites params per frame.
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        })
    }

    fn pipeline(
        device: &wgpu::Device,
        layouts: &[&wgpu::BindGroupLayout],
        shader: &wgpu::ShaderModule,
        entry: &'static str,
        format: wgpu::TextureFormat,
        label: &'static str,
    ) -> wgpu::RenderPipeline {
        let groups: Vec<_> = layouts.iter().map(|layout| Some(*layout)).collect();
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(label),
            bind_group_layouts: &groups,
            immediate_size: 0,
        });
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: shader,
                // Every pass, the composite included, samples its inputs in
                // framebuffer row order, so the image keeps its orientation.
                entry_point: Some("vs_texel"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: shader,
                entry_point: Some(entry),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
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

    fn bind_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        image: &wgpu::TextureView,
        bloom: &wgpu::TextureView,
        sampler: &wgpu::Sampler,
        params: &wgpu::Buffer,
        label: &'static str,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(label),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(image),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(bloom),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: params.as_entire_binding(),
                },
            ],
        })
    }

    fn build_targets(&self, device: &wgpu::Device, sizes: Sizes, depth: &wgpu::TextureView) -> PostTargets {
        let [width, height] = sizes.scene;
        let (bright_width, bright_height) = (width.div_ceil(4).max(1), height.div_ceil(4).max(1));
        let scene_view = Self::texture(device, "native-bloom-scene", width, height, self.programs.scene_format);
        let glow_format = Self::glow_format(self.programs.scene_format);
        let bright_a_view = Self::texture(device, "native-bloom-bright-a", bright_width, bright_height, glow_format);
        let bright_b_view = Self::texture(device, "native-bloom-bright-b", bright_width, bright_height, glow_format);
        let [width, height] = sizes.surface;
        let post_view = Self::texture(device, "native-post-composite", width, height, self.programs.surface_format);
        let look_group = |depth| device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("native-post-look-bindings"),
            layout: &self.programs.look_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(depth) },
                wgpu::BindGroupEntry { binding: 1, resource: self.look.as_entire_binding() },
            ],
        });
        let group = |image, bloom, params, label| Self::bind_group(device, &self.programs.layout, image, bloom, &self.sampler, params, label);
        PostTargets {
            extract_group: group(&scene_view, &scene_view, &self.params_extract, "native-bloom-extract-bindings"),
            blur_h_group: group(&bright_a_view, &bright_a_view, &self.params_blur_h, "native-bloom-blur-h-bindings"),
            blur_v_group: group(&bright_b_view, &bright_b_view, &self.params_blur_v, "native-bloom-blur-v-bindings"),
            composite_group: group(&scene_view, &bright_a_view, &self.params_composite, "native-bloom-composite-bindings"),
            fxaa_group: group(&post_view, &post_view, &self.params_fxaa, "native-fxaa-bindings"),
            look_group: look_group(depth),
            flat_look_group: look_group(&self.no_depth),
            scene_view,
            bright_a_view,
            bright_b_view,
            post_view,
        }
    }

    /// The passes' bind group layouts: image, glow, sampler and params;
    /// then the composite's scene depth and look uniform.
    fn layouts(device: &wgpu::Device) -> (wgpu::BindGroupLayout, wgpu::BindGroupLayout) {
        let texture_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let uniform_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("native-bloom-bindings"),
            entries: &[
                texture_entry(0),
                texture_entry(1),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                uniform_entry(3),
            ],
        });
        let look_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("native-post-look"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                uniform_entry(1),
            ],
        });
        (layout, look_layout)
    }

    pub(super) fn new(device: &wgpu::Device, programs: PostPrograms, sizes: Sizes, depth: &wgpu::TextureView) -> Self {
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("native-bloom-linear"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });
        let mut bloom = Self {
            params_extract: Self::uniform(device, "native-bloom-extract-params", &Self::PRESENTATION_EXTRACT),
            params_blur_h: Self::uniform(device, "native-bloom-blur-h-params", &[1., 0., 0., 0.]),
            params_blur_v: Self::uniform(device, "native-bloom-blur-v-params", &[0., 1., 0., 0.]),
            params_composite: Self::uniform(device, "native-bloom-composite-params", &Self::PRESENTATION_COMPOSITE),
            params_fxaa: Self::uniform(device, "native-fxaa-params", &sizes.surface_texel()),
            look: Self::uniform(device, "native-post-look", &[0.; LOOK_FLOATS]),
            programs,
            targets: None,
            no_depth: super::gpu::depth(device, [1, 1]),
            sampler,
            settings: None,
            look_values: [0.; LOOK_FLOATS],
        };
        bloom.targets = Some(bloom.build_targets(device, sizes, depth));
        bloom
    }

    fn sized(&self) -> &PostTargets {
        self.targets.as_ref().expect("Bloom::new builds the post targets")
    }

    /// The texture the world draws into while post passes are on.
    pub(super) fn scene_view(&self) -> &wgpu::TextureView {
        &self.sized().scene_view
    }

    /// Recreate the size-dependent targets; `depth` is the renderer's new depth view.
    pub(super) fn resize(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, sizes: Sizes, depth: &wgpu::TextureView) {
        self.targets = Some(self.build_targets(device, sizes, depth));
        queue.write_buffer(&self.params_fxaa, 0, bytemuck::cast_slice(&sizes.surface_texel()));
    }

    /// Write this frame's settings; unchanged values cost no upload. `lens` is
    /// [tan(fov / 2), aspect, near, far]; `has_depth` is false on the 2D path,
    /// which draws no depth, so AO and fog stay off there.
    pub(super) fn configure(&mut self, queue: &wgpu::Queue, post: PostSettings, lens: [f32; 4], has_depth: bool) {
        if self.settings != Some(post) {
            let threshold = post.bloom.map_or(0.55, |bloom| bloom.0);
            queue.write_buffer(&self.params_extract, 0, bytemuck::cast_slice(&[threshold, threshold + 0.4, 0., 0.]));
            let (mode, exposure) = post.tone.map_or((0., 1.), |(aces, exposure)| (if aces { 2. } else { 1. }, exposure));
            let strength = post.bloom.map_or(0., |bloom| bloom.1);
            queue.write_buffer(&self.params_composite, 0, bytemuck::cast_slice(&[strength, exposure, mode, 0.]));
            self.settings = Some(post);
        }
        let look = post.look(lens, has_depth);
        if look != self.look_values {
            queue.write_buffer(&self.look, 0, bytemuck::cast_slice(&look));
            self.look_values = look;
        }
    }

    /// Go back to presentation Bloom's settings, those `new` starts with,
    /// for a frame without a declared pipeline.
    pub(super) fn use_presentation(&mut self, queue: &wgpu::Queue) {
        if self.settings.take().is_some() {
            queue.write_buffer(&self.params_extract, 0, bytemuck::cast_slice(&Self::PRESENTATION_EXTRACT));
            queue.write_buffer(&self.params_composite, 0, bytemuck::cast_slice(&Self::PRESENTATION_COMPOSITE));
        }
        if self.look_values != [0.; LOOK_FLOATS] {
            self.look_values = [0.; LOOK_FLOATS];
            queue.write_buffer(&self.look, 0, bytemuck::cast_slice(&self.look_values));
        }
    }

    /// Whether the passes read the scene's depth.
    pub(super) fn reads_depth(&self) -> bool {
        self.settings.is_some_and(|post| post.ao.is_some() || post.fog.is_some())
    }

    /// One pass over the whole target. It is returned open, so that more can be drawn over it.
    fn fullscreen<'a>(
        encoder: &'a mut wgpu::CommandEncoder,
        label: &'static str,
        target: &wgpu::TextureView,
        pipeline: &wgpu::RenderPipeline,
        groups: &[&wgpu::BindGroup],
        clock: &GpuClock,
    ) -> wgpu::RenderPass<'a> {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(label),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: clock.pass(label),
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(pipeline);
        for (index, group) in groups.iter().enumerate() {
            pass.set_bind_group(index as u32, *group, &[]);
        }
        pass.draw(0..3, 0..1);
        pass
    }

    /// Draws the finished picture into `target`; the last pass is returned open for what goes over it.
    pub(super) fn encode<'a>(&self, encoder: &'a mut wgpu::CommandEncoder, target: &wgpu::TextureView, clock: &GpuClock) -> wgpu::RenderPass<'a> {
        let t = self.sized();
        // Presentation Bloom (no declared pipeline) always runs the glow.
        if self.settings.is_none_or(|post| post.bloom.is_some()) {
            Self::fullscreen(encoder, "native-bloom-extract", &t.bright_a_view, &self.programs.extract, &[&t.extract_group], clock);
            Self::fullscreen(encoder, "native-bloom-blur-horizontal", &t.bright_b_view, &self.programs.blur, &[&t.blur_h_group], clock);
            // The vertical blur writes back to bright_a, the composite's glow.
            Self::fullscreen(encoder, "native-bloom-blur-vertical", &t.bright_a_view, &self.programs.blur, &[&t.blur_v_group], clock);
        }
        let antialias = self.settings.is_some_and(|post| post.fxaa);
        let look = if self.reads_depth() { &t.look_group } else { &t.flat_look_group };
        let composite = [&t.composite_group, look];
        if !antialias {
            return Self::fullscreen(encoder, "native-bloom-composite", target, &self.programs.composite, &composite, clock);
        }
        Self::fullscreen(encoder, "native-bloom-composite", &t.post_view, &self.programs.composite, &composite, clock);
        Self::fullscreen(encoder, "native-fxaa", target, &self.programs.fxaa, &[&t.fxaa_group], clock)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn bloom_shader_parses_and_validates() {
        let source = include_str!("../bloom.wgsl");
        let module = naga::front::wgsl::parse_str(source)
            .unwrap_or_else(|error| panic!("{}", error.emit_to_string(source)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .expect("bloom WGSL should validate before pipeline creation");
    }

    #[test]
    #[ignore = "requires a native GPU; run explicitly on a verified host"]
    fn gpu_presentation_bloom_frames_drop_a_declared_pipelines_settings() {
        pollster::block_on(async {
            let adapter = wgpu::Instance::default().request_adapter(&wgpu::RequestAdapterOptions::default()).await.unwrap();
            let (device, queue) = adapter.request_device(&wgpu::DeviceDescriptor::default()).await.unwrap();
            let depth = device.create_texture(&wgpu::TextureDescriptor {
                label: None, size: wgpu::Extent3d { width: 4, height: 4, depth_or_array_layers: 1 },
                mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Depth32Float,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING, view_formats: &[],
            }).create_view(&Default::default());
            let programs = super::PostPrograms::new(&device, super::BRIGHT_FORMAT, wgpu::TextureFormat::Rgba8UnormSrgb);
            let mut post = super::PostChain::new(&device, programs, super::Sizes { scene: [4, 4], surface: [6, 6] }, &depth);
            let declared = super::PostSettings { fxaa: true, ..Default::default() };
            post.configure(&queue, declared, [0.5, 1., 0.1, 100.], true);
            assert_eq!(post.settings, Some(declared));
            post.use_presentation(&queue);
            assert_eq!(post.settings, None, "presentation Bloom: the glow runs and FXAA does not");
            assert_eq!(post.look_values, [0.; super::LOOK_FLOATS]);
        });
    }
}
