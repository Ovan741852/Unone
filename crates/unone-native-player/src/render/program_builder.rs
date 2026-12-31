//! How the program of a look is built: its stages, what it is bound to, and the vertices it reads.
use std::sync::Arc;

use unone_engine::ShaderMaterialDefinition;
use unone_shader::{FIRST_ATTRIBUTE, FIRST_INSTANCE, Source};
use wgpu::VertexFormat;

use crate::gpu_code::{GpuDevice, Group};
use super::{R, gpu::DEPTH_FORMAT, material_samplers::sampler_layout, program_store::ProgramStore, programs::{Blend, Look, Shape}};

/// What every pipeline is built with.
#[derive(Clone)]
pub(super) struct Builder {
    device: GpuDevice,
    pub(super) programs: Arc<ProgramStore>,
    format: wgpu::TextureFormat,
    samples: u32,
    /// Groups 0 to 2.
    pub(super) groups: [Group; 3],
    /// Group 3 of an effect.
    tables: Group,
}

fn uniform(binding: u32, dynamic: bool) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
        ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: dynamic, min_binding_size: None },
        count: None,
    }
}

/// Group 3: the effect table, the rows, the records and the shared numbers.
pub(super) fn effect_tables_layout(device: &GpuDevice) -> Group {
    let table = |binding| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: false },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    };
    device.group("native-fx-tables", &[table(0), table(1), table(2), uniform(3, false)])
}

impl Builder {
    pub(super) fn new(
        device: &GpuDevice,
        programs: Arc<ProgramStore>,
        format: wgpu::TextureFormat,
        texture_layout: &Group,
        tables: &Group,
        samples: u32,
    ) -> Self {
        let group = |label, dynamic| device.group(label, &[uniform(0, dynamic)]);
        let groups = [group("native-shader-frame", false), group("native-shader-draw", true), texture_layout.clone()];
        Self { device: device.clone(), programs, format, samples, groups, tables: tables.clone() }
    }

    /// The program of `look`: a new one, or the one already built or being built for this device.
    pub(super) fn build(&self, look: &Look, material: Option<&ShaderMaterialDefinition>) -> R<wgpu::RenderPipeline> {
        self.programs.program(self.key(look), material, || self.compile(look, material))
    }

    /// Whether `build` answers at once.
    pub(super) fn has(&self, look: &Look, material: Option<&ShaderMaterialDefinition>) -> bool {
        self.programs.has(&self.key(look), material)
    }

    fn key(&self, look: &Look) -> (Look, wgpu::TextureFormat, u32) {
        (look.clone(), self.format, self.samples)
    }

    fn compile(&self, look: &Look, material: Option<&ShaderMaterialDefinition>) -> R<wgpu::RenderPipeline> {
        let Self { device, format, .. } = self;
        let id = look.material.as_deref().unwrap_or("engine");
        let cutout = look.blend == Blend::Cutout;
        let (vertex, fragment) = match look.shape {
            Shape::Sprite => (unone_shader::sprite_vertex(), unone_shader::mesh_fragment(id, material, cutout)),
            Shape::Mesh => (unone_shader::mesh_vertex(id, material), unone_shader::mesh_fragment(id, material, cutout)),
            Shape::Effect(defines) => (unone_shader::fx_vertex(defines), unone_shader::fx_fragment(id, material, cutout)?),
        };
        let fourth = match (look.shape, material) {
            (Shape::Effect(_), _) => Some(self.tables.clone()),
            (_, Some(material)) if !material.samplers.is_empty() => Some(sampler_layout(device, material)),
            _ => None,
        };
        let groups: Vec<_> = self.groups.iter().chain(&fourth).collect();
        let vertices = Vertices::of(look.shape, material);
        let program = device.glsl(id, [&vertex, &fragment], &groups)?;
        Ok(program.pipeline([Source::ENTRY; 2], |stages| device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(id),
            layout: stages.layout(),
            vertex: stages.vertex(&vertices.buffers()),
            fragment: stages.fragment(&[Some(wgpu::ColorTargetState { format: *format, blend: look.blend.state(), write_mask: wgpu::ColorWrites::ALL })]),
            primitive: wgpu::PrimitiveState { cull_mode: (!look.double_sided).then_some(wgpu::Face::Back), ..Default::default() },
            depth_stencil: look.depth.then(|| depth_state(look.blend.solid())),
            multisample: wgpu::MultisampleState { count: self.samples, ..Default::default() },
            multiview_mask: None,
            cache: None,
        })))
    }
}

/// Nearer or equal passes, as in the Web player.
pub(super) fn depth_state(write: bool) -> wgpu::DepthStencilState {
    wgpu::DepthStencilState {
        format: DEPTH_FORMAT,
        depth_write_enabled: Some(write),
        depth_compare: Some(wgpu::CompareFunction::LessEqual),
        stencil: Default::default(),
        bias: Default::default(),
    }
}

/// Vertex buffer 0, one record per vertex, and 1, one per drawn copy.
struct Vertices {
    strides: [u64; 2],
    attributes: [Vec<wgpu::VertexAttribute>; 2],
}

impl Vertices {
    fn of(shape: Shape, material: Option<&ShaderMaterialDefinition>) -> Self {
        use VertexFormat::{Float32, Float32x2, Float32x3, Float32x4};
        let (vertex, copy, first_copy) = match shape {
            Shape::Sprite => (vec![Float32x2; 2], vec![Float32x2, Float32x2, Float32, Float32, Float32x4, Float32], 2),
            Shape::Effect(_) => (vec![Float32x3], vec![Float32], 1),
            Shape::Mesh => {
                let mut vertex = vec![Float32x3, Float32x2, Float32x4];
                debug_assert_eq!(vertex.len(), FIRST_ATTRIBUTE as usize);
                let own = material.iter().flat_map(|m| &m.attributes);
                vertex.extend(own.map(|a| [Float32, Float32x2, Float32x3, Float32x4][usize::from(a.size) - 1]));
                // Three axes, the place and the copy's number, its colour: super::meshes2d::record.
                (vertex, vec![Float32x3, Float32x3, Float32x3, Float32x4, Float32x4], FIRST_INSTANCE)
            }
        };
        let ((a, attributes), (b, copies)) = (packed(&vertex, 0), packed(&copy, first_copy));
        Self { strides: [a, b], attributes: [attributes, copies] }
    }

    fn buffers(&self) -> [Option<wgpu::VertexBufferLayout<'_>>; 2] {
        let layout = |i: usize, step_mode| {
            Some(wgpu::VertexBufferLayout { array_stride: self.strides[i], step_mode, attributes: &self.attributes[i] })
        };
        [layout(0, wgpu::VertexStepMode::Vertex), layout(1, wgpu::VertexStepMode::Instance)]
    }
}

/// Formats one after another: the record's length and its attributes.
fn packed(formats: &[VertexFormat], first: u32) -> (u64, Vec<wgpu::VertexAttribute>) {
    let mut offset = 0;
    let attributes = formats
        .iter()
        .zip(first..)
        .map(|(&format, shader_location)| {
            let attribute = wgpu::VertexAttribute { format, offset, shader_location };
            offset += format.size();
            attribute
        })
        .collect();
    (offset, attributes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mesh_vertices_match_the_engine_layout() {
        let material = serde_json::from_value(
            serde_json::json!({"fragment": "", "attributes": [{"name": "fold", "size": 3}, {"name": "trait", "size": 2}]}),
        )
        .unwrap();
        let vertices = Vertices::of(Shape::Mesh, Some(&material));
        assert_eq!(vertices.strides, [36 + 20, super::super::meshes2d::COPY_BYTES as u64]);
        assert_eq!(vertices.attributes[1].last().unwrap().shader_location, 15);
        assert_eq!(Vertices::of(Shape::Sprite, None).strides, [16, std::mem::size_of::<crate::sprites::Instance>() as u64]);
    }
}
