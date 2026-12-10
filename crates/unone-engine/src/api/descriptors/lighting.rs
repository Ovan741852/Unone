//! The `api.lighting` descriptors. Their bindings are in
//! runtime/bindings/lighting.rs.

use super::{descriptor, parameter};
use crate::api::ApiDescriptor;

pub(super) fn set() -> Vec<ApiDescriptor> {
    vec![
        descriptor(
            "lighting.set", "lighting",
            "Light 3D content: ambient light, one sun (directional light) with optional shadows, and up to eight point lights (光照、燈光、陰影、太陽光、點光源).",
            "When 3D meshes, instances or heightfields should be shaded and cast shadows: daylight, a day/night cycle, torches, a lamp in a room.",
            "2D sprites, particles and UI are never lit. The scene's lighting field declares the starting lighting; this replaces all of it. Whole-screen looks such as AO, fog or bloom are render passes (render.setPass).",
            vec![parameter(
                "lighting",
                "Lighting?",
                "{ambient = {color, intensity}?, sun = {direction, color?, intensity?, shadows = {size?, distance?, bias?}?}?, points = {{position, color?, intensity?, range?}}?}; nil turns lighting off",
            )],
            "(): no additional data on success.",
            vec!["Change the lighting published in the next observation"],
            "Engine state, so replays and every host light the same scene. Lambert diffuse with intensity 1 as full light. Colours \"#rrggbb\"; ambient intensity [0,16] (0.3), sun intensity [0,16] (1), sun.direction is the way the light travels; shadows.size 512|1024|2048|4096 (2048), distance (0,10000] (20) around the camera target, bias [0,0.05] (0.001); points intensity [0,100] (1), range (0,1e6] (10) with falloff (1 - (d/range)^4)^2.",
            vec![
                "LIGHTING_INVALID for an unknown field, a zero sun direction, an out-of-range value or more than 8 points; the lighting keeps its previous value",
                "UI_PURE_VIEW inside renderItem",
            ],
            "local light = api.lighting.get() or {}\nlight.sun = {direction = {x = -0.4, y = -1, z = -0.3}, shadows = {distance = 30}}\napi.lighting.set(light)",
            vec!["lighting.get"],
        ),
    ]
}

pub(super) fn get() -> Vec<ApiDescriptor> {
    vec![
        descriptor(
            "lighting.get", "lighting",
            "Read the current scene lighting with every default filled in.",
            "When game code changes part of the lighting (move the sun, dim a torch) and writes it back with lighting.set.",
            "Returns a copy; change lighting with lighting.set.",
            vec![],
            "Lighting?: the lighting, or nil when the scene is unlit.",
            vec!["Read-only"],
            "Reflects every earlier lighting.set in this tick.",
            vec![],
            "local light = api.lighting.get()",
            vec!["lighting.set"],
        ),
    ]
}
