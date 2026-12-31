//! 2D sprites: instanced quads in runs that share a texture, drawn over the
//! 3D world or on their own on the 2D path.
use std::sync::Arc;

use wgpu::util::DeviceExt;

use unone_engine::WorldSnapshot;

use super::{Gpu, R, Stats, stats::Phase, program_builder::depth_state, programs::Programs, textures::{TextureResidency, Textures}};

/// A run of sprites, with the pipeline and uniforms of its shader material.
pub(super) struct SpriteDraw {
    asset: String,
    sprites: std::ops::Range<u32>,
    material: Option<(Arc<wgpu::RenderPipeline>, u32)>,
}

impl SpriteDraw {
    pub(super) fn new(asset: String, sprites: std::ops::Range<u32>, material: Option<(Arc<wgpu::RenderPipeline>, u32)>) -> Self {
        Self { asset, sprites, material }
    }

    #[cfg(test)]
    pub(super) fn sprites(&self) -> std::ops::Range<u32> {
        self.sprites.clone()
    }

    /// Take in the run after this one when both draw alike.
    pub(super) fn join(&mut self, next: &Self) -> bool {
        let plain = self.material.is_none() && next.material.is_none();
        let same = plain && self.asset == next.asset && self.sprites.end == next.sprites.start;
        if same {
            self.sprites.end = next.sprites.end;
        }
        same
    }
}

pub(super) struct Sprites2d {
    /// Over a 3D world, and in a 2D scene, whose pass has a depth buffer.
    pipelines: [wgpu::RenderPipeline; 2],
    /// [x, y, view height, aspect] of the 2D camera.
    camera: wgpu::Buffer,
    camera_group: wgpu::BindGroup,
    quad_vertices: wgpu::Buffer,
    quad_indices: wgpu::Buffer,
    frame: crate::sprites::Frame,
    instances: Option<wgpu::Buffer>,
    capacity: usize,
    last_instances: Vec<crate::sprites::Instance>,
    last_camera: Option<[f32; 4]>,
}

impl Sprites2d {
    /// `samples` is the world pass's MSAA sample count.
    pub(super) fn new(gpu: &Gpu, camera_layout: &wgpu::BindGroupLayout, texture_layout: &wgpu::BindGroupLayout, samples: u32) -> Self {
        let device = gpu.device();
        let camera = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("native-sprite-camera"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let camera_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("native-sprite-camera-group"),
            layout: camera_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: camera.as_entire_binding(),
            }],
        });
        let layouts = [Some(camera_layout), Some(texture_layout)];
        let pipelines = [false, true].map(|depth| sprite_pipeline(device, &layouts, gpu.scene_format(), samples, depth));
        let quad_vertices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("native-sprite-quad"),
            contents: bytemuck::cast_slice(&[
                -0.5f32, -0.5, 0., 1.,
                 0.5, -0.5, 1., 1.,
                 0.5,  0.5, 1., 0.,
                -0.5,  0.5, 0., 0.,
            ]),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let quad_indices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("native-sprite-indices"),
            contents: bytemuck::cast_slice(&[0u32, 1, 2, 0, 2, 3]),
            usage: wgpu::BufferUsages::INDEX,
        });
        Self {
            pipelines,
            camera,
            camera_group,
            quad_vertices,
            quad_indices,
            frame: Default::default(),
            instances: None,
            capacity: 0,
            last_instances: Vec::new(),
            last_camera: None,
        }
    }

    /// Lay out this frame's drawable sprites and upload what changed.
    pub(super) fn prepare(&mut self, gpu: &Gpu, s: &WorldSnapshot, textures: &Textures, residency: &TextureResidency, stats: &mut Stats) -> R<()> {
        let started = std::time::Instant::now();
        let here = |entity: &unone_engine::EntitySnapshot| entity.sprite.as_ref().is_none_or(|sprite| !textures.coming(&sprite.asset));
        self.frame.prepare_selected(&s.entities, |entity| residency.drawable(entity) && here(entity));
        for run in self.frame.runs() {
            if textures.bind_group(&run.asset).is_none() {
                return Err(format!("NATIVE_SPRITE_TEXTURE_MISSING: {}", run.asset));
            }
        }
        stats.ran(Phase::SpritePrepare, started);
        let started = std::time::Instant::now();
        let height = s.camera.visible_height();
        let camera = [
            s.camera.position.x as f32,
            s.camera.position.y as f32,
            height as f32,
            gpu.aspect(),
        ];
        if self.last_camera != Some(camera) {
            gpu.queue().write_buffer(&self.camera, 0, bytemuck::cast_slice(&camera));
            stats.upload(std::mem::size_of_val(&camera) as u64);
            self.last_camera = Some(camera);
        }
        let bytes = bytemuck::cast_slice(self.frame.instances());
        if bytes.len() > self.capacity {
            self.capacity = bytes.len().next_power_of_two();
            self.instances = Some(gpu.device().create_buffer(&wgpu::BufferDescriptor {
                label: Some("native-sprite-instances"),
                size: self.capacity as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
            self.last_instances.clear();
        }
        if self.last_instances != self.frame.instances() {
            if !bytes.is_empty() {
                gpu.queue().write_buffer(self.instances.as_ref().unwrap(), 0, bytes);
                stats.upload(bytes.len() as u64);
            }
            self.last_instances.clear();
            self.last_instances.extend_from_slice(self.frame.instances());
        }
        stats.ran(Phase::SpriteUpload, started);
        Ok(())
    }

    pub(super) fn runs(&self) -> &[crate::sprites::Run] {
        self.frame.runs()
    }

    pub(super) fn draw(
        &self, pass: &mut wgpu::RenderPass<'_>, draw: &SpriteDraw, textures: &Textures, programs: &Programs, depth: bool, stats: &mut Stats,
    ) {
        let picture = &*textures.bind_groups()[&draw.asset];
        match &draw.material {
            Some((pipeline, block)) => {
                pass.set_pipeline(pipeline);
                programs.bind(pass, *block, false);
                pass.set_bind_group(2, picture, &[]);
            }
            None => {
                pass.set_pipeline(&self.pipelines[usize::from(depth)]);
                pass.set_bind_group(0, &self.camera_group, &[]);
                pass.set_bind_group(1, picture, &[]);
            }
        }
        pass.set_vertex_buffer(0, self.quad_vertices.slice(..));
        pass.set_index_buffer(self.quad_indices.slice(..), wgpu::IndexFormat::Uint32);
        if let Some(buffer) = &self.instances {
            pass.set_vertex_buffer(1, buffer.slice(..));
        }
        pass.draw_indexed(0..6, 0, draw.sprites.clone());
        let count = draw.sprites.len() as u64;
        stats.draw(count, 2 * count);
    }
}

fn sprite_pipeline(
    device: &wgpu::Device,
    layouts: &[Option<&wgpu::BindGroupLayout>],
    format: wgpu::TextureFormat,
    samples: u32,
    depth: bool,
) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("native-sprite"),
        source: wgpu::ShaderSource::Wgsl(include_str!("../sprite.wgsl").into()),
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("native-sprite-pipeline"),
        layout: Some(&device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("native-sprite-layout"),
            bind_group_layouts: layouts,
            immediate_size: 0,
        })),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs"),
            buffers: &[
                Some(wgpu::VertexBufferLayout {
                    array_stride: 16,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0=>Float32x2,1=>Float32x2],
                }),
                Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<crate::sprites::Instance>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![2=>Float32x2,3=>Float32x2,4=>Float32,5=>Float32,6=>Float32x4,7=>Float32],
                }),
            ],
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
        primitive: wgpu::PrimitiveState { cull_mode: None, ..Default::default() },
        // The whole quad writes depth, its empty corners too, as in the Web player.
        depth_stencil: depth.then(|| depth_state(true)),
        multisample: wgpu::MultisampleState { count: samples, ..Default::default() },
        multiview_mask: None,
        cache: None,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn sprite_shader_parses_and_validates() {
        let source = include_str!("../sprite.wgsl");
        let module = naga::front::wgsl::parse_str(source)
            .unwrap_or_else(|error| panic!("{}", error.emit_to_string(source)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
            .expect("sprite WGSL should validate before pipeline creation");
    }
}
