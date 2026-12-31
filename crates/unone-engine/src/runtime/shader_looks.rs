//! The warning for shader materials drawn in a way the scene does not say (docs/shader-materials.md, "How a material is
//! drawn").
use std::collections::BTreeSet;

use crate::Diagnostic;

const CODE: &str = "SHADER_LOOK_UNDECLARED";

pub(super) fn is_warning(diagnostic: &Diagnostic) -> bool {
    diagnostic.code == CODE
}

/// One warning with all of them.
pub(super) fn warning(looks: &[String]) -> Option<Diagnostic> {
    if looks.is_empty() {
        return None;
    }
    let lines: Vec<&str> = looks.iter().map(|look| look.strip_prefix("SHADER_LOOK_UNDECLARED: ").unwrap_or(look)).collect();
    let explanation = format!(
        "The picture can stand still for these programs, because no player could build them ahead. In scene.shader_materials: {}.",
        lines.join("; ")
    );
    let mut diagnostic = Diagnostic::warning(CODE, "Shader materials are drawn as the scene does not say", explanation);
    diagnostic.facts = serde_json::json!({"total": looks.len(), "looks": looks});
    Some(diagnostic)
}

/// The same for a test suite: what any of its cases drew.
pub(super) fn suite_warning(warnings: Vec<Diagnostic>) -> Option<Diagnostic> {
    let looks = warnings.iter().filter_map(|warning| warning.facts["looks"].as_array()).flatten().filter_map(|look| look.as_str());
    let looks: BTreeSet<&str> = looks.collect();
    warning(&looks.into_iter().map(str::to_owned).collect::<Vec<_>>())
}
