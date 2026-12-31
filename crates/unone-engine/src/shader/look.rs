//! How a shader material is drawn. Together with its stages that makes a program, so players can build it before
//! anything is drawn with it (docs/shader-materials.md, "How a material is drawn").
use serde::{Deserialize, Serialize};

use super::ShaderMaterialDefinition;
use crate::Geometry3DBlend;

/// Every way there is: four blends, one side or both.
const MESH_LOOKS: usize = 8;

/// Blend and sides as a game writes them. What is left out is the material's own.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ShaderLook {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blend: Option<Geometry3DBlend>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub double_sided: Option<bool>,
}

/// The blend and the sides a mesh is drawn with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct MeshLook {
    pub blend: Geometry3DBlend,
    pub double_sided: bool,
}

impl MeshLook {
    pub fn all() -> impl Iterator<Item = Self> {
        use Geometry3DBlend::{Additive, Cutout, Opaque, Transparent};
        [Opaque, Cutout, Transparent, Additive].into_iter().flat_map(|blend| [false, true].map(|double_sided| Self { blend, double_sided }))
    }
}

impl ShaderMaterialDefinition {
    /// The look of a mesh whose script said `said`.
    pub fn mesh_look(&self, said: ShaderLook) -> MeshLook {
        MeshLook {
            blend: said.blend.or(self.blend).unwrap_or_default(),
            double_sided: said.double_sided.or(self.double_sided).unwrap_or_default(),
        }
    }

    /// Every way meshes are declared to be drawn with it, each once, its own first; none when it says none.
    pub fn mesh_looks(&self) -> Vec<MeshLook> {
        let mut looks = Vec::new();
        for look in self.said_looks() {
            if !looks.contains(&look) {
                looks.push(look);
            }
        }
        looks
    }

    /// Whether meshes are declared to be drawn so.
    pub(crate) fn says_look(&self, look: MeshLook) -> bool {
        self.said_looks().any(|said| said == look)
    }

    fn said_looks(&self) -> impl Iterator<Item = MeshLook> {
        let own = self.blend.map(|_| ShaderLook::default());
        own.into_iter().chain(self.also_drawn.iter().copied()).map(|said| self.mesh_look(said))
    }

    /// Whether it says what it is drawn on and how.
    pub fn says_how(&self) -> bool {
        self.blend.is_some() || self.on_sprites
    }

    pub(super) fn validate_looks(&self) -> Result<(), String> {
        let problem = if self.blend.is_none() && (self.double_sided.is_some() || !self.also_drawn.is_empty()) {
            "double_sided and also_drawn add to a blend: say \"blend\" too".into()
        } else if self.also_drawn.len() >= MESH_LOOKS {
            format!("also_drawn has {} entries; there are only {MESH_LOOKS} ways, the material's own included", self.also_drawn.len())
        } else if self.on_sprites && self.mesh_only() {
            "on_sprites: a material with a vertex stage or samplers is for geometry3d meshes only".into()
        } else {
            return Ok(());
        };
        Err(format!("SHADER_DEFINITION_INVALID: {problem}; see docs/shader-materials.md"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn material(fields: serde_json::Value) -> ShaderMaterialDefinition {
        let mut whole = json!({"fragment": "vec4 unoneShade(vec2 uv, vec4 color) { return color; }"});
        whole.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
        serde_json::from_value(whole).unwrap()
    }
    fn look(blend: Geometry3DBlend, double_sided: bool) -> MeshLook {
        MeshLook { blend, double_sided }
    }
    use Geometry3DBlend::{Additive, Cutout, Opaque, Transparent};

    #[test]
    fn what_a_script_leaves_out_is_the_materials_own() {
        let leaf = material(json!({"blend": "cutout", "double_sided": true}));
        let said = |blend, double_sided| leaf.mesh_look(ShaderLook { blend, double_sided });
        assert_eq!(said(None, None), look(Cutout, true));
        assert_eq!(said(Some(Transparent), None), look(Transparent, true));
        assert_eq!(said(None, Some(false)), look(Cutout, false), "a side alone changes no blend");
        assert_eq!(material(json!({})).mesh_look(ShaderLook::default()), look(Opaque, false), "as before for a material that says nothing");
    }

    #[test]
    fn a_material_lists_each_way_once_and_none_when_it_says_none() {
        let wave = material(json!({"blend": "transparent", "double_sided": true, "also_drawn": [
            {"blend": "cutout"}, {"double_sided": true}, {"blend": "additive", "double_sided": false}]}));
        assert_eq!(wave.mesh_looks(), [look(Transparent, true), look(Cutout, true), look(Additive, false)]);
        for silent in [material(json!({})), material(json!({"on_sprites": true}))] {
            assert!(silent.mesh_looks().is_empty());
        }
        assert_eq!(MeshLook::all().count(), MESH_LOOKS);
    }

    #[test]
    fn a_material_that_says_nothing_is_written_as_before() {
        assert_eq!(serde_json::to_value(material(json!({}))).unwrap().as_object().unwrap().len(), 2, "its fragment and uniforms");
        let said = json!({"blend": "cutout", "double_sided": true, "also_drawn": [{"blend": "opaque"}], "prepare_first": true});
        let (read, written) = (material(said.clone()), serde_json::to_value(material(said)).unwrap());
        assert_eq!(serde_json::from_value::<ShaderMaterialDefinition>(written).unwrap(), read);
    }

    #[test]
    fn what_cannot_be_meant_is_refused() {
        for (wrong, why) in [
            (json!({"double_sided": true}), "say \"blend\" too"),
            (json!({"also_drawn": [{"blend": "cutout"}]}), "say \"blend\" too"),
            (json!({"blend": "opaque", "also_drawn": vec![json!({}); 8]}), "only 8 ways"),
            (json!({"on_sprites": true, "samplers": {"map": {}}}), "meshes only"),
        ] {
            let error = material(wrong.clone()).validate().unwrap_err();
            assert!(error.starts_with("SHADER_DEFINITION_INVALID") && error.contains(why), "{wrong}: {error}");
        }
        material(json!({"blend": "opaque", "on_sprites": true, "prepare_first": true})).validate().unwrap();
    }
}
