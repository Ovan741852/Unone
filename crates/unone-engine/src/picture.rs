//! What one frame draws, first to last. The one answer every player follows: the native player walks the list as it
//! draws, and the web runtime publishes it beside the world. A player only turns it into pixels, and leaves an item out
//! until all its pictures are there. Presentation only: never in the world, a save or the digest.
//!
//! - Every visible item is listed; no item, no drawing. A mesh out of sight keeps its item: `crate::sight` tells its
//!   copies.
//! - The world's own meshes and what is solid come first, and depth decides among them; a solid mesh whose material reads
//!   the picture (`crate::ScenePicture`) comes after the others. Then `order` decides, a sprite's
//!   being its layer; then what is farther from the camera comes first, and the 2D camera looks down along z, where a
//!   layer of sprites is at a thousandth of its number; then what was there first.
//! - Particles under the 2D camera come after everything of the highest order their height reaches, with 3D cameras
//!   before the blended items of order 0 and up. Light comes last among them.
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Weak},
};

use crate::{
    GEOMETRY3D_INSTANCE_BYTES, Geometry3D, Geometry3DBlend, ParticleLayer, ParticleSnapshot, ShaderMaterialDefinition, WorldSnapshot,
    batch::Placed,
    fx::layout::{SHAPE_QUAD, SHAPE_RIBBON},
    sight::{Ball, View, float, packed},
};

/// The items of one frame in drawing order, solid ones nearest first.
#[derive(Debug, Default, PartialEq)]
pub struct Picture {
    pub items: Vec<Item>,
    /// The orders a height can reach, lowest first, 0 among them; None with a 3D camera.
    orders: Option<Vec<i32>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub what: What,
    /// It hides what is behind it.
    pub solid: bool,
    /// A number to sort blended items by. That of sprites is exactly their layer: games look for it.
    pub place: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum What {
    /// Mesh entities, `instances3d` and heightfields.
    World,
    /// A runtime mesh by its id.
    Mesh(Arc<str>),
    /// A part of a timed effect by its number in the table (fx/layout.rs).
    Effect(u32),
    /// The sprites of one layer.
    Sprites(i32),
    /// Those of one order (None with a 3D camera).
    Particles { layer: Option<i32>, additive: bool },
}

/// The name a page knows an item by.
impl std::fmt::Display for What {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::World => f.write_str("world"),
            Self::Mesh(id) => write!(f, "mesh:{id}"),
            Self::Effect(part) => write!(f, "fx:{part}"),
            Self::Sprites(layer) => write!(f, "sprites:{layer}"),
            Self::Particles { layer, additive } => {
                f.write_str("particles:")?;
                layer.iter().try_for_each(|layer| write!(f, "{layer}"))?;
                f.write_str(if *additive { ":a" } else { ":n" })
            }
        }
    }
}

/// Remembers what was there first, and the middles of meshes that did not change.
#[derive(Default)]
pub struct Painter {
    /// By id, as the world lists them.
    meshes: Vec<(Arc<str>, Known)>,
    /// The table of effects its parts were numbered for, and the number before the first of them.
    effects: Option<(u64, u64)>,
    born: u64,
}

struct Known {
    born: u64,
    /// The mesh and the copies its middle was found for.
    middle: Option<(u64, Placed, [f32; 3])>,
    /// The middle of its vertices, so many bytes each. A mesh that moves or changes its material keeps them, and there may be many.
    shape: Option<(Weak<[u8]>, usize, [f32; 3])>,
}

/// An item before it has its place.
struct Draft {
    what: What,
    solid: bool,
    order: i32,
    /// Higher is nearer to the camera.
    height: f32,
    born: u64,
}

impl Draft {
    fn new(what: What, blend: Geometry3DBlend, order: i32, height: f32, born: u64) -> Self {
        let solid = matches!(blend, Geometry3DBlend::Opaque | Geometry3DBlend::Cutout);
        Self { what, solid, order: if solid { 0 } else { order }, height, born }
    }

    /// What it reads of the picture has to be there: a solid item that reads it is the last of its kind.
    fn reading(self, reads: bool) -> Self {
        Self { order: if self.solid { reads.into() } else { self.order }, ..self }
    }

    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        // Solid items the other way round, so that the depth they write saves work.
        let height = if self.solid { other.height.total_cmp(&self.height) } else { self.height.total_cmp(&other.height) };
        other.solid.cmp(&self.solid).then(self.order.cmp(&other.order)).then(height).then(self.born.cmp(&other.born))
    }
}

impl Picture {
    /// The order of the item this height is part of: the highest one it reaches, z 0.4 being order 400, or one below
    /// them all. None with a 3D camera.
    pub fn layer_at(&self, z: f64) -> Option<i32> {
        let orders = self.orders.as_ref()?;
        let reached = orders.partition_point(|order| f64::from(*order) <= z * 1000. + 1e-6);
        Some(if reached > 0 { orders[reached - 1] } else { orders[0].saturating_sub(1) })
    }
}

impl Painter {
    /// `meshes` are those that are drawn (`crate::batch::Batches::drawn`).
    pub fn picture(&mut self, world: &WorldSnapshot, meshes: &BTreeMap<String, Geometry3D>) -> Picture {
        // The shape of the picture changes no depth.
        let view = world.camera3d.as_ref().map(|camera| View::new(camera, 1.));
        let height = |middle: [f32; 3]| view.map_or(middle[2], |view| -view.depth(middle));
        let sprites = |layer: i32| Draft {
            what: What::Sprites(layer),
            solid: false,
            order: layer,
            height: height([0., 0., layer as f32 / 1000.]),
            born: 0,
        };
        let mut drafts: Vec<Draft> = sprite_layers(world).into_iter().map(sprites).collect();
        let mut picture = Picture::default();
        if world.projected_world_visible {
            drafts.push(Draft { what: What::World, solid: true, order: 0, height: f32::INFINITY, born: 0 });
            self.effects(world, height, &mut drafts);
            self.meshes(meshes, &world.shader_materials, height, &mut drafts);
            if view.is_none() {
                let orders: BTreeSet<i32> = drafts.iter().filter(|draft| !draft.solid).map(|draft| draft.order).chain([0]).collect();
                picture.orders = Some(orders.into_iter().collect());
            }
            particles(&world.particles, &picture, &mut drafts);
        }
        drafts.sort_unstable_by(Draft::cmp);
        picture.items = placed(drafts);
        picture
    }

    fn effects(&mut self, world: &WorldSnapshot, height: impl Fn([f32; 3]) -> f32, drafts: &mut Vec<Draft>) {
        let Some(bytes) = world.fx_draw.as_ref().map(|draw| &draw.bytes) else { return };
        if self.effects.is_none_or(|(revision, _)| revision != bytes.program_revision) {
            self.effects = Some((bytes.program_revision, self.born));
            self.born += float(&bytes.texels, 1) as u64;
        }
        let before = self.effects.map_or(0, |(_, before)| before);
        // The table has the parts in the same order.
        let kinds = world.fx_kinds.values().enumerate();
        let parts = kinds.flat_map(|(kind, declared)| declared.parts.values().map(move |part| (kind, part)));
        for (number, (kind, part)) in parts.enumerate() {
            if float(&bytes.members, 2 * kind + 1) > 0. {
                let header = float(&bytes.texels, 4 + 4 * number) as usize * 4;
                let middle = corners_middle([0, 1, 2].map(|n| float(&bytes.texels, header + n)));
                let (blend, order, born) = (part.material.blend, part.material.order, before + 1 + number as u64);
                drafts.push(Draft::new(What::Effect(number as u32), blend, order, height(middle), born));
            }
        }
    }

    fn meshes(
        &mut self,
        meshes: &BTreeMap<String, Geometry3D>,
        materials: &BTreeMap<String, ShaderMaterialDefinition>,
        height: impl Fn([f32; 3]) -> f32,
        drafts: &mut Vec<Draft>,
    ) {
        // Both are in the order of their ids.
        let mut known = std::mem::take(&mut self.meshes).into_iter().peekable();
        for (id, mesh) in meshes {
            while known.next_if(|(old, _)| **old < **id).is_some() {}
            let (id, mut entry) = known.next_if(|(old, _)| **old == **id).unwrap_or_else(|| {
                self.born += 1;
                (id.as_str().into(), Known { born: self.born, middle: None, shape: None })
            });
            if mesh.visible && mesh.copy_count() > 0 {
                let (blend, order) = (mesh.material.blend, mesh.material.order);
                let reads =
                    mesh.material.shader.as_ref().and_then(|shader| materials.get(shader)).is_some_and(|shader| shader.reads_scene());
                drafts.push(Draft::new(What::Mesh(id.clone()), blend, order, height(entry.middle(mesh)), entry.born).reading(reads));
            }
            self.meshes.push((id, entry));
        }
    }
}

impl Known {
    fn middle(&mut self, mesh: &Geometry3D) -> [f32; 3] {
        match &self.middle {
            Some((revision, placed, middle)) if *revision == mesh.revision && placed.is(mesh) => *middle,
            _ => {
                let middle = copies_middle(&packed(mesh), self.shape_middle(mesh));
                self.middle = Some((mesh.revision, Placed::of(mesh), middle));
                middle
            }
        }
    }

    fn shape_middle(&mut self, mesh: &Geometry3D) -> [f32; 3] {
        let stride = mesh.vertex_bytes();
        match &self.shape {
            Some((vertices, bytes, middle)) if *bytes == stride && std::ptr::eq(vertices.as_ptr(), Arc::as_ptr(&mesh.vertices)) => *middle,
            _ => {
                let middle = Ball::around(&mesh.vertices, stride).center;
                self.shape = Some((Arc::downgrade(&mesh.vertices), stride, middle));
                middle
            }
        }
    }
}

/// The layers with visible sprites.
fn sprite_layers(world: &WorldSnapshot) -> BTreeSet<i32> {
    let (mut layers, mut last) = (BTreeSet::new(), None);
    for sprite in world.entities.values().filter_map(|entity| entity.sprite.as_ref()).filter(|sprite| sprite.visible) {
        // A crowd in one layer costs a comparison each.
        if last != Some(sprite.layer) {
            last = Some(sprite.layer);
            layers.insert(sprite.layer);
        }
    }
    layers
}

fn particles(samples: &[ParticleSnapshot], picture: &Picture, drafts: &mut Vec<Draft>) {
    let (mut runs, mut last) = (BTreeSet::new(), None);
    for particle in samples.iter().filter(|particle| particle.layer == ParticleLayer::World) {
        let run = (picture.layer_at(particle.position.z), particle.additive);
        if last != Some(run) {
            last = Some(run);
            runs.insert(run);
        }
    }
    drafts.extend(runs.into_iter().map(|(layer, additive)| Draft {
        what: What::Particles { layer, additive },
        solid: false,
        order: layer.unwrap_or(0),
        // After all of its order, or before.
        height: if layer.is_some() { f32::INFINITY } else { f32::NEG_INFINITY },
        born: additive.into(),
    }));
}

/// Gives sorted items their places: those of one order stand less than half a number from it, and its sprites on it.
fn placed(drafts: Vec<Draft>) -> Vec<Item> {
    let mut places = Vec::with_capacity(drafts.len());
    for group in drafts.chunk_by(|a, b| (a.solid, a.order) == (b.solid, b.order)) {
        let sprites = group.iter().position(|draft| matches!(draft.what, What::Sprites(_))).unwrap_or(0);
        // A power of two, so that most places stay when the group grows.
        let step = if group[0].solid { 0. } else { 0.5 / group.len().next_power_of_two() as f64 };
        places.extend((0..group.len()).map(|index| f64::from(group[0].order) + (index as f64 - sprites as f64) * step));
    }
    drafts.into_iter().zip(places).map(|(draft, place)| Item { what: draft.what, solid: draft.solid, place }).collect()
}

/// The middle of the box around the copies' middles; `middle` is that of the mesh itself.
fn copies_middle(copies: &[u8], middle: [f32; 3]) -> [f32; 3] {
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

/// The middle of a part's corner numbers (instance, a, b), which stands for its place: where its pieces are only the
/// graphics card finds out.
fn corners_middle([shape, count, resolution]: [f32; 3]) -> [f32; 3] {
    let last = match f64::from(shape) {
        SHAPE_QUAD => 1.,
        SHAPE_RIBBON => resolution - 1.,
        _ => resolution,
    };
    [(count - 1.) * 0.5, last * 0.5, 0.5]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Geometry3DContent, Transform3DData, Vec3, world::World};
    use serde_json::{Value, json};

    fn scenes() -> Value {
        serde_json::from_str(include_str!("../../../tests/fixtures/picture-list.json")).unwrap()
    }

    /// The part of a page's world a scene tells, as the core has it; its meshes only if the frame before had them or
    /// `whole`.
    fn world(scene: &Value, whole: bool) -> WorldSnapshot {
        let told = &scene["world"];
        let table = |name: &str| told[name].as_object().cloned().unwrap_or_default();
        let mut world = World::default();
        let entities: Vec<_> = table("entities")
            .into_iter()
            .map(|(id, mut entity)| {
                entity["id"] = json!(id);
                entity
            })
            .collect();
        world.load_scene_data(serde_json::from_value(json!({"entities": entities})).unwrap()).unwrap();
        for (id, material) in table("shader_materials") {
            world.shader_materials.declare(&id, serde_json::from_value(material).unwrap());
        }
        world.fx.set_kinds(serde_json::from_value(Value::Object(table("fx_kinds"))).unwrap(), &BTreeMap::new());
        for kind in scene["live"].as_array().into_iter().flatten() {
            world.fx.emit(kind.as_str().unwrap(), &crate::fx::FxInputs { at: Some(Vec3::default()), ..Default::default() }).unwrap();
        }
        // A triangle around its own origin.
        let vertices: Vec<u8> = [[-1f32, -1.], [1., -1.], [0., 1.]]
            .iter()
            .flat_map(|[x, y]| [*x, *y, 0., 0., 0., 1., 1., 1., 1.])
            .flat_map(f32::to_le_bytes)
            .collect();
        let indices: Vec<u8> = (0..3u32).flat_map(u32::to_le_bytes).collect();
        let before = scene["there_before"].as_array();
        for (id, mesh) in table("geometry3d").into_iter().filter(|(id, _)| whole || before.is_some_and(|ids| ids.contains(&json!(id)))) {
            let material = serde_json::from_value(mesh["material"].clone()).unwrap();
            let (vertices, indices) = (vertices.clone(), indices.clone());
            let content =
                Geometry3DContent { texture: None, material, transform: Transform3DData::default(), visible: true, vertices, indices };
            world.set_mesh(id.clone(), content).unwrap();
            let placement = &told["geometry3d_placements"][&id];
            if let Some(transforms) = placement.get("transforms") {
                world.meshes.set_transforms(&id, serde_json::from_value(transforms.clone()).unwrap(), Vec::new()).unwrap();
            }
            world.meshes.set_visible(&id, placement["visible"] != json!(false)).unwrap();
        }
        let mut snapshot = world.snapshot();
        snapshot.projected_world_visible = told["projected_world_visible"] != json!(false);
        snapshot.camera3d = serde_json::from_value(told["camera3d"].clone()).unwrap();
        snapshot.particles = told["particles"].as_array().into_iter().flatten().map(particle).collect();
        snapshot
    }

    fn particle(told: &Value) -> ParticleSnapshot {
        ParticleSnapshot {
            id: "play/spark/0".into(),
            instance: "play".into(),
            emitter: "spark".into(),
            position: serde_json::from_value(told["position"].clone()).unwrap(),
            size: 1.,
            color: [1.; 4],
            rotation: 0.,
            sprite_shape: Default::default(),
            texture: None,
            uv: None,
            uv_next: None,
            frame_blend: 0.,
            erosion: None,
            additive: told["additive"] == json!(true),
            layer: ParticleLayer::World,
        }
    }

    #[test]
    fn every_scene_is_painted_in_its_order() {
        for scene in scenes()["scenes"].as_array().unwrap() {
            let mut painter = Painter::default();
            let first = world(scene, false);
            painter.picture(&first, &first.geometry3d);
            let now = world(scene, true);
            let picture = painter.picture(&now, &now.geometry3d);
            let items = picture.items.iter().map(|item| (item.what.to_string(), (!item.solid).then_some(item.place)));
            let told = scene["items"].as_array().unwrap().iter();
            let told = told.map(|item| (item[0].as_str().unwrap().to_owned(), item.get(1).and_then(Value::as_f64)));
            assert_eq!(items.collect::<Vec<_>>(), told.collect::<Vec<_>>(), "{}", scene["name"]);
            for particle in now.particles.iter().filter(|_| now.projected_world_visible) {
                let what = What::Particles { layer: picture.layer_at(particle.position.z), additive: particle.additive };
                assert!(picture.items.iter().any(|item| item.what == what), "{}: {what}", scene["name"]);
            }
            assert_eq!(painter.picture(&now, &now.geometry3d), picture, "nothing changed");
        }
    }

    #[test]
    fn a_2d_camera_shows_the_height_the_scenes_say() {
        for camera in scenes()["cameras"].as_array().unwrap() {
            let sees: crate::Camera2DData = serde_json::from_value(camera[0].clone()).unwrap();
            assert_eq!(Some(sees.visible_height()), camera[1].as_f64());
        }
    }

    fn copies(places: &[[f32; 3]]) -> Vec<u8> {
        let record = |p: &[f32; 3]| [2., 0., 0., 0., 3., 0., 0., 0., 4., p[0], p[1], p[2], 0.5, 1., 1., 0.25];
        places.iter().flat_map(record).flat_map(f32::to_le_bytes).collect()
    }

    #[test]
    fn equal_orders_sort_by_the_middle_of_all_copies() {
        let near = copies_middle(&copies(&[[1., 2., 3.]]), [5., 6., 1.]).iter().zip([11., 20., 7.]).all(|(a, b)| (a - b).abs() < 1e-5);
        assert!(near);
    }

    #[test]
    fn an_effects_middle_is_that_of_its_corner_numbers() {
        // As three.js centers their bounding sphere: two quads, a ribbon of five by eight stations, a ring and a disc.
        assert_eq!(corners_middle([0., 2., 0.]), [0.5, 0.5, 0.5]);
        assert_eq!(corners_middle([3., 5., 8.]), [2., 3.5, 0.5]);
        assert_eq!([1., 2.].map(|shape| corners_middle([shape, 1., 8.])), [[0., 4., 0.5]; 2]);
    }

    #[test]
    fn a_mesh_that_moves_or_changes_has_another_middle() {
        let scene = json!({"world": {"geometry3d": {"m": {"material": {}}}}});
        let mut mesh = world(&scene, true).geometry3d.remove("m").unwrap();
        let mut known = Known { born: 1, middle: None, shape: None };
        assert_eq!(known.middle(&mesh), [0.; 3]);
        mesh.transforms[0].position.x = 5.;
        assert_eq!(known.middle(&mesh), [5., 0., 0.]);
        mesh.vertices =
            mesh.vertices.chunks_exact(36).flat_map(|_| [7f32, 0., 0., 0., 0., 1., 1., 1., 1.]).flat_map(f32::to_le_bytes).collect();
        mesh.revision += 1;
        assert_eq!(known.middle(&mesh), [12., 0., 0.]);
    }
}
