//! What an export's report warns or advises of, as diagnostics.
use serde_json::Value;

pub(crate) fn scene_warnings(report: &Value) -> impl Iterator<Item = unone_engine::Diagnostic> + '_ {
    report["scenes"].as_object().into_iter().flat_map(|all| all.values()).filter_map(|scene| {
        let warning = scene["warning"].as_str()?;
        Some(unone_engine::Diagnostic::warning("SCENE_OVER_BUDGET", "Scene exceeds the picture budget", warning.to_owned()))
    })
}

/// What the scene declaration alone suggests. Notes, not faults: the game decides.
pub(crate) fn scene_advice(report: &Value) -> impl Iterator<Item = unone_engine::Diagnostic> + '_ {
    report["scene_advice"].as_array().into_iter().flatten().filter_map(|row| {
        let text = row["text"].as_str()?;
        let mut note = unone_engine::Diagnostic::warning("SCENE_ADVICE", "A suggestion for player.scenes.json", text.to_owned());
        note.severity = unone_engine::DiagnosticSeverity::Info;
        note.facts = row.clone();
        Some(note)
    })
}

/// A web export ignores the image plan until a separate step publishes it; say so, with the command.
pub(crate) fn image_plan_warning(report: &Value) -> Option<unone_engine::Diagnostic> {
    let command = report["unpublished_image_plan"].as_str()?;
    let mut warning = unone_engine::Diagnostic::warning(
        "IMAGE_PLAN_NOT_PUBLISHED",
        "The image plan is not in this export yet",
        format!(
            "This export has no player.image-assets.json: its startup groups are not loaded first, api.assets.groups does nothing and its status is `unsupported`. Publish the plan as the last step, after any change to the exported files: {command}"
        ),
    );
    warning.suggested_actions.push(unone_engine::ActionSuggestion {
        action: "publish_image_plan".to_string(),
        description: "Write a new export that contains the image plan.".to_string(),
        command: Some(command.to_string()),
    });
    Some(warning)
}

/// Buttons under a notch are found on a phone, long after the export: say it here, with the way out.
pub(crate) fn safe_area_warning(report: &Value) -> Option<unone_engine::Diagnostic> {
    (report["safe_area_unread"] == true).then(|| {
        unone_engine::Diagnostic::warning(
            "SAFE_AREA_UNREAD",
            "The UI never asks for the safe area",
            "This game fills any screen, and no script reads which part of it a phone's notch, round corners and home bar leave free: buttons and numbers near the edges can be covered. Lay out controls and words inside api.ui.getViewport().safeBounds (or map a rect with api.ui.fitSafeArea) and rebuild them when its revision changes; backgrounds stay on the whole stage. See docs/ui-responsive.md, \"Keep controls inside the safe area\". A game that wants one fixed shape with bars around it declares display.aspect = \"keep\" in project.unone.json.",
        )
    })
}

/// An App may play this same content with the native player, where a browser's GLSL can still fail: one warning for
/// each material, with the compiler's words.
pub(crate) fn native_shader_warnings(report: &Value) -> impl Iterator<Item = unone_engine::Diagnostic> + '_ {
    report["native_shader_errors"].as_array().into_iter().flatten().filter_map(|error| {
        Some(unone_engine::Diagnostic::warning(
            "HOST_SHADER_UNSUPPORTED",
            "Native players cannot build a shader material of this game",
            format!(
                "{}\nThis Web export is not affected, but an App that plays its content natively stops here. See docs/shader-materials.md, Native players.",
                error.as_str()?
            ),
        ))
    })
}
