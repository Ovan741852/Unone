//! The programs a scene says it will need (docs/shader-materials.md, "How a material is drawn"), so that they are built
//! before anything is drawn with them.
use std::collections::VecDeque;

use unone_engine::{Geometry3DBlend, MeshLook, ShaderMaterialDefinition, WorldSnapshot};

use super::{
    programs::{Blend, Look, Shape, Wanted},
    scene2d::sprite_look,
};

/// A look of a mesh. Meshes always have a depth buffer.
pub(super) fn mesh_look(material: Option<&str>, MeshLook { blend, double_sided }: MeshLook) -> Look {
    Look { shape: Shape::Mesh, material: material.map(str::to_owned), blend: Blend::of(blend), double_sided, depth: true }
}

/// Every way the scene's materials say they are drawn, in the order to build them: those to prepare first, meshes
/// without a shader, then the others. Nothing in a scene whose materials say nothing.
pub(super) fn declared(s: &WorldSnapshot) -> Vec<Wanted<'_>> {
    let materials = &s.shader_materials;
    if !materials.values().any(ShaderMaterialDefinition::says_how) {
        return Vec::new();
    }
    let is_2d = s.camera3d.is_none();
    let of = |first: bool| {
        materials.iter().filter(move |(_, material)| material.prepare_first == first).flat_map(move |(id, material)| {
            let meshes = material.mesh_looks().into_iter().map(|look| mesh_look(Some(id), look));
            let sprites = material.on_sprites.then(|| sprite_look(id, is_2d));
            meshes.chain(sprites).map(|look| Wanted { look, material: Some(material), seen: false }).collect::<Vec<_>>()
        })
    };
    let plain = MeshLook::all().map(|look| Wanted { look: mesh_look(None, look), material: None, seen: false });
    of(true).chain(plain).chain(of(false)).collect()
}

/// What is still to be built ahead of a scene, next first.
#[derive(Default)]
pub(super) struct Plan {
    /// Whether the sprites' programs are those of a 2D scene; None before there is a plan.
    is_2d: Option<bool>,
    looks: VecDeque<Look>,
    /// Whether a mesh with a shader was seen. Until then nothing is guessed: a game may have shaders for sprites only.
    shaded: bool,
    /// The materials that say nothing.
    silent: VecDeque<String>,
}

impl Plan {
    /// Makes the plan, or makes it again for another kind of scene. `shaded`: whether the scene has a mesh with a shader.
    pub(super) fn follow(&mut self, s: &WorldSnapshot, shaded: bool) {
        let is_2d = Some(s.camera3d.is_none());
        if self.is_2d == is_2d && self.shaded >= shaded {
            return;
        }
        (self.is_2d, self.shaded) = (is_2d, self.shaded || shaded);
        self.looks = declared(s).into_iter().map(|wanted| wanted.look).collect();
        let silent = s.shader_materials.iter().filter(|(_, material)| self.shaded && !material.says_how());
        self.silent = silent.map(|(id, _)| id.clone()).collect();
    }

    /// Of a material that says nothing and has no program yet (`built`), the way most effects are drawn: a driver takes
    /// half a second for a shader the first time, and in another way a part of that.
    pub(super) fn next(&mut self, built: impl Fn(&str) -> bool) -> Option<Look> {
        let most = MeshLook { blend: Geometry3DBlend::Transparent, double_sided: true };
        let silent = &mut self.silent;
        self.looks.pop_front().or_else(|| std::iter::from_fn(|| silent.pop_front()).find(|id| !built(id)).map(|id| mesh_look(Some(&id), most)))
    }

    /// A material got other stages: what was built of it is worth nothing.
    pub(super) fn again(&mut self) {
        self.is_2d = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn scene(materials: serde_json::Value) -> WorldSnapshot {
        let project = json!({
            "config": {"name": "declared", "entry_script": "main.luau"},
            "scene": {"shader_materials": materials},
            "script": "return {start = function() end, update = function() end}",
        });
        unone_engine::HostProject::parse(project.to_string().as_bytes()).unwrap().into_runtime(1).unwrap().observe()
    }
    fn names(plan: &mut Plan, built: &[&str]) -> Vec<String> {
        let shape = |look: &Look| if look.shape == Shape::Sprite { " sprite" } else { "" };
        let name = |look: Look| format!("{}{} {:?} {}", look.material.as_deref().unwrap_or("-"), shape(&look), look.blend, look.double_sided);
        std::iter::from_fn(|| plan.next(|id| built.contains(&id))).map(name).collect()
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
        let first = names(&mut plan, &[]);
        assert_eq!(first[..2], ["wave Over true", "wave Cutout true"]);
        assert!(first[2..10].iter().all(|name| name.starts_with("- ")), "{first:?}");
        assert_eq!(first[10..], ["air Add false", "flash sprite Over true"]);
        plan.follow(&s, false);
        assert!(names(&mut plan, &[]).is_empty(), "each once");
        plan.follow(&s, true);
        assert_eq!(names(&mut plan, &["rain"])[12..], ["mist Over true"]);
    }

    #[test]
    fn a_scene_that_says_nothing_is_guessed_as_before() {
        let s = scene(json!({"mist": material(json!({}))}));
        let mut plan = Plan::default();
        plan.follow(&s, false);
        assert!(names(&mut plan, &[]).is_empty());
        plan.follow(&s, true);
        assert_eq!(names(&mut plan, &[]), ["mist Over true"]);
    }
}
