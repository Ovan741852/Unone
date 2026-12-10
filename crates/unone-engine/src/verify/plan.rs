//! Which gates run: the default order, or the project's declared list.
use super::*;

/// Which gates to run, and whether each one may fail without failing the run.
///
/// The default order is the engine's opinion, not a law. What the engine does
/// keep is that a skipped gate has to be a written decision: an empty list, an
/// unknown id and a duplicate are all errors, so no gate goes missing quietly.
pub(super) fn resolve_plan(
    declared: Option<&crate::project::VerifyConfig>,
) -> Result<Vec<(String, bool)>, Box<Diagnostic>> {
    let Some(declared) = declared else {
        return Ok(DEFAULT_VERIFY_STEPS
            .iter()
            .map(|name| ((*name).to_string(), true))
            .collect());
    };
    if declared.steps.is_empty() {
        let mut diagnostic = Diagnostic::error(
            "VERIFY_STEPS_EMPTY",
            "verify declared an empty gate list",
            "verify.steps was declared without any gates, which disables every verification while still reporting success. Use required: false to make individual gates advisory; remove the entire field to use the default order.".to_string(),
        );
        diagnostic.facts = serde_json::json!({ "available": DEFAULT_VERIFY_STEPS });
        return Err(Box::new(diagnostic));
    }
    let mut plan: Vec<(String, bool)> = Vec::new();
    for spec in &declared.steps {
        let name = spec.step().to_string();
        if spec.reserved_command() {
            return Err(Box::new(Diagnostic::error(
                "VERIFY_STEP_NOT_IMPLEMENTED",
                "verify command steps are not implemented",
                format!(
                    "gate '{name}' declares a command: the project-command extension point is reserved, but this build does not implement it. Declaring it executes nothing, so the configuration is invalid."
                ),
            )));
        }
        if !DEFAULT_VERIFY_STEPS.contains(&name.as_str()) {
            let mut diagnostic = Diagnostic::error(
                "VERIFY_STEP_UNKNOWN",
                "verify declared an unavailable gate",
                format!(
                    "The engine does not provide gate '{name}'; a typo must not silently disable a gate."
                ),
            );
            diagnostic.facts = serde_json::json!({
                "step": name,
                "available": DEFAULT_VERIFY_STEPS,
            });
            return Err(Box::new(diagnostic));
        }
        if plan.iter().any(|(existing, _)| *existing == name) {
            return Err(Box::new(Diagnostic::error(
                "VERIFY_STEP_DUPLICATED",
                "verify declared a duplicate gate",
                format!(
                    "gate '{name}' is declared more than once; running the same gate twice adds no verification and only makes the report harder to read."
                ),
            )));
        }
        plan.push((name, spec.required()));
    }
    Ok(plan)
}
