//! Batches of runtime meshes (`api.geometry3d.setBatch`): those of one batch that look the same are drawn as one mesh, in
//! one draw. The world, and what a game observes, keep every mesh as it is; a player asks here what to draw in their
//! place. Presentation only, and nothing at all for a game that names no batch.
use crate::{
    GEOMETRY3D_INSTANCE_BYTES, Geometry3D, Geometry3DBounds, MAX_GEOMETRY3D_INDICES, MAX_GEOMETRY3D_VERTICES, ShaderMaterialDefinition,
    Transform3DData,
    sight::{Ball, float, packed},
};
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    sync::Arc,
};

/// A joined mesh is drawn under the id of its first member, with revisions the world never gives out.
const FIRST_REVISION: u64 = 1 << 48;

type Meshes = BTreeMap<String, Geometry3D>;
type Materials = BTreeMap<String, ShaderMaterialDefinition>;

/// The joined meshes one player draws, kept until a member changes.
#[derive(Default)]
pub struct Batches {
    /// By the id of their first member.
    joined: BTreeMap<String, Joined>,
    revisions: u64,
}

struct Joined {
    members: Vec<Member>,
    mesh: Geometry3D,
}

/// A member as it is in the joined mesh.
struct Member {
    id: String,
    revision: u64,
    placed: Placed,
    bounds: Option<Geometry3DBounds>,
    /// Its bytes among the joined vertices, copy after copy.
    vertices: Range<usize>,
}

/// Where a mesh's copies are.
pub(crate) enum Placed {
    Packed(u64),
    Listed(Vec<Transform3DData>, Vec<[f32; 4]>),
}

impl Batches {
    /// The meshes to draw: `meshes` itself without a batch, or else one mesh for the members of each batch that share a
    /// texture and a material. What is not joined stays: a batch's hidden meshes while it shows none, so that a player
    /// loads their pictures, and a mesh whose copies are too many for one mesh.
    pub fn drawn<'a>(&mut self, meshes: &'a Meshes, materials: &Materials) -> Cow<'a, Meshes> {
        let mut looks: BTreeMap<&str, Vec<Vec<(&str, &Geometry3D)>>> = BTreeMap::new();
        for (id, mesh) in meshes {
            let Some(batch) = &mesh.batch else { continue };
            let batch = looks.entry(batch).or_default();
            match batch.iter_mut().find(|members| same_look(members[0].1, mesh)) {
                Some(members) => members.push((id, mesh)),
                None => batch.push(vec![(id, mesh)]),
            }
        }
        if looks.is_empty() {
            self.joined.clear();
            return Cow::Borrowed(meshes);
        }
        let mut kept = std::mem::take(&mut self.joined);
        let mut replaced = BTreeSet::new();
        for members in looks.into_values().flatten() {
            for part in parts(&members) {
                let known = kept.remove(part[0].0);
                let joined = self.join(known, &part, materials);
                self.joined.insert(part[0].0.to_owned(), joined);
                replaced.extend(part.iter().map(|(id, _)| *id));
                replaced.extend(members.iter().filter(|(_, mesh)| !shows(mesh)).map(|(id, _)| *id));
            }
        }
        let alone = meshes.iter().filter(|(id, _)| !replaced.contains(id.as_str()));
        let joined = self.joined.iter().map(|(id, joined)| (id, &joined.mesh));
        Cow::Owned(alone.chain(joined).map(|(id, mesh)| (id.clone(), mesh.clone())).collect())
    }

    /// The members as one mesh. Of a mesh it had already, only the members that moved are written again.
    fn join(&mut self, known: Option<Joined>, members: &[(&str, &Geometry3D)], materials: &Materials) -> Joined {
        let Some(mut joined) = known.filter(|joined| joined.holds(members)) else {
            return self.build(members, materials);
        };
        let moved = |(member, (_, mesh)): &(&mut Member, &(&str, &Geometry3D))| !member.placed.is(mesh) || member.bounds != mesh.bounds;
        let mut moved = joined.members.iter_mut().zip(members).filter(moved).peekable();
        if moved.peek().is_some() {
            let mut vertices: Arc<[u8]> = Arc::from(&*joined.mesh.vertices);
            let bytes = Arc::get_mut(&mut vertices).expect("nobody else has it yet");
            for (member, (_, mesh)) in moved {
                place(mesh, &mut bytes[member.vertices.clone()]);
                (member.placed, member.bounds) = (Placed::of(mesh), mesh.bounds);
            }
            joined.mesh = self.mesh(members, materials, vertices, joined.mesh.indices);
        }
        joined
    }

    fn build(&mut self, members: &[(&str, &Geometry3D)], materials: &Materials) -> Joined {
        let (vertex_count, index_count) = members.iter().map(|(_, mesh)| size(mesh)).fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
        let stride = members[0].1.vertex_bytes();
        let mut vertices = vec![0; vertex_count * stride];
        let mut indices = Vec::with_capacity(index_count * 4);
        let mut held = Vec::with_capacity(members.len());
        let mut end = 0;
        for (id, mesh) in members {
            let start = end;
            for _ in 0..mesh.copy_count() {
                let first = (end / stride) as u32;
                let own = mesh.indices[..mesh.index_count() * 4].chunks_exact(4);
                indices.extend(own.flat_map(|index| (first + u32::from_le_bytes(index.try_into().expect("four bytes"))).to_le_bytes()));
                end += mesh.vertices.len();
            }
            place(mesh, &mut vertices[start..end]);
            held.push(Member {
                id: (*id).to_owned(),
                revision: mesh.revision,
                placed: Placed::of(mesh),
                bounds: mesh.bounds,
                vertices: start..end,
            });
        }
        Joined { members: held, mesh: self.mesh(members, materials, vertices.into(), indices.into()) }
    }

    fn mesh(&mut self, members: &[(&str, &Geometry3D)], materials: &Materials, vertices: Arc<[u8]>, indices: Arc<[u8]>) -> Geometry3D {
        self.revisions += 1;
        let look = members[0].1;
        let stage = look.material.shader.as_ref().and_then(|id| materials.get(id)).is_some_and(|material| material.vertex.is_some());
        look.joined(vertices, indices, stage.then(|| bounds(members)).flatten(), FIRST_REVISION + self.revisions)
    }
}

impl Joined {
    /// Whether these are its members, each with as many copies of the same mesh.
    fn holds(&self, members: &[(&str, &Geometry3D)]) -> bool {
        self.members.len() == members.len()
            && self.members.iter().zip(members).all(|(member, (id, mesh))| {
                member.id == *id && member.revision == mesh.revision && member.vertices.len() == mesh.vertices.len() * mesh.copy_count()
            })
    }
}

impl Placed {
    pub(crate) fn of(mesh: &Geometry3D) -> Self {
        match &mesh.instances {
            Some(copies) => Self::Packed(copies.revision),
            None => Self::Listed(mesh.transforms.clone(), mesh.colors.clone()),
        }
    }
    pub(crate) fn is(&self, mesh: &Geometry3D) -> bool {
        match (self, &mesh.instances) {
            (Self::Packed(revision), Some(copies)) => *revision == copies.revision,
            (Self::Listed(transforms, colors), None) => *transforms == mesh.transforms && *colors == mesh.colors,
            _ => false,
        }
    }
}

fn same_look(a: &Geometry3D, b: &Geometry3D) -> bool {
    a.texture == b.texture && a.material == b.material
}

fn shows(mesh: &Geometry3D) -> bool {
    mesh.visible && mesh.copy_count() > 0
}

/// Vertices and indices of all its copies.
fn size(mesh: &Geometry3D) -> (usize, usize) {
    (mesh.vertex_count() * mesh.copy_count(), mesh.index_count() * mesh.copy_count())
}

/// The members that show, in as many parts as one mesh's limits need. A part of one member is none: it is drawn as it is.
fn parts<'a>(members: &[(&'a str, &'a Geometry3D)]) -> Vec<Vec<(&'a str, &'a Geometry3D)>> {
    let fits = |(vertices, indices): (usize, usize)| vertices <= MAX_GEOMETRY3D_VERTICES && indices <= MAX_GEOMETRY3D_INDICES;
    let (mut parts, mut sum) = (vec![Vec::new()], (0, 0));
    for member in members.iter().filter(|(_, mesh)| shows(mesh) && fits(size(mesh))) {
        let more = size(member.1);
        sum = (sum.0 + more.0, sum.1 + more.1);
        if !fits(sum) {
            parts.push(Vec::new());
            sum = more;
        }
        parts.last_mut().expect("one at least").push(*member);
    }
    parts.retain(|part| part.len() > 1);
    parts
}

/// Writes a mesh's vertices once per copy, each where the copy's transform puts it and with its tint.
fn place(mesh: &Geometry3D, out: &mut [u8]) {
    let stride = mesh.vertex_bytes();
    for (copy, out) in packed(mesh).chunks_exact(GEOMETRY3D_INSTANCE_BYTES).zip(out.chunks_exact_mut(mesh.vertices.len())) {
        let copy: [f32; 16] = std::array::from_fn(|at| float(copy, at));
        let tint = Some(&copy[12..]).filter(|tint| tint.iter().any(|part| *part != 1.));
        out.copy_from_slice(&mesh.vertices);
        for vertex in out.chunks_exact_mut(stride) {
            let [x, y, z] = std::array::from_fn(|axis| float(vertex, axis));
            for axis in 0..3 {
                put(vertex, axis, copy[axis] * x + copy[3 + axis] * y + copy[6 + axis] * z + copy[9 + axis]);
            }
            for (part, tint) in tint.into_iter().flatten().enumerate() {
                put(vertex, COLOR + part, float(vertex, COLOR + part) * tint);
            }
        }
    }
}

/// Where a vertex's colour begins, in floats: after its position and uv.
const COLOR: usize = 5;

fn put(bytes: &mut [u8], at: usize, value: f32) {
    bytes[at * 4..at * 4 + 4].copy_from_slice(&value.to_le_bytes());
}

/// The ball around the box around every copy's ball, for a material whose vertex stage may move the vertices; None unless
/// the game has said of each member where it stays.
fn bounds(members: &[(&str, &Geometry3D)]) -> Option<Geometry3DBounds> {
    let (mut low, mut high) = ([f32::MAX; 3], [f32::MIN; 3]);
    for (_, mesh) in members {
        let ball = Ball::of(mesh, true, || Some(Ball::around(&mesh.vertices, mesh.vertex_bytes())))?;
        for copy in packed(mesh).chunks_exact(GEOMETRY3D_INSTANCE_BYTES) {
            let Ball { center, radius } = ball.placed(copy);
            for axis in 0..3 {
                low[axis] = low[axis].min(center[axis] - radius);
                high[axis] = high[axis].max(center[axis] + radius);
            }
        }
    }
    let radius = (0..3).map(|axis| (high[axis] - low[axis]).powi(2)).sum::<f32>().sqrt() * 0.5;
    Some(Geometry3DBounds::Ball { center: std::array::from_fn(|axis| (low[axis] + high[axis]) * 0.5), radius })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Geometry3DContent, Geometry3DMaterial, Vec3, world::World};

    /// A triangle of `COLOR` floats and four of colour a vertex, `lift` high.
    fn triangle(lift: f32) -> Geometry3DContent {
        let vertices = [[0., 0.], [1., 0.], [0., 1.]].map(|[x, y]| [x, y, lift, x, y, 1., 0.5, 1., 1.]);
        Geometry3DContent {
            texture: Some("texture://stone".into()),
            material: Geometry3DMaterial::default(),
            transform: Transform3DData::default(),
            visible: true,
            vertices: vertices.iter().flatten().flat_map(|n: &f32| n.to_le_bytes()).collect(),
            indices: [0u32, 1, 2].iter().flat_map(|n| n.to_le_bytes()).collect(),
        }
    }
    fn at(x: f64) -> Transform3DData {
        Transform3DData { position: Vec3 { x, y: 0., z: 0. }, ..Default::default() }
    }
    fn world(ids: &[&str]) -> World {
        let mut world = World::default();
        for (n, id) in ids.iter().enumerate() {
            world.set_geometry3d((*id).into(), triangle(n as f32)).unwrap();
            world.set_geometry3d_batch(id, Some("town".into())).unwrap();
        }
        world
    }
    fn drawn(batches: &mut Batches, world: &World) -> Meshes {
        batches.drawn(&world.geometry3d, &world.shader_materials).into_owned()
    }
    fn floats(mesh: &Geometry3D) -> Vec<[f32; 9]> {
        mesh.vertices.chunks_exact(36).map(|vertex| std::array::from_fn(|at| float(vertex, at))).collect()
    }
    fn ids(meshes: &Meshes) -> Vec<&str> {
        meshes.keys().map(String::as_str).collect()
    }

    #[test]
    fn members_of_one_look_become_one_mesh_with_every_copy_where_it_was() {
        let mut world = world(&["a", "b", "c", "other"]);
        world.set_geometry3d_batch("other", None).unwrap();
        world.set_geometry3d_transforms("a", vec![at(10.), at(20.)], vec![[1.; 4], [0.5, 1., 1., 0.25]]).unwrap();
        // x lands on -y twice as long, y on x: a turned, mirrored copy.
        let record = [0., -2., 0., 1., 0., 0., 0., 0., 1., 5., 6., 7., 1., 1., 1., 1f32];
        world.set_geometry3d_instances("b", record.iter().flat_map(|n| n.to_le_bytes()).collect()).unwrap();
        let mut leaf = triangle(9.);
        leaf.texture = Some("texture://leaf".into());
        world.set_geometry3d("c".into(), leaf).unwrap();
        world.set_geometry3d_batch("c", Some("town".into())).unwrap();

        let mut batches = Batches::default();
        let meshes = drawn(&mut batches, &world);
        assert_eq!(ids(&meshes), ["a", "c", "other"], "another picture is another draw");
        let joined = &meshes["a"];
        assert_eq!((joined.vertex_count(), joined.index_count(), joined.copy_count()), (9, 9, 1));
        assert_eq!(joined.transforms, [Transform3DData::default()]);
        assert_eq!(joined.batch.as_deref(), Some("town"));
        let vertices = floats(joined);
        assert_eq!(vertices[1], [11., 0., 0., 1., 0., 1., 0.5, 1., 1.]);
        assert_eq!(vertices[4], [21., 0., 0., 1., 0., 0.5, 0.5, 1., 0.25], "its tint is in the colour");
        assert_eq!(vertices[7][..3], [5., 4., 8.]);
        let indices: Vec<u32> = joined.indices.chunks_exact(4).map(|n| u32::from_le_bytes(n.try_into().unwrap())).collect();
        assert_eq!(indices, [0, 1, 2, 3, 4, 5, 6, 7, 8]);
        // The world is as it was.
        assert_eq!((world.geometry3d.len(), world.geometry3d["a"].vertex_count()), (4, 3));
    }

    #[test]
    fn without_a_batch_the_meshes_are_the_worlds_own() {
        let mut world = world(&["a", "b"]);
        let mut batches = Batches::default();
        assert!(matches!(batches.drawn(&world.geometry3d, &world.shader_materials), Cow::Owned(_)));
        world.set_geometry3d_batch("a", None).unwrap();
        assert_eq!(ids(&drawn(&mut batches, &world)), ["a", "b"], "one alone is drawn as it is");
        world.set_geometry3d("b".into(), triangle(1.)).unwrap();
        assert!(matches!(batches.drawn(&world.geometry3d, &world.shader_materials), Cow::Borrowed(_)), "set takes it out");
        assert!(batches.joined.is_empty());
    }

    #[test]
    fn only_a_change_gives_a_new_revision_and_only_what_moved_is_written_again() {
        let mut world = world(&["a", "b", "c"]);
        let mut batches = Batches::default();
        let first = drawn(&mut batches, &world);
        let again = drawn(&mut batches, &world);
        assert!(first["a"].revision > world.geometry3d["c"].revision);
        assert_eq!(first["a"].revision, again["a"].revision);
        assert!(Arc::ptr_eq(&first["a"].vertices, &again["a"].vertices));

        world.set_geometry3d_transform("b", at(4.)).unwrap();
        let moved = drawn(&mut batches, &world);
        assert!(moved["a"].revision > first["a"].revision);
        assert!(Arc::ptr_eq(&moved["a"].indices, &first["a"].indices), "the triangles are the same");
        assert_eq!(floats(&moved["a"])[4][0], 5.);
        // What was written in part is what is built from nothing.
        assert_eq!(moved["a"].vertices, drawn(&mut Batches::default(), &world)["a"].vertices);
        assert_eq!(floats(&first["a"])[4][0], 1., "a page may still be reading the bytes before");

        // Hidden, removed, given other vertices, drawn more often: another mesh each time.
        world.set_geometry3d_visible("b", false).unwrap();
        assert_eq!(drawn(&mut batches, &world)["a"].vertex_count(), 6);
        assert_eq!(ids(&drawn(&mut batches, &world)), ["a"], "a hidden member is not drawn beside it");
        world.set_geometry3d_transforms("c", vec![at(0.), at(1.)], Vec::new()).unwrap();
        assert_eq!(drawn(&mut batches, &world)["a"].vertex_count(), 9);
        world.remove_geometry3d("a").unwrap();
        world.set_geometry3d_visible("b", true).unwrap();
        assert_eq!(ids(&drawn(&mut batches, &world)), ["b"]);
        for id in ["b", "c"] {
            world.set_geometry3d_visible(id, false).unwrap();
        }
        assert_eq!(ids(&drawn(&mut batches, &world)), ["b", "c"], "hidden meshes bring their pictures while none shows");
    }

    #[test]
    fn a_batch_too_large_for_one_mesh_is_several() {
        let mut world = world(&["a", "b", "c", "d", "e"]);
        // 98304 vertices each: two to a mesh; and one that alone is too large.
        let record = [1., 0., 0., 0., 1., 0., 0., 0., 1., 0., 0., 0., 1., 1., 1., 1f32];
        let copies = |count: usize| record.iter().flat_map(|n| n.to_le_bytes()).collect::<Vec<u8>>().repeat(count);
        let mut dense = triangle(0.);
        dense.vertices = dense.vertices.repeat(8);
        for id in ["a", "b", "c", "d"] {
            world.set_geometry3d(id.into(), dense.clone()).unwrap();
            world.set_geometry3d_batch(id, Some("town".into())).unwrap();
            world.set_geometry3d_instances(id, copies(4096)).unwrap();
        }
        dense.vertices = dense.vertices.repeat(4);
        world.set_geometry3d("e".into(), dense).unwrap();
        world.set_geometry3d_batch("e", Some("town".into())).unwrap();
        world.set_geometry3d_instances("e", copies(4096)).unwrap();
        let meshes = drawn(&mut Batches::default(), &world);
        assert_eq!(ids(&meshes), ["a", "c", "e"]);
        assert_eq!((meshes["a"].vertex_count(), meshes["e"].copy_count()), (2 * 98304, 4096));
    }

    #[test]
    fn a_material_that_moves_vertices_has_bounds_once_all_members_have() {
        let mut world = World::default();
        let shader = serde_json::json!({"fragment": "", "vertex": "vec4 unoneVertex(vec3 position, mat4 model) { return unone_copy; }"});
        let counted: ShaderMaterialDefinition = serde_json::from_value(shader).unwrap();
        let wind = ShaderMaterialDefinition { vertex: Some("moves".into()), ..counted.clone() };
        world.shader_materials = BTreeMap::from([("counted".to_owned(), counted), ("wind".to_owned(), wind)]).into();
        for (id, x) in [("a", -5.), ("b", 5.)] {
            let mut content = triangle(0.);
            (content.material.shader, content.transform) = (Some("wind".into()), at(x));
            world.set_geometry3d(id.into(), content).unwrap();
            world.set_geometry3d_batch(id, Some("grove".into())).unwrap();
        }
        let ball = |radius| Some(Geometry3DBounds::Ball { center: [0.; 3], radius });
        let mut batches = Batches::default();
        world.set_geometry3d_bounds("a", ball(1.)).unwrap();
        assert_eq!(drawn(&mut batches, &world)["a"].bounds, None, "b may be anywhere");
        world.set_geometry3d_bounds("b", ball(1.)).unwrap();
        let Some(Geometry3DBounds::Ball { center, radius }) = drawn(&mut batches, &world)["a"].bounds else { panic!("a ball") };
        assert_eq!(center, [0.; 3]);
        assert!((radius - (36f32 + 1. + 1.).sqrt()).abs() < 1e-5, "{radius}");

        let mut content = triangle(0.);
        content.material.shader = Some("counted".into());
        world.set_geometry3d("a".into(), content).unwrap();
        assert!(world.set_geometry3d_batch("a", Some("grove".into())).unwrap_err().contains("mesh \"a\" cannot be batched"));
        assert!(world.set_geometry3d_batch("a", None).is_ok());
        assert!(world.set_geometry3d_batch("b", Some(String::new())).unwrap_err().contains("name"));
        assert!(world.set_geometry3d_batch("gone", None).unwrap_err().starts_with("GEOMETRY3D_MISSING"));
    }
}
