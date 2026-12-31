//! What was drawn with a shader material that does not say so. Nobody could build that program ahead, so the picture
//! may have stood still for it; the author hears which line to add.
use std::collections::BTreeMap;

use crate::{ShaderMaterialDefinition, blend::Geometry3DBlend, geometry3d::Geometry3DMaterial, shader::MeshLook};

/// A material, and the way a mesh was drawn with it, or None for a sprite.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Undeclared {
    material: String,
    mesh: Option<MeshLook>,
    /// Whether the material says how other meshes are drawn.
    says_blend: bool,
}

impl Undeclared {
    /// The line that is missing.
    fn message(&self) -> String {
        let Self { material, mesh, says_blend } = self;
        let Some(MeshLook { blend, double_sided }) = mesh else {
            return format!("SHADER_LOOK_UNDECLARED: a sprite is drawn with '{material}': give it \"on_sprites\": true");
        };
        let sides = if *double_sided { "from both sides" } else { "from one side" };
        let way = serde_json::json!({"blend": blend, "double_sided": double_sided});
        let add = if *says_blend { format!("add {way} to its also_drawn") } else { format!("say so in it: {way}") };
        format!("SHADER_LOOK_UNDECLARED: a mesh is drawn with '{material}' as {}, {sides}: {add}", name(*blend))
    }
}

fn name(blend: Geometry3DBlend) -> String {
    serde_json::to_value(blend).ok().and_then(|name| name.as_str().map(str::to_owned)).unwrap_or_default()
}

/// The ways that were drawn undeclared, each kept once.
#[derive(Debug, Clone, Default)]
pub(crate) struct UndeclaredLooks {
    /// Whether any material of the scene says how it is drawn. A game that never does hears nothing.
    asked: bool,
    seen: Vec<Undeclared>,
    /// How many of them were taken as warnings.
    told: usize,
}

impl UndeclaredLooks {
    pub(super) fn of_scene(materials: &BTreeMap<String, ShaderMaterialDefinition>) -> Self {
        Self { asked: materials.values().any(ShaderMaterialDefinition::says_how), ..Self::default() }
    }

    pub(super) fn mesh(&mut self, material: &Geometry3DMaterial, definition: &ShaderMaterialDefinition) {
        let Some(id) = material.shader.as_deref().filter(|_| self.asked) else { return };
        let look = MeshLook { blend: material.blend, double_sided: material.double_sided };
        if !definition.says_look(look) {
            self.keep(id, Some(look), definition.blend.is_some());
        }
    }

    pub(super) fn sprite(&mut self, id: &str, definition: &ShaderMaterialDefinition) {
        if self.asked && !definition.on_sprites {
            self.keep(id, None, false);
        }
    }

    fn keep(&mut self, material: &str, mesh: Option<MeshLook>, says_blend: bool) {
        if !self.seen.iter().any(|known| known.material == material && known.mesh == mesh) {
            self.seen.push(Undeclared { material: material.into(), mesh, says_blend });
        }
    }

    pub(crate) fn messages(&self) -> Vec<String> {
        self.seen.iter().map(Undeclared::message).collect()
    }

    pub(crate) fn take_warnings(&mut self) -> Vec<String> {
        let fresh = self.seen[self.told..].iter().map(Undeclared::message).collect();
        self.told = self.seen.len();
        fresh
    }
}
