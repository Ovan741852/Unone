//! The 3D world pass's GPU state: the camera uniform, the mesh and sky
//! pipelines, scene lighting and materials.
use crate::{gpu_code::{GpuDevice, Group, Program}, lighting::{LightingGpu, MaterialsGpu}};
use super::Gpu;

pub(super) struct ScenePass {
    pub(super) camera: wgpu::Buffer,
    pub(super) camera_group: wgpu::BindGroup,
    pub(super) mesh_pipeline: wgpu::RenderPipeline,
    /// Draws the environment panorama as the sky.
    pub(super) sky_pipeline: wgpu::RenderPipeline,
    /// Scene lighting: the mesh pipeline's group 2 and the sun's shadow pass.
    pub(super) lighting: LightingGpu,
    /// Scene materials: the mesh pipeline's group 3.
    pub(super) materials: MaterialsGpu,
}

impl ScenePass {
    /// `samples` is the world pass's MSAA sample count.
    pub(super) fn new(gpu: &Gpu, camera_layout: &Group, texture_layout: &Group, samples: u32) -> Self {
        let device = gpu.device();
        let camera = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let camera_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: camera_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: camera.as_entire_binding(),
            }],
        });
        let lighting = LightingGpu::new(device, gpu.queue(), texture_layout);
        let materials = MaterialsGpu::new(device);
        let groups = [camera_layout, texture_layout, lighting.layout(), materials.layout()];
        let program = device.wgsl("native-world", include_str!("../render.wgsl"), &groups);
        let mesh_pipeline = mesh_pipeline(device, &program, gpu.scene_format(), samples);
        let sky_pipeline = sky_pipeline(device, &program, gpu.scene_format(), samples);
        Self { camera, camera_group, mesh_pipeline, sky_pipeline, lighting, materials }
    }
}

/// The camera uniform's bind group layout, shared by the mesh, sky, particle
/// and sprite pipelines.
pub(super) fn camera_layout(device: &GpuDevice) -> Group {
    let camera = wgpu::BindGroupLayoutEntry {
        binding: 0,
        // FRAGMENT: lit meshes turn their normals towards the camera.
        visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    };
    device.group("native-camera", &[camera])
}

/// Instanced meshes. Vertices are position, uv and normal
/// (lighting::mesh_vertices); instances are position, rotation and scale.
fn mesh_pipeline(device: &GpuDevice, program: &Program<'_>, format: wgpu::TextureFormat, samples: u32) -> wgpu::RenderPipeline {
    program.pipeline(["vs", "fs"], |stages| device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: None,
        layout: stages.layout(),
        vertex: stages.vertex(&[
            Some(wgpu::VertexBufferLayout {
                array_stride: 32,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![0=>Float32x3,1=>Float32x2,5=>Float32x3],
            }),
            Some(wgpu::VertexBufferLayout {
                array_stride: 40,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &wgpu::vertex_attr_array![2=>Float32x3,3=>Float32x4,4=>Float32x3],
            }),
        ]),
        fragment: stages.fragment(&[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })]),
        primitive: wgpu::PrimitiveState { cull_mode: None, ..Default::default() },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: wgpu::TextureFormat::Depth32Float,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Less),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: wgpu::MultisampleState { count: samples, ..Default::default() },
        multiview_mask: None,
        cache: None,
    }))
}

fn sky_pipeline(device: &GpuDevice, program: &Program<'_>, format: wgpu::TextureFormat, samples: u32) -> wgpu::RenderPipeline {
    program.pipeline(["vs_sky", "fs_sky"], |stages| device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("native-sky"),
        layout: stages.layout(),
        vertex: stages.vertex(&[]),
        fragment: stages.fragment(&[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })]),
        primitive: wgpu::PrimitiveState::default(),
        // Drawn first, behind everything, writing no depth.
        depth_stencil: Some(wgpu::DepthStencilState {
            format: wgpu::TextureFormat::Depth32Float,
            depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::Always),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: wgpu::MultisampleState { count: samples, ..Default::default() },
        multiview_mask: None,
        cache: None,
    }))
}
