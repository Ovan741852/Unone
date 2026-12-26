//! The programs of scene shader materials and timed effects (unone-shader), their pipelines, and the uniforms they read.
use std::{
    collections::HashMap,
    num::NonZero,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    thread::JoinHandle,
};

use unone_engine::{Geometry3DBlend, ShaderMaterialDefinition, ShaderUniform, WorldSnapshot};
use unone_shader::{Draw, FIRST_ATTRIBUTE, FIRST_INSTANCE, FxDefines, naga::Module};
use wgpu::VertexFormat;

use super::{Gpu, R, Stats, gpu::DEPTH_FORMAT, material_samplers::sampler_layout};
use crate::lod::View;

/// The largest group 1 block: `Draw` and 32 vec4 uniforms, rounded up to an offset's alignment.
const DRAW_WINDOW: u64 = 768;
const DRAW_ALIGNMENT: usize = 256;

/// Whose vertices a program reads.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) enum Shape {
    Sprite,
    Mesh,
    Effect(FxDefines),
}

/// A pipeline: a shape's vertex stage, a material's stages, and how the result meets the picture.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub(super) struct Look {
    pub(super) shape: Shape,
    pub(super) material: Option<String>,
    pub(super) blend: Blend,
    pub(super) double_sided: bool,
    /// Whether the pass has a depth buffer (2D scenes do; sprites over a 3D world do not).
    pub(super) depth: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) enum Blend {
    /// Replaces the picture and writes depth.
    Opaque,
    /// The same, but for the fragments below the cutoff, which are dropped.
    Cutout,
    Over,
    Add,
}

impl Blend {
    pub(super) fn of(blend: Geometry3DBlend) -> Self {
        match blend {
            Geometry3DBlend::Opaque => Self::Opaque,
            Geometry3DBlend::Cutout => Self::Cutout,
            Geometry3DBlend::Transparent => Self::Over,
            Geometry3DBlend::Additive => Self::Add,
        }
    }

    /// Whether what is behind is hidden.
    pub(super) fn solid(self) -> bool {
        matches!(self, Self::Opaque | Self::Cutout)
    }

    fn state(self) -> Option<wgpu::BlendState> {
        let add = wgpu::BlendComponent { dst_factor: wgpu::BlendFactor::One, ..wgpu::BlendState::ALPHA_BLENDING.color };
        match self {
            Self::Opaque | Self::Cutout => None,
            Self::Over => Some(wgpu::BlendState::ALPHA_BLENDING),
            Self::Add => Some(wgpu::BlendState { color: add, alpha: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, ..add } }),
        }
    }
}

/// The alpha below which a material drops a fragment.
pub(super) fn cutoff(blend: Geometry3DBlend, alpha_cutoff: f32) -> f32 {
    if blend == Geometry3DBlend::Cutout { alpha_cutoff } else { -1. }
}

pub(super) struct Programs {
    builder: Builder,
    /// The 2D camera and the 3D one, with the clock.
    frames: [(wgpu::Buffer, wgpu::BindGroup); 2],
    draw_layout: wgpu::BindGroupLayout,
    draws: Option<(wgpu::Buffer, wgpu::BindGroup)>,
    /// This frame's group 1 blocks, and what the buffer holds.
    blocks: Vec<u8>,
    uploaded: Vec<u8>,
    /// The definition each material's pipelines were built from.
    built: HashMap<String, ShaderMaterialDefinition>,
    pipelines: HashMap<Look, Arc<wgpu::RenderPipeline>>,
    /// Those of meshes nobody sees yet, built beside the frames.
    coming: HashMap<Look, JoinHandle<R<wgpu::RenderPipeline>>>,
}

/// How many programs are built beside the frames at once: a phone has two fast cores, and the game needs one.
const BESIDE: usize = 2;

/// What every pipeline is built with.
#[derive(Clone)]
struct Builder {
    device: wgpu::Device,
    format: wgpu::TextureFormat,
    samples: u32,
    /// Groups 0 to 2, for the layouts of materials with samplers.
    groups: [wgpu::BindGroupLayout; 3],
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

impl Programs {
    pub(super) fn new(gpu: &Gpu, texture_layout: &wgpu::BindGroupLayout, tables: &wgpu::BindGroupLayout, samples: u32) -> Self {
        let device = &gpu.device;
        let group_layout = |label, dynamic| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some(label), entries: &[uniform(0, dynamic)] })
        };
        let frame_layout = group_layout("native-shader-frame", false);
        let draw_layout = group_layout("native-shader-draw", true);
        let frames = std::array::from_fn(|_| {
            let frame = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("native-shader-frame"),
                size: 160,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("native-shader-frame"),
                layout: &frame_layout,
                entries: &[wgpu::BindGroupEntry { binding: 0, resource: frame.as_entire_binding() }],
            });
            (frame, group)
        });
        let layout = |label, groups: &[Option<&wgpu::BindGroupLayout>]| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: groups,
                immediate_size: 0,
            })
        };
        let base = [Some(&frame_layout), Some(&draw_layout), Some(texture_layout)];
        let builder = Builder {
            device: device.clone(),
            format: gpu.scene_format,
            samples,
            layout: layout("native-shader-layout", &base),
            effect_layout: layout("native-fx-layout", &[base[0], base[1], base[2], Some(tables)]),
            groups: [frame_layout, draw_layout.clone(), texture_layout.clone()],
        };
        Self {
            builder,
            frames,
            draw_layout,
            draws: None,
            blocks: Vec::new(),
            uploaded: Vec::new(),
            built: HashMap::new(),
            pipelines: HashMap::new(),
            coming: HashMap::new(),
        }
    }

    /// The cameras and clock of this frame; forgets the last frame's draws.
    pub(super) fn begin(&mut self, gpu: &Gpu, s: &WorldSnapshot, view: Option<&View>) {
        self.blocks.clear();
        let [width, height] = gpu.scene_size().map(|side| side as f32);
        let view_height = (s.camera.view_height / s.camera.zoom).max(0.0001) as f32;
        let flat = camera_2d(s.camera.position.x as f32, s.camera.position.y as f32, view_height, width / height.max(1.));
        for ((buffer, _), camera) in self.frames.iter().zip([Some(flat), view.map(View::matrices)]) {
            let Some(camera) = camera else { continue };
            let mut frame = camera.to_vec();
            frame.extend([0., 0., width, height, s.time_seconds as f32, s.frame as f32, 0., 0.]);
            gpu.queue.write_buffer(buffer, 0, bytemuck::cast_slice(&frame));
        }
    }

    /// Keeps the uniforms of one draw; returns its offset for `bind`.
    pub(super) fn block<'a>(
        &mut self,
        draw: Draw,
        material: Option<&'a ShaderMaterialDefinition>,
        replaced: impl Fn(&str) -> Option<&'a ShaderUniform>,
    ) -> u32 {
        let at = self.blocks.len();
        self.blocks.extend(unone_shader::draw_bytes(draw, material, replaced));
        self.blocks.resize(self.blocks.len().next_multiple_of(DRAW_ALIGNMENT), 0);
        at as u32
    }

    /// Upload this frame's draws when they changed.
    pub(super) fn upload(&mut self, gpu: &Gpu, stats: &mut Stats) {
        if self.blocks.is_empty() || self.blocks == self.uploaded {
            return;
        }
        let needed = self.blocks.len() as u64 + DRAW_WINDOW;
        if self.draws.as_ref().is_none_or(|(buffer, _)| buffer.size() < needed) {
            let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("native-shader-draws"),
                size: needed.next_power_of_two(),
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let window = wgpu::BufferBinding { buffer: &buffer, offset: 0, size: wgpu::BufferSize::new(DRAW_WINDOW) };
            let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("native-shader-draws"),
                layout: &self.draw_layout,
                entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::Buffer(window) }],
            });
            self.draws = Some((buffer, group));
        }
        gpu.queue.write_buffer(&self.draws.as_ref().expect("made above").0, 0, &self.blocks);
        stats.uploaded += self.blocks.len() as u64;
        self.uploaded.clone_from(&self.blocks);
    }

    /// Groups 0 and 1 for the draw `block` kept at `offset`, seen by the 2D camera or by the 3D one.
    pub(super) fn bind(&self, pass: &mut wgpu::RenderPass<'_>, offset: u32, in_3d: bool) {
        pass.set_bind_group(0, &self.frames[usize::from(in_3d)].1, &[]);
        pass.set_bind_group(1, &self.draws.as_ref().expect("uploaded in prepare").1, &[offset]);
    }

    /// The pipeline of `look`, built the first time or after its material's stages changed.
    pub(super) fn pipeline(&mut self, look: &Look, material: Option<&ShaderMaterialDefinition>) -> R<Arc<wgpu::RenderPipeline>> {
        self.forget_changed(look, material);
        if let Some(pipeline) = self.pipelines.get(look) {
            return Ok(pipeline.clone());
        }
        let pipeline = Arc::new(match self.coming.remove(look) {
            Some(building) => arrived(building)?,
            None => self.builder.build(look, material)?,
        });
        self.pipelines.insert(look.clone(), pipeline.clone());
        Ok(pipeline)
    }

    /// Drops the pipelines of a material whose stages are no longer the ones they were built from.
    fn forget_changed(&mut self, look: &Look, material: Option<&ShaderMaterialDefinition>) {
        if let (Some(id), Some(material)) = (&look.material, material)
            && !self.built.get(id).is_some_and(|built| same_stages(built, material))
        {
            self.pipelines.retain(|known, _| known.material != look.material);
            self.coming.retain(|known, _| known.material != look.material);
            self.built.insert(id.clone(), material.clone());
        }
    }

    /// Builds what `wanted` still lacks. What is seen this frame is built on every core at once, for a game's first
    /// picture may need dozens of programs and a phone's driver takes tens of milliseconds for each. The rest is built
    /// beside the frames, a few at a time, so that a game may make its meshes early without halting.
    pub(super) fn build_ahead(&mut self, wanted: &[Wanted<'_>]) -> R<()> {
        for wanted in wanted {
            self.forget_changed(&wanted.look, wanted.material);
        }
        let done: Vec<Look> = self.coming.iter().filter(|(_, building)| building.is_finished()).map(|(look, _)| look.clone()).collect();
        for look in done {
            if let Some(building) = self.coming.remove(&look) {
                self.pipelines.insert(look, Arc::new(arrived(building)?));
            }
        }
        let mut missing: Vec<&Wanted<'_>> = Vec::new();
        for entry in wanted.iter().filter(|wanted| wanted.seen) {
            let look = &entry.look;
            if !self.pipelines.contains_key(look) && !self.coming.contains_key(look) && !missing.iter().any(|known| known.look == *look) {
                missing.push(entry);
            }
        }
        if missing.len() > 1 {
            let built = in_parallel(missing.len(), |i| self.builder.build(&missing[i].look, missing[i].material));
            for (wanted, pipeline) in missing.into_iter().zip(built) {
                self.pipelines.insert(wanted.look.clone(), Arc::new(pipeline?));
            }
        }
        for Wanted { look, material, .. } in wanted.iter().filter(|wanted| !wanted.seen) {
            if self.coming.len() >= BESIDE {
                break;
            }
            if self.pipelines.contains_key(look) || self.coming.contains_key(look) {
                continue;
            }
            let (builder, look, material) = (self.builder.clone(), look.clone(), material.cloned());
            let build = {
                let look = look.clone();
                move || builder.build(&look, material.as_ref())
            };
            // Without a thread to spare it is built when it is first seen.
            if let Ok(building) = std::thread::Builder::new().name("unone-program".into()).spawn(build) {
                self.coming.insert(look, building);
            }
        }
        Ok(())
    }
}

/// A program a mesh of this frame is drawn with, now (`seen`) or once it has copies in view.
pub(super) struct Wanted<'a> {
    pub(super) look: Look,
    pub(super) material: Option<&'a ShaderMaterialDefinition>,
    pub(super) seen: bool,
}

/// What a thread built.
fn arrived(building: JoinHandle<R<wgpu::RenderPipeline>>) -> R<wgpu::RenderPipeline> {
    building.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

impl Builder {
    fn build(&self, look: &Look, material: Option<&ShaderMaterialDefinition>) -> R<wgpu::RenderPipeline> {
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

/// `work` for each number below `count`, spread over the cores; the results keep their order.
fn in_parallel<T: Send>(count: usize, work: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let next = AtomicUsize::new(0);
    let take = || {
        let numbers = std::iter::repeat_with(|| next.fetch_add(1, Ordering::Relaxed)).take_while(|&i| i < count);
        numbers.map(|i| (i, work(i))).collect::<Vec<_>>()
    };
    let workers = std::thread::available_parallelism().map_or(1, NonZero::get).min(count);
    let mut done = std::thread::scope(|scope| {
        let others: Vec<_> = (1..workers).map(|_| scope.spawn(take)).collect();
        let mut done = take();
        for other in others {
            done.extend(other.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic)));
        }
        done
    });
    done.sort_unstable_by_key(|&(i, _)| i);
    done.into_iter().map(|(_, result)| result).collect()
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

/// The Web player's 2D camera as GLSL reads it, view then projection by column: 10 above the picture, seeing 1000 units
/// both ways.
fn camera_2d(x: f32, y: f32, view_height: f32, aspect: f32) -> [f32; 32] {
    let mut m = [0.; 32];
    for at in [0, 5, 10, 15, 31] {
        m[at] = 1.;
    }
    (m[12], m[13], m[14]) = (-x, -y, -10.);
    (m[16], m[21], m[26]) = (2. / (view_height * aspect.max(0.0001)), 2. / view_height, -0.001);
    m
}

/// Whether two definitions build the same programs: only uniform values may differ.
fn same_stages(a: &ShaderMaterialDefinition, b: &ShaderMaterialDefinition) -> bool {
    let types = |m: &ShaderMaterialDefinition| -> Vec<(String, std::mem::Discriminant<ShaderUniform>)> {
        m.uniforms.iter().map(|(name, value)| (name.clone(), std::mem::discriminant(value))).collect()
    };
    a.fragment == b.fragment
        && a.vertex == b.vertex
        && a.attributes == b.attributes
        && a.varyings == b.varyings
        && a.samplers == b.samplers
        && types(a) == types(b)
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

/// A buffer that is written in place and made again only to grow.
#[derive(Default)]
pub(super) struct Retained(Option<wgpu::Buffer>);

impl Retained {
    pub(super) fn write(&mut self, gpu: &Gpu, usage: wgpu::BufferUsages, bytes: &[u8], stats: &mut Stats) {
        if bytes.is_empty() {
            return;
        }
        if self.0.as_ref().is_none_or(|buffer| buffer.size() < bytes.len() as u64) {
            self.0 = Some(gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("native-shader-vertices"),
                size: bytes.len().next_power_of_two() as u64,
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
        }
        gpu.queue.write_buffer(self.0.as_ref().expect("made above"), 0, bytes);
        stats.uploaded += bytes.len() as u64;
    }

    pub(super) fn get(&self) -> &wgpu::Buffer {
        self.0.as_ref().expect("written before it is drawn")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_camera_places_what_it_sees_as_the_sprite_shader_does() {
        let m = camera_2d(3., -2., 10., 2.);
        let clip = |x: f32, y: f32, z: f32| {
            let view = [x + m[12], y + m[13], z + m[14]];
            [view[0] * m[16], view[1] * m[21], (view[2] * m[26] + 1.) * 0.5]
        };
        assert_eq!(clip(3., -2., 0.)[..2], [0., 0.]);
        assert_eq!(clip(13., 3., 0.)[..2], [1., 1.]);
        // sprite.wgsl: 0.505 - layer / 1000 / 2000.
        for layer in [-40f32, 0., 7., 900.] {
            assert!((clip(0., 0., layer / 1000.)[2] - (0.505 - layer / 1000. / 2000.)).abs() < 2e-7);
        }
    }

    #[test]
    fn parallel_work_keeps_its_order_and_does_everything_once() {
        let calls = AtomicUsize::new(0);
        let squares = in_parallel(100, |i| {
            calls.fetch_add(1, Ordering::Relaxed);
            i * i
        });
        assert_eq!(squares, (0..100).map(|i| i * i).collect::<Vec<_>>());
        assert_eq!(calls.into_inner(), 100);
        assert!(in_parallel(0, |i| i).is_empty());
    }

    #[test]
    fn a_material_builds_again_for_new_stages_but_not_for_new_values() {
        let material = |fragment: &str, glow: serde_json::Value| -> ShaderMaterialDefinition {
            serde_json::from_value(serde_json::json!({"fragment": fragment, "uniforms": {"glow": glow}})).unwrap()
        };
        let first = material("a", 1.into());
        assert!(same_stages(&first, &material("a", 2.into())));
        assert!(!same_stages(&first, &material("b", 1.into())));
        assert!(!same_stages(&first, &material("a", serde_json::json!([1, 2]))));
    }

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
