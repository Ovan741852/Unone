//! The `api.render` descriptors. Their bindings are in
//! runtime/bindings/render.rs.

use super::{descriptor, parameter};
use crate::api::ApiDescriptor;

pub(super) fn set_pass() -> Vec<ApiDescriptor> {
    vec![
        descriptor(
            "render.setPass", "render",
            "Switch or tune a render pass the project declared (bloom, tone mapping, AO, fog, colour grade, vignette, FXAA, an extension's params; 渲染管線、後製、霧、調色、暗角、抗鋸齒).",
            "When presentation should change during play: dim bloom in a menu, raise exposure at night, turn a vignette on when hurt.",
            "Passes and their order come from render_pipeline in project.unone.json; this changes only enabled and params. Projects without a declared pipeline use presentation bloom instead.",
            vec![
                parameter("id", "string", "A pass id from render_pipeline"),
                parameter("change", "table", "{enabled = boolean?, params = {name = number|boolean|string}?}; params merge into the pass"),
            ],
            "(): no additional data on success.",
            vec!["Change the render pipeline published in the next observation"],
            "Engine state, so replays and every host draw the same passes. Built-in params: ao strength [0,4]; fog mode \"exp2\"|\"linear\", color \"#rrggbb\", density [0,10], start [0,1e6], end > start; bloom threshold [0,16] and strength [0,4]; tonemap mode \"aces\"|\"none\" and exposure (0,8]; grade saturation, contrast and brightness [0,4] and tint \"#rrggbb\"; vignette strength [0,1], radius [0,2], softness (0,2] and color \"#rrggbb\"; fxaa none. Extension kinds accept up to 16 scalar params.",
            vec![
                "RENDER_PIPELINE_UNDECLARED without render_pipeline in project.unone.json",
                "RENDER_PASS_UNKNOWN for an id the pipeline does not declare",
                "RENDER_PIPELINE_INVALID for an unknown or out-of-range param; the pass keeps its previous value",
                "OPTION_UNKNOWN_FIELD for change fields other than enabled and params",
                "UI_PURE_VIEW inside renderItem",
            ],
            "api.render.setPass(\"glow\", {params = {strength = 1.4}})",
            vec!["render.getPass"],
        ),
    ]
}

pub(super) fn get_pass() -> Vec<ApiDescriptor> {
    vec![
        descriptor(
            "render.getPass", "render",
            "Read a declared render pass's kind, switch and params.",
            "When game code adjusts a pass relative to its current settings or shows them in an options screen.",
            "Returns a copy; change a pass with render.setPass.",
            vec![parameter("id", "string", "A pass id from render_pipeline")],
            "RenderPassState: {id, kind, enabled, params}.",
            vec!["Read-only"],
            "Reflects every earlier setPass in this tick.",
            vec!["RENDER_PASS_UNKNOWN for an undeclared id or a project without render_pipeline"],
            "local glow = api.render.getPass(\"glow\")",
            vec!["render.setPass"],
        ),
    ]
}
