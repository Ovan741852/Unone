//! The `api.material` descriptors. Their bindings are in
//! runtime/bindings/material.rs.

use super::{descriptor, parameter};
use crate::api::ApiDescriptor;

pub(super) fn descriptors() -> Vec<ApiDescriptor> {
    vec![
        descriptor(
            "material.set",
            "material",
            "Add or replace a named surface material: colour, metallic, roughness and emissive glow (材質、金屬、粗糙度、發光、PBR).",
            "When a 3D mesh should look like metal, plastic, stone or glowing panels, or change colour during play (flash red when hit). mesh3d components refer to the material by name.",
            "Not for 2D sprites (use shader materials) or whole-screen looks (render passes). Lighting decides how bright metal and rough surfaces look; without scene lighting only the colour shows.",
            vec![
                parameter("name", "string", "1-64 characters of a-z, A-Z, 0-9, '_', '-', '.'"),
                parameter(
                    "material",
                    "Material",
                    "{color = \"#rrggbb\"?, metallic = 0..1?, roughness = 0..1?, emissive = \"#rrggbb\"?, emissive_intensity = 0..100?}",
                ),
            ],
            "(): no additional data on success.",
            vec!["Change the materials published in the next observation"],
            "Engine state, published in the snapshot. Defaults: color #ffffff, metallic 0, roughness 1, emissive #000000, emissive_intensity 1. Colour multiplies the mesh texture; primitive meshes with a material start from white. Lit scenes shade materials physically (GGX); meshes without a material keep plain diffuse light.",
            vec![
                "MATERIAL_INVALID for an unknown field, a bad name, colour or range, or more than 256 materials; the material keeps its previous value",
                "MATERIAL_UNKNOWN when entity.spawn names a material that does not exist",
                "UI_PURE_VIEW inside renderItem",
            ],
            "api.material.set(\"gold\", {color = \"#ffcc55\", metallic = 1, roughness = 0.3})\napi.entity.spawn(\"coin\", {mesh3d = {asset = \"mesh://primitive/sphere\", material = \"gold\"}, transform3d = {position = {x = 0, y = 1, z = 0}}})",
            vec!["material.get", "lighting.set"],
        ),
        descriptor(
            "material.get",
            "material",
            "Read a named surface material with its defaults filled in.",
            "When game code changes one field of a material and writes it back with material.set.",
            "Returns a copy; change a material with material.set.",
            vec![parameter("name", "string", "A material name")],
            "Material?: the material, or nil when none has that name.",
            vec!["Read-only"],
            "Reflects every earlier material.set in this tick.",
            vec![],
            "local gold = api.material.get(\"gold\")",
            vec!["material.set"],
        ),
    ]
}
