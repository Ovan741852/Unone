//! `api.geometry3d` meshes, seen by the 2D camera or the 3D one: buffers kept per mesh and written again only when it
//! changes.
use std::{collections::BTreeMap, ops::Range, sync::Arc};

use unone_engine::{
    GEOMETRY3D_INSTANCE_BYTES, Geometry3D, Geometry3DBillboard, Geometry3DBlend, Geometry3DLevel, ShaderMaterialDefinition, ShaderTextureSource, WorldSnapshot,
    batch::Batches,
    sight::{Ball, Shown, View, packed_copies, shown},
};
use unone_shader::Draw;

use super::{
    R, Stats,
    programs::{Blend, Look, Programs, Retained, Shape, Wanted, cutoff},
    scene2d::{Frame, Item, Kind, Order},
    textures::Sampling,
};

/// One copy in its vertex buffer: `GEOMETRY3D_INSTANCE_BYTES` of the engine's, with the copy's number after its place. A
/// buffer holds only the copies to draw, and a vertex stage may read a table by `unone_copy`.
pub(super) const COPY_BYTES: usize = GEOMETRY3D_INSTANCE_BYTES + 4;

struct Mesh {
    revision: u64,
    vertices: Retained,
    /// The full mesh's triangles, then those of its levels; and where each is.
    indices: Retained,
    index_ranges: Vec<Range<u32>>,
    placed: Placed,
    /// Around the mesh's own vertices; and the middle of all its copies' middles.
    vertices_ball: Ball,
    center: [f32; 3],
    /// The copies in the buffer: every one in full detail, or what the camera sees; and what that was found with. None
    /// once the copies or the mesh change.
    drawn: Option<Option<Shown>>,
    seen_by: Option<(View, Ball, bool)>,
    copies: Retained,
    /// When this mesh was made, among meshes and effects.
    born: u64,
}

/// Where the copies are.
#[derive(PartialEq)]
enum Placed {
    Nothing,
    Packed(u64, Arc<[u8]>),
    Listed(Vec<u8>),
}

impl Placed {
    fn copies(&self) -> &[u8] {
        match self {
            Self::Nothing => &[],
            Self::Packed(_, bytes) => bytes,
            Self::Listed(bytes) => bytes,
        }
    }
}

pub(super) struct Meshes2d {
    meshes: BTreeMap<String, Mesh>,
    batches: Batches,
    /// Whether small copies are drawn simpler, for the meshes that have levels.
    pub(super) levels: bool,
}

impl Default for Meshes2d {
    fn default() -> Self {
        Self { meshes: BTreeMap::new(), batches: Batches::default(), levels: true }
    }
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

/// The pictures a mesh is drawn with: its own and those of its material.
fn pictures<'a>(mesh: &'a Geometry3D, material: Option<&'a ShaderMaterialDefinition>) -> impl Iterator<Item = &'a str> {
    let samplers = material.into_iter().flat_map(|material| material.samplers.values());
    mesh.texture.as_deref().into_iter().chain(samplers.filter_map(|sampler| match &sampler.source {
        Some(ShaderTextureSource::Asset(id)) => Some(id.as_str()),
        _ => None,
    }))
}

/// Whether a mesh has anything to draw, in view or not.
fn has_copies(mesh: &Geometry3D) -> bool {
    mesh.visible && mesh.instances.as_ref().map_or(!mesh.transforms.is_empty(), |packed| packed.count > 0)
}

/// The programs these meshes are drawn with, seen or not.
pub(super) fn wanted<'a>(meshes: impl Iterator<Item = &'a Geometry3D>, s: &'a WorldSnapshot) -> Vec<Wanted<'a>> {
    let shader = |mesh: &Geometry3D| s.shader_materials.get(mesh.material.shader.as_deref()?);
    meshes.map(|mesh| Wanted { look: look(mesh), material: shader(mesh), seen: has_copies(mesh) }).collect()
}

impl Meshes2d {
    /// Upload what changed and add each visible mesh to the frame.
    pub(super) fn prepare(&mut self, s: &WorldSnapshot, frame: &mut Frame<'_>) -> R<()> {
        let detail = self.levels;
        let drawn = self.batches.drawn(&s.geometry3d, &s.shader_materials);
        self.meshes.retain(|id, _| drawn.contains_key(id));
        frame.programs.build_ahead(&wanted(drawn.values(), s))?;
        for (id, source) in &*drawn {
            let mesh = self.meshes.entry(id.clone()).or_insert_with(|| Mesh::new(frame.born()));
            let m = &source.material;
            let material = m.shader.as_deref().map(|id| s.shader_materials.get(id).ok_or_else(|| format!("SHADER_MATERIAL_UNKNOWN: {id}")));
            let material = material.transpose()?;
            // Its program is being built by now, so that the first shot of a game does not wait for it.
            if !source.visible {
                continue;
            }
            mesh.sync(source, frame);
            if !mesh.choose_copies(source, material, detail, frame) {
                continue;
            }
            // A picture the app is still downloading: the mesh appears with it.
            if pictures(source, material).any(|id| frame.textures.coming(id)) {
                continue;
            }
            let pipeline = frame.programs.pipeline(&look(source), material)?;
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
        for (level, copies) in mesh.copies_by_level() {
            let triangles = mesh.index_ranges[level].clone();
            let count = copies.len() as u64;
            stats.draws += 1;
            stats.submitted += count;
            stats.lod_counts[level] += count;
            stats.triangles += triangles.len() as u64 / 3 * count;
            pass.draw_indexed(triangles, 0, copies);
        }
    }

    /// What each visible mesh last drew, those with the most triangles first.
    pub(super) fn report(&self, s: &WorldSnapshot) -> serde_json::Value {
        let mut rows: Vec<_> = self.meshes.iter().filter(|(id, _)| s.geometry3d.get(*id).is_some_and(|mesh| mesh.visible)).map(|(id, mesh)| {
            let levels: Vec<_> = mesh.copies_by_level().map(|(level, copies)| (level, copies.len(), mesh.index_ranges[level].len() / 3)).collect();
            (levels.iter().map(|(_, copies, triangles)| copies * triangles).sum::<usize>(), id, levels)
        }).filter(|(triangles, ..)| *triangles > 0).collect();
        rows.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(b.1)));
        rows.iter().map(|(triangles, id, levels)| serde_json::json!({"id": id, "triangles": triangles, "levels": levels.iter()
            .map(|(level, copies, triangles)| serde_json::json!({"level": level, "copies": copies, "triangles": triangles})).collect::<Vec<_>>()})).collect()
    }
}

impl Mesh {
    fn new(born: u64) -> Self {
        Self {
            revision: u64::MAX,
            vertices: Retained::default(),
            indices: Retained::default(),
            index_ranges: Vec::new(),
            placed: Placed::Nothing,
            vertices_ball: Ball { center: [0.; 3], radius: 0. },
            center: [0.; 3],
            drawn: None,
            seen_by: None,
            copies: Retained::default(),
            born,
        }
    }

    fn sync(&mut self, source: &Geometry3D, frame: &mut Frame<'_>) {
        let changed = self.revision != source.revision;
        if changed {
            self.vertices.write(frame.gpu, wgpu::BufferUsages::VERTEX, &source.vertices, frame.stats);
            self.indices.write(frame.gpu, wgpu::BufferUsages::INDEX, &source.indices, frame.stats);
            self.index_ranges = source.index_ranges().collect();
            self.vertices_ball = Ball::around(&source.vertices, source.vertices.len() / source.vertex_count().max(1));
            self.revision = source.revision;
        }
        let placed = match &source.instances {
            Some(packed) => Placed::Packed(packed.revision, packed.bytes.clone()),
            None => Placed::Listed(packed_copies(&source.transforms, &source.colors)),
        };
        let same = match (&placed, &self.placed) {
            (Placed::Packed(now, _), Placed::Packed(then, _)) => now == then,
            (now, then) => now == then,
        };
        if !same || changed {
            self.placed = placed;
            self.center = center(self.placed.copies(), self.vertices_ball.center);
            (self.seen_by, self.drawn) = (None, self.drawn.take().filter(|_| same));
        }
    }

    /// Puts the copies to draw into their buffer: what the 3D camera sees, each in the detail its size needs; all of
    /// them in full without that camera, or while nobody knows where they stay. False when there are none.
    fn choose_copies(&mut self, source: &Geometry3D, material: Option<&ShaderMaterialDefinition>, detail: bool, frame: &mut Frame<'_>) -> bool {
        let stage = material.is_some_and(|material| material.vertex.is_some());
        let sight = frame.view.zip(Ball::of(source, stage, || Some(self.vertices_ball))).map(|(view, ball)| (view, ball, detail));
        if self.drawn.is_none() || sight != self.seen_by {
            let levels: &[Geometry3DLevel] = if detail { source.drawn_levels() } else { &[] };
            let found = sight.and_then(|(view, ball, _)| shown(self.placed.copies(), ball, &view, levels));
            if self.drawn.as_ref() != Some(&found) {
                let bytes = match &found {
                    Some(shown) => numbered(self.placed.copies(), shown.copies.iter().copied()),
                    None => numbered(self.placed.copies(), 0..(self.placed.copies().len() / GEOMETRY3D_INSTANCE_BYTES) as u16),
                };
                self.copies.write(frame.gpu, wgpu::BufferUsages::VERTEX, &bytes, frame.stats);
                self.drawn = Some(found);
            }
            self.seen_by = sight;
        }
        self.copies_by_level().next().is_some()
    }

    /// The levels with copies to draw, and where in the buffer those are.
    fn copies_by_level(&self) -> impl Iterator<Item = (usize, Range<u32>)> {
        let counts = match self.drawn.as_ref() {
            None => Vec::new(),
            Some(None) => vec![(self.placed.copies().len() / GEOMETRY3D_INSTANCE_BYTES) as u32],
            Some(Some(shown)) => shown.counts.clone(),
        };
        let mut end = 0;
        counts.into_iter().enumerate().filter_map(move |(level, count)| {
            end += count;
            (count > 0).then_some((level, end - count..end))
        })
    }
}

/// The records of `COPY_BYTES` of these packed copies, each with its number.
fn numbered(copies: &[u8], numbers: impl ExactSizeIterator<Item = u16>) -> Vec<u8> {
    let mut out = Vec::with_capacity(numbers.len() * COPY_BYTES);
    for number in numbers {
        let at = usize::from(number) * GEOMETRY3D_INSTANCE_BYTES;
        let (pose, colour) = copies[at..at + GEOMETRY3D_INSTANCE_BYTES].split_at(48);
        out.extend_from_slice(pose);
        out.extend_from_slice(&f32::from(number).to_le_bytes());
        out.extend_from_slice(colour);
    }
    out
}

fn look(mesh: &Geometry3D) -> Look {
    let m = &mesh.material;
    Look { shape: Shape::Mesh, material: m.shader.clone(), blend: Blend::of(m.blend), double_sided: m.double_sided, depth: true }
}

fn float(bytes: &[u8], at: usize) -> f32 {
    f32::from_le_bytes(bytes[at * 4..at * 4 + 4].try_into().expect("four bytes"))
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

impl Order {
    /// Solid meshes come first and rely on depth.
    pub(super) fn new(blend: Geometry3DBlend, order: i32, height: f32, born: u64) -> Self {
        let solid = Blend::of(blend).solid();
        Self { over: !solid, order: if solid { 0 } else { order }, height, born }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn copies(places: &[[f32; 3]]) -> Vec<u8> {
        let record = |p: &[f32; 3]| [2., 0., 0., 0., 3., 0., 0., 0., 4., p[0], p[1], p[2], 0.5, 1., 1., 0.25];
        places.iter().flat_map(record).flat_map(f32::to_le_bytes).collect()
    }

    #[test]
    fn a_drawn_copy_brings_its_number() {
        let records = numbered(&copies(&[[1., 2., 3.], [4., 5., 6.], [7., 8., 9.]]), [2, 0].into_iter());
        let floats: Vec<f32> = records.chunks_exact(4).map(|n| f32::from_le_bytes(n.try_into().unwrap())).collect();
        assert_eq!(records.len(), 2 * COPY_BYTES);
        assert_eq!(floats[..17], [2., 0., 0., 0., 3., 0., 0., 0., 4., 7., 8., 9., 2., 0.5, 1., 1., 0.25]);
        assert_eq!(floats[17 + 9..17 + 13], [1., 2., 3., 0.]);
    }

    #[test]
    fn each_level_draws_its_part_of_the_buffer() {
        let mut mesh = Mesh::new(1);
        assert_eq!(mesh.copies_by_level().count(), 0);
        mesh.placed = Placed::Listed(copies(&[[0.; 3]; 5]));
        mesh.drawn = Some(None);
        assert_eq!(mesh.copies_by_level().collect::<Vec<_>>(), [(0, 0..5)]);
        mesh.drawn = Some(Some(Shown { copies: vec![3, 0, 4], counts: vec![1, 0, 2] }));
        assert_eq!(mesh.copies_by_level().collect::<Vec<_>>(), [(0, 0..1), (2, 1..3)]);
    }

    #[test]
    fn equal_orders_sort_by_the_middle_of_all_copies() {
        let near = center(&copies(&[[1., 2., 3.]]), [5., 6., 1.]).iter().zip([11., 20., 7.]).all(|(a, b)| (a - b).abs() < 1e-5);
        assert!(near);
    }
}
