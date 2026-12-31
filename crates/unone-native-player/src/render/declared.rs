//! The programs a scene will need: what its materials say (docs/shader-materials.md, "How a material is drawn"), and a
//! guess for those that say nothing, so that they are built before anything is drawn with them.
use std::collections::{BTreeMap, VecDeque};

use unone_engine::{Geometry3DBlend, MeshLook, ShaderMaterialDefinition, Shared, WorldSnapshot};

use super::{
    programs::{Blend, Look, Shape, Wanted},
    scene2d::sprite_look,
};

/// A look of a mesh. Meshes always have a depth buffer.
pub(super) fn mesh_look(material: Option<&str>, MeshLook { blend, double_sided }: MeshLook) -> Look {
    Look { shape: Shape::Mesh, material: material.map(str::to_owned), blend: Blend::of(blend), double_sided, depth: true }
}

/// How a material that says nothing is guessed to be drawn, next first. What hides the picture behind it comes first: a
/// running game stands still for the ground and the people, and goes on without a flash until its program is there. A
/// driver takes a tenth of a second or more for a shader's first program and for another blend again, but hardly any
/// for the other sides.
const GUESSES: [MeshLook; 3] = [
    MeshLook { blend: Geometry3DBlend::Opaque, double_sided: true },
    MeshLook { blend: Geometry3DBlend::Opaque, double_sided: false },
    MeshLook { blend: Geometry3DBlend::Transparent, double_sided: true },
];

/// The materials of a scene, which tell what it will be drawn with, whatever it shows now.
pub(crate) struct Foreseen {
    materials: Shared<BTreeMap<String, ShaderMaterialDefinition>>,
    is_2d: bool,
    shaded: bool,
}

impl Foreseen {
    /// `shaded`: whether the scene has a mesh with a shader.
    pub(super) fn of(s: &WorldSnapshot, shaded: bool) -> Self {
        Self { materials: s.shader_materials.clone(), is_2d: s.camera3d.is_none(), shaded }
    }

    /// The programs in the order to build them.
    pub(super) fn wanted(&self) -> Vec<Wanted<'_>> {
        self.declared().into_iter().chain(self.guessed()).collect()
    }

    /// Every way the materials say they are drawn: those to prepare first, meshes without a shader, then the others.
    /// Nothing in a scene whose materials say nothing.
    fn declared(&self) -> Vec<Wanted<'_>> {
        if !self.materials.values().any(ShaderMaterialDefinition::says_how) {
            return Vec::new();
        }
        let of = |first: bool| {
            self.materials.iter().filter(move |(_, material)| material.prepare_first == first).flat_map(|(id, material)| {
                let meshes = material.mesh_looks().into_iter().map(|look| mesh_look(Some(id), look));
                let sprites = material.on_sprites.then(|| sprite_look(id, self.is_2d));
                meshes.chain(sprites).map(|look| Wanted { look, material: Some(material), seen: false }).collect::<Vec<_>>()
            })
        };
        let plain = MeshLook::all().map(|look| Wanted { look: mesh_look(None, look), material: None, seen: false });
        of(true).chain(plain).chain(of(false)).collect()
    }

    /// The likeliest ways of the materials that say nothing. Before a mesh has a shader only of those that no sprite can
    /// have, for a game may have shaders for sprites only.
    fn guessed(&self) -> impl Iterator<Item = Wanted<'_>> {
        let silent = || self.materials.iter().filter(|(_, material)| !material.says_how() && (self.shaded || material.mesh_only()));
        let guess = move |look| silent().map(move |(id, material)| Wanted { look: mesh_look(Some(id), look), material: Some(material), seen: false });
        GUESSES.into_iter().flat_map(guess)
    }
}

/// What is still to be built ahead of a scene, next first.
#[derive(Default)]
pub(super) struct Plan {
    /// Whether the sprites' programs are those of a 2D scene; None before there is a plan.
    is_2d: Option<bool>,
    /// Whether a mesh with a shader was seen.
    shaded: bool,
    looks: VecDeque<Look>,
}

impl Plan {
    /// Makes the plan, or makes it again for another kind of scene. `shaded`: whether the scene has a mesh with a shader.
    pub(super) fn follow(&mut self, s: &WorldSnapshot, shaded: bool) {
        let is_2d = Some(s.camera3d.is_none());
        if self.is_2d == is_2d && self.shaded >= shaded {
            return;
        }
        (self.is_2d, self.shaded) = (is_2d, self.shaded || shaded);
        self.looks = Foreseen::of(s, self.shaded).wanted().into_iter().map(|wanted| wanted.look).collect();
    }

    pub(super) fn next(&mut self) -> Option<Look> {
        self.looks.pop_front()
    }

    /// A material got other stages: what was built of it is worth nothing.
    pub(super) fn again(&mut self) {
        self.is_2d = None;
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use serde_json::json;

    pub(in crate::render) fn scene(materials: serde_json::Value) -> WorldSnapshot {
        let project = json!({
            "config": {"name": "declared", "entry_script": "main.luau"},
            "scene": {"shader_materials": materials},
            "script": "return {start = function() end, update = function() end}",
        });
        unone_engine::HostProject::parse(project.to_string().as_bytes()).unwrap().into_runtime(1).unwrap().observe()
    }
    fn names(plan: &mut Plan) -> Vec<String> {
        let shape = |look: &Look| if look.shape == Shape::Sprite { " sprite" } else { "" };
        let name = |look: Look| format!("{}{} {:?} {}", look.material.as_deref().unwrap_or("-"), shape(&look), look.blend, look.double_sided);
        std::iter::from_fn(|| plan.next()).map(name).collect()
    }
    fn material(how: serde_json::Value) -> serde_json::Value {
        let mut whole = json!({"fragment": "vec4 unoneShade(vec2 uv, vec4 color) { return color; }"});
        whole.as_object_mut().unwrap().extend(how.as_object().unwrap().clone());
        whole
    }

    #[test]
    fn what_a_scene_says_comes_first_and_the_silent_are_guessed_once_a_mesh_has_a_shader() {
        let s = scene(json!({
            "air": material(json!({"blend": "additive"})),
            "flash": material(json!({"on_sprites": true})),
            "mist": material(json!({})),
            "rain": material(json!({})),
            "wave": material(json!({"blend": "transparent", "double_sided": true, "also_drawn": [{"blend": "cutout"}], "prepare_first": true})),
        }));
        let mut plan = Plan::default();
        plan.follow(&s, false);
        let first = names(&mut plan);
        assert_eq!(first[..2], ["wave Over true", "wave Cutout true"]);
        assert!(first[2..10].iter().all(|name| name.starts_with("- ")), "{first:?}");
        assert_eq!(first[10..], ["air Add false", "flash sprite Over true"]);
        plan.follow(&s, false);
        assert!(names(&mut plan).is_empty(), "each once");
        plan.follow(&s, true);
        assert_eq!(names(&mut plan)[12..], ["mist Opaque true", "rain Opaque true", "mist Opaque false", "rain Opaque false", "mist Over true", "rain Over true"]);
    }

    #[test]
    fn what_no_sprite_can_have_is_guessed_before_a_mesh_is_seen() {
        let vertex = "vec3 unoneVertex(vec3 position, vec2 uv, float seconds) { return position; }";
        let s = scene(json!({"mist": material(json!({})), "wave": material(json!({"vertex": vertex}))}));
        let mut plan = Plan::default();
        plan.follow(&s, false);
        assert_eq!(names(&mut plan), ["wave Opaque true", "wave Opaque false", "wave Over true"]);
        plan.follow(&s, true);
        assert_eq!(names(&mut plan)[..2], ["mist Opaque true", "wave Opaque true"]);
    }
}
