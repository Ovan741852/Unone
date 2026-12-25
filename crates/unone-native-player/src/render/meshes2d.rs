//! `api.geometry3d` meshes, seen by the 2D camera or the 3D one: buffers kept per mesh and written again only when it
//! changes.
use std::{collections::BTreeMap, sync::Arc};

use unone_engine::{GEOMETRY3D_INSTANCE_BYTES, Geometry3D, Geometry3DBillboard, Geometry3DBlend, Transform3DData, WorldSnapshot};
use unone_shader::Draw;

use super::{
    R, Stats,
    programs::{Blend, Look, Programs, Retained, Shape, cutoff},
    scene2d::{Frame, Item, Kind, Order},
    textures::Sampling,
};

struct Mesh {
    revision: u64,
    vertices: Retained,
    indices: Retained,
    index_count: u32,
    copies: Retained,
    copy_count: u32,
    placed: Placed,
    /// The middle of the mesh's own vertices, and of all its copies' middles.
    middle: [f32; 3],
    center: [f32; 3],
    /// When this mesh was made, among meshes and effects.
    born: u64,
}

/// What the copies buffer holds.
#[derive(PartialEq)]
enum Placed {
    Nothing,
    Packed(u64),
    Listed(Vec<f32>),
}

#[derive(Default)]
pub(super) struct Meshes2d {
    meshes: BTreeMap<String, Mesh>,
}

/// One mesh of this frame.
pub(super) struct MeshDraw {
    id: String,
    pipeline: Arc<wgpu::RenderPipeline>,
    picture: Arc<wgpu::BindGroup>,
    /// What the material's samplers read.
    samplers: Option<Arc<wgpu::BindGroup>>,
    block: u32,
}

pub(super) fn ensure_supported(s: &WorldSnapshot) -> R<()> {
    match s.geometry3d.iter().find(|(_, mesh)| mesh.material.billboard == Geometry3DBillboard::Screen) {
        Some((id, _)) => {
            Err(format!("HOST_GEOMETRY3D_UNSUPPORTED: mesh '{id}' is a screen billboard, which native players do not draw yet; export Web"))
        }
        None => Ok(()),
    }
}

impl Meshes2d {
    /// Upload what changed and add each visible mesh to the frame.
    pub(super) fn prepare(&mut self, s: &WorldSnapshot, frame: &mut Frame<'_>) -> R<()> {
        self.meshes.retain(|id, _| s.geometry3d.contains_key(id));
        let shader = |mesh: &Geometry3D| s.shader_materials.get(mesh.material.shader.as_deref()?);
        let wanted: Vec<_> = s.geometry3d.values().map(|mesh| (look(mesh), shader(mesh))).collect();
        frame.programs.build_ahead(frame.gpu, &wanted)?;
        for (id, source) in &s.geometry3d {
            let mesh = self.meshes.entry(id.clone()).or_insert_with(|| Mesh::new(frame.born()));
            let m = &source.material;
            let material = m.shader.as_deref().map(|id| s.shader_materials.get(id).ok_or_else(|| format!("SHADER_MATERIAL_UNKNOWN: {id}")));
            let material = material.transpose()?;
            // Built before its first copy is seen, so that the first shot of a game does not wait for its program.
            let pipeline = frame.programs.pipeline(frame.gpu, &look(source), material)?;
            if !source.visible {
                continue;
            }
            mesh.sync(source, frame);
            if mesh.copy_count == 0 {
                continue;
            }
            let picture = frame.textures.sampled(frame.gpu, source.texture.as_deref(), Sampling { filter: m.filter, address: m.address });
            let samplers = match material.filter(|material| !material.samplers.is_empty()) {
                Some(material) => Some(frame.textures.material_group(frame.gpu, material)?),
                None => None,
            };
            let draw = Draw { alpha_cutoff: cutoff(m.blend, m.alpha_cutoff), ..Default::default() };
            // What is farther from the camera comes first; the 2D camera looks down from above.
            let height = frame.view.map_or(mesh.center[2], |view| -view.depth(mesh.center));
            let draw = MeshDraw {
                id: id.clone(),
                pipeline,
                picture: picture.ok_or_else(|| format!("NATIVE_GEOMETRY3D_TEXTURE_MISSING: mesh '{id}'"))?,
                samplers,
                block: frame.programs.block(draw, material, |_| None),
            };
            frame.items.push(Item { order: Order::new(m.blend, m.order, height, mesh.born), kind: Kind::Mesh(draw) });
        }
        Ok(())
    }

    pub(super) fn draw(&self, pass: &mut wgpu::RenderPass<'_>, draw: &MeshDraw, programs: &Programs, in_3d: bool, stats: &mut Stats) {
        let mesh = &self.meshes[&draw.id];
        pass.set_pipeline(&draw.pipeline);
        programs.bind(pass, draw.block, in_3d);
        pass.set_bind_group(2, &*draw.picture, &[]);
        if let Some(samplers) = &draw.samplers {
            pass.set_bind_group(3, &**samplers, &[]);
        }
        pass.set_vertex_buffer(0, mesh.vertices.get().slice(..));
        pass.set_vertex_buffer(1, mesh.copies.get().slice(..));
        pass.set_index_buffer(mesh.indices.get().slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..mesh.index_count, 0, 0..mesh.copy_count);
        stats.draws += 1;
        stats.submitted += u64::from(mesh.copy_count);
        stats.triangles += u64::from(mesh.index_count / 3) * u64::from(mesh.copy_count);
    }
}

impl Mesh {
    fn new(born: u64) -> Self {
        Self {
            revision: u64::MAX,
            vertices: Retained::default(),
            indices: Retained::default(),
            index_count: 0,
            copies: Retained::default(),
            copy_count: 0,
            placed: Placed::Nothing,
            middle: [0.; 3],
            center: [0.; 3],
            born,
        }
    }

    fn sync(&mut self, source: &Geometry3D, frame: &mut Frame<'_>) {
        let changed = self.revision != source.revision;
        if changed {
            self.vertices.write(frame.gpu, wgpu::BufferUsages::VERTEX, &source.vertices, frame.stats);
            self.indices.write(frame.gpu, wgpu::BufferUsages::INDEX, &source.indices, frame.stats);
            self.index_count = source.index_count() as u32;
            self.middle = middle(&source.vertices, source.vertices.len() / source.vertex_count().max(1));
            self.revision = source.revision;
        }
        let placed = match &source.instances {
            Some(packed) => Placed::Packed(packed.revision),
            None => Placed::Listed(copies(&source.transforms, &source.colors)),
        };
        let moved = placed != self.placed;
        if !moved && !changed {
            return;
        }
        let bytes: &[u8] = match (&source.instances, &placed) {
            (Some(packed), _) => &packed.bytes,
            (None, Placed::Listed(floats)) => bytemuck::cast_slice(floats),
            _ => &[],
        };
        if moved {
            self.copies.write(frame.gpu, wgpu::BufferUsages::VERTEX, bytes, frame.stats);
            self.copy_count = (bytes.len() / GEOMETRY3D_INSTANCE_BYTES) as u32;
        }
        self.center = center(bytes, self.middle);
        self.placed = placed;
    }
}

fn look(mesh: &Geometry3D) -> Look {
    let m = &mesh.material;
    Look { shape: Shape::Mesh, material: m.shader.clone(), blend: Blend::of(m.blend), double_sided: m.double_sided, depth: true }
}

fn float(bytes: &[u8], at: usize) -> f32 {
    f32::from_le_bytes(bytes[at * 4..at * 4 + 4].try_into().expect("four bytes"))
}

/// The middle of the box around a mesh's vertices.
fn middle(vertices: &[u8], stride: usize) -> [f32; 3] {
    let mut low = [f32::MAX; 3];
    let mut high = [f32::MIN; 3];
    for vertex in vertices.chunks_exact(stride.max(1)) {
        for axis in 0..3 {
            low[axis] = low[axis].min(float(vertex, axis));
            high[axis] = high[axis].max(float(vertex, axis));
        }
    }
    if low[0] > high[0] { [0.; 3] } else { std::array::from_fn(|axis| (low[axis] + high[axis]) * 0.5) }
}

/// The middle of the box around the copies' middles: what equal orders are sorted by.
fn center(copies: &[u8], middle: [f32; 3]) -> [f32; 3] {
    let mut low = [f32::MAX; 3];
    let mut high = [f32::MIN; 3];
    for copy in copies.chunks_exact(GEOMETRY3D_INSTANCE_BYTES) {
        for axis in 0..3 {
            let at = (0..3).map(|n| middle[n] * float(copy, 3 * n + axis)).sum::<f32>() + float(copy, 9 + axis);
            low[axis] = low[axis].min(at);
            high[axis] = high[axis].max(at);
        }
    }
    if low[0] > high[0] { [0.; 3] } else { std::array::from_fn(|axis| (low[axis] + high[axis]) * 0.5) }
}

/// Transforms as `setInstances` packs its copies: three axes, place, tint and opacity. The rotation is three.js's
/// Euler XYZ.
fn copies(transforms: &[Transform3DData], colors: &[[f32; 4]]) -> Vec<f32> {
    let mut out = Vec::with_capacity(transforms.len() * 16);
    for (i, t) in transforms.iter().enumerate() {
        let ((sx, cx), (sy, cy), (sz, cz)) = (t.rotation.x.sin_cos(), t.rotation.y.sin_cos(), t.rotation.z.sin_cos());
        let axes = [
            ([cy * cz, cx * sz + sx * sy * cz, sx * sz - cx * sy * cz], t.scale.x),
            ([-cy * sz, cx * cz - sx * sy * sz, sx * cz + cx * sy * sz], t.scale.y),
            ([sy, -sx * cy, cx * cy], t.scale.z),
        ];
        out.extend(axes.iter().flat_map(|(axis, scale)| axis.map(|v| (v * scale) as f32)));
        out.extend([t.position.x as f32, t.position.y as f32, t.position.z as f32]);
        out.extend(colors.get(i).copied().unwrap_or([1.; 4]));
    }
    out
}

impl Order {
    /// Solid meshes come first and rely on depth.
    pub(super) fn new(blend: Geometry3DBlend, order: i32, height: f32, born: u64) -> Self {
        let solid = Blend::of(blend) == Blend::Replace;
        Self { over: !solid, order: if solid { 0 } else { order }, height, born }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use unone_engine::Vec3;

    fn at(rotation: [f64; 3]) -> Transform3DData {
        let v = |[x, y, z]: [f64; 3]| Vec3 { x, y, z };
        Transform3DData { position: v([1., 2., 3.]), rotation: v(rotation), scale: v([2., 3., 4.]) }
    }

    #[test]
    fn a_transform_packs_to_its_axes_place_and_tint() {
        let quarter = std::f64::consts::FRAC_PI_2;
        let turned = copies(&[at([0., 0., quarter]), at([0.; 3])], &[[0.5, 1., 1., 0.25]]);
        let near = |a: &[f32], b: [f32; 3]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-6);
        assert!(near(&turned[0..3], [0., 2., 0.]) && near(&turned[3..6], [-3., 0., 0.]) && near(&turned[6..9], [0., 0., 4.]));
        assert_eq!(turned[9..16], [1., 2., 3., 0.5, 1., 1., 0.25]);
        assert_eq!(turned[28..32], [1.; 4], "a copy without a tint is white and opaque");
        assert!(near(&copies(&[at([0., quarter, 0.])], &[])[0..3], [0., 0., -2.]));
    }

    #[test]
    fn equal_orders_sort_by_the_middle_of_all_copies() {
        let mut vertices = Vec::new();
        for z in [0f32, 2.] {
            let vertex: Vec<f32> = [5., 6., z].into_iter().chain([0.; 6]).collect();
            vertices.extend(vertex.iter().flat_map(|v| v.to_le_bytes()));
        }
        assert_eq!(middle(&vertices, 36), [5., 6., 1.]);
        let copies = copies(&[at([0.; 3])], &[]);
        let near = center(bytemuck::cast_slice(&copies), [5., 6., 1.]).iter().zip([11., 20., 7.]).all(|(a, b)| (a - b).abs() < 1e-5);
        assert!(near);
    }
}
