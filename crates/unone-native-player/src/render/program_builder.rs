//! How the program of a look is built: its stages, what it is bound to, and the vertices it reads.
use std::sync::Arc;

use unone_engine::ShaderMaterialDefinition;
use unone_shader::{FIRST_ATTRIBUTE, FIRST_INSTANCE, naga::Module};
use wgpu::VertexFormat;

use super::{R, gpu::DEPTH_FORMAT, material_samplers::sampler_layout, program_store::ProgramStore, programs::{Blend, Look, Shape}};

/// What every pipeline is built with.
#[derive(Clone)]
pub(super) struct Builder {
    device: wgpu::Device,
    pub(super) programs: Arc<ProgramStore>,
    format: wgpu::TextureFormat,
    samples: u32,
    /// Groups 0 to 2, for the layouts of materials with samplers.
    pub(super) groups: [wgpu::BindGroupLayout; 3],
    layout: wgpu::PipelineLayout,
    effect_layout: wgpu::PipelineLayout,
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
pub(super) fn effect_tables_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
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
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("native-fx-tables"),
        entries: &[table(0), table(1), table(2), uniform(3, false)],
    })
}

impl Builder {
    pub(super) fn new(
        device: &wgpu::Device,
        programs: Arc<ProgramStore>,
        format: wgpu::TextureFormat,
        texture_layout: &wgpu::BindGroupLayout,
        tables: &wgpu::BindGroupLayout,
        samples: u32,
    ) -> Self {
        let group_layout = |label, dynamic| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some(label), entries: &[uniform(0, dynamic)] })
        };
        let groups = [group_layout("native-shader-frame", false), group_layout("native-shader-draw", true), texture_layout.clone()];
        let layout = |label, groups: &[Option<&wgpu::BindGroupLayout>]| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some(label), bind_group_layouts: groups, immediate_size: 0 })
        };
        let [a, b, c] = groups.each_ref().map(Some);
        Self {
            device: device.clone(),
            programs,
            format,
            samples,
            layout: layout("native-shader-layout", &[a, b, c]),
            effect_layout: layout("native-fx-layout", &[a, b, c, Some(tables)]),
            groups,
        }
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
            Shape::Sprite => (unone_shader::sprite_vertex()?, unone_shader::mesh_fragment(id, material, cutout)?),
            Shape::Mesh => (unone_shader::mesh_vertex(id, material)?, unone_shader::mesh_fragment(id, material, cutout)?),
            Shape::Effect(defines) => (unone_shader::fx_vertex(defines)?, unone_shader::fx_fragment(id, material, cutout)?),
        };
        let module = |module: Module| {
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(id),
                source: wgpu::ShaderSource::Naga(std::borrow::Cow::Owned(module)),
            })
        };
        let (vertex, fragment) = (module(vertex), module(fragment));
        let vertices = Vertices::of(look.shape, material);
        let sampled = material.filter(|m| !m.samplers.is_empty()).map(|material| {
            let [a, b, c] = &self.groups;
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("native-shader-sampler-layout"),
                bind_group_layouts: &[Some(a), Some(b), Some(c), Some(&sampler_layout(device, material))],
                immediate_size: 0,
            })
        });
        let layout = if matches!(look.shape, Shape::Effect(_)) { &self.effect_layout } else { sampled.as_ref().unwrap_or(&self.layout) };
        Ok(device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(id),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module: &vertex,
                entry_point: Some("main"),
                buffers: &vertices.buffers(),
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &fragment,
                entry_point: Some("main"),
                targets: &[Some(wgpu::ColorTargetState { format: *format, blend: look.blend.state(), write_mask: wgpu::ColorWrites::ALL })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState { cull_mode: (!look.double_sided).then_some(wgpu::Face::Back), ..Default::default() },
            depth_stencil: look.depth.then(|| depth_state(look.blend.solid())),
            multisample: wgpu::MultisampleState { count: self.samples, ..Default::default() },
            multiview_mask: None,
            cache: None,
        }))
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
