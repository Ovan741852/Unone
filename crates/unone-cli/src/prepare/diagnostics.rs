//! Diagnostics for a failed prepare or preflight: the cause code, the facts
//! a host needs, and recovery commands that work without the CLI on PATH.
use serde_json::json;
use std::path::Path;
use unone_engine::{ActionSuggestion, Diagnostic};

use super::{RuntimeRequest, SCHEMA};
use crate::sdk;

pub(super) fn preflight_diagnostic(
    stage: &str,
    error: &anyhow::Error,
    project: &Path,
    request: RuntimeRequest<'_>,
    recovery: &str,
) -> Diagnostic {
    retarget_to_preflight(
        prepare_diagnostic(stage, error, project, Path::new("<not-created>"), request, recovery),
        project,
        request,
    )
}

pub(super) fn retarget_to_preflight(mut diagnostic: Diagnostic, project: &Path, request: RuntimeRequest<'_>) -> Diagnostic {
    diagnostic.facts["requested_sdk_root"] = json!(request.sdk_root);
    // Preserve useful read-only discovery actions; only the mutating retry
    // belongs to prepare and must never leak into preflight with a fake output.
    diagnostic.suggested_actions.retain(|action| action.action != "retry_project_prepare");
    let project_path = project.to_string_lossy();
    let command = {
        let mut args = selected_sdk_args(&diagnostic);
        args.extend(["--project", &project_path, "--json", "project", "preflight"]);
        args.extend(request.args());
        diagnostic_command(&args)
    };
    diagnostic.suggested_actions.push(ActionSuggestion {
        action: "retry_project_preflight".to_string(),
        description: format!(
            "Re-run the read-only project preflight for the concrete {} target; it never creates an output directory.", request.target
        ),
        command: Some(command),
    });
    diagnostic
}

/// Look at the installed runtimes and the project's systems: what a runtime
/// mismatch suggests first.
fn runtime_actions(mismatch: &sdk::RuntimeUnavailable, project: &Path) -> [ActionSuggestion; 2] {
    [
        ActionSuggestion {
            action: "inspect_sdk_runtimes".to_string(),
            description: "Inspect the installed target, variant, compiled systems and exact runtime package versions before choosing a compatible runtime pack.".to_string(),
            command: Some(diagnostic_command(&["--sdk", &mismatch.sdk_root.to_string_lossy(), "sdk", "inspect", "--json"])),
        },
        ActionSuggestion {
            action: "inspect_project_systems".to_string(),
            description: "Review enabled project systems. Explicitly disable only systems the game does not use, or install a runtime supporting all required systems and package versions. Keep required package declarations intact.".to_string(),
            command: Some(diagnostic_command(&["--project", &project.to_string_lossy(), "--json", "systems", "list"])),
        },
    ]
}

/// The same prepare again, with the SDK the selection used.
fn retry_command(diagnostic: &Diagnostic, project: &Path, output: &Path, request: RuntimeRequest<'_>) -> String {
    let project_path = project.to_string_lossy();
    let output_path = output.to_string_lossy();
    let mut args = selected_sdk_args(diagnostic);
    args.extend(["--project", &project_path, "--json", "project", "prepare"]);
    args.extend(request.args());
    args.extend(["--output", &output_path]);
    diagnostic_command(&args)
}

fn selected_sdk_args(diagnostic: &Diagnostic) -> Vec<&str> {
    diagnostic.facts["runtime_selection"]["sdk_root"].as_str()
        .or_else(|| diagnostic.facts["requested_sdk_root"].as_str())
        .map(|root| vec!["--sdk", root])
        .unwrap_or_default()
}

/// Recovery commands must work when a portable SDK's CLI is not on PATH.
/// Values are shell literals, never interpolated PowerShell or POSIX source.
pub(super) fn diagnostic_command(args: &[&str]) -> String {
    fn quote(value: &str) -> String {
        let escaped = if cfg!(windows) { value.replace('\'', "''") } else { value.replace('\'', "'\\''") };
        format!("'{escaped}'")
    }
    let mut command = match std::env::current_exe() {
        Ok(path) => format!("{}{}", if cfg!(windows) { "& " } else { "" }, quote(&path.to_string_lossy())),
        Err(_) => "game".to_string(),
    };
    for arg in args {
        command.push(' ');
        if !arg.is_empty() && arg.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"-_./".contains(&byte)) {
            command.push_str(arg);
        } else { command.push_str(&quote(arg)); }
    }
    command
}

pub(super) fn prepare_diagnostic(
    stage: &str,
    error: &anyhow::Error,
    project: &Path,
    output: &Path,
    request: RuntimeRequest<'_>,
    recovery: &str,
) -> Diagnostic {
    let raw = format!("{error:#}");
    let cause_code = if error.is::<sdk::RuntimeUnavailable>() {
        "SDK_RUNTIME_UNAVAILABLE"
    } else { raw
        .split(|character: char| character == ':' || character.is_whitespace())
        .next()
        .filter(|code| {
            !code.is_empty()
                && code.chars().all(|character| {
                    character.is_ascii_uppercase() || character == '_' || character.is_ascii_digit()
                })
        })
        .unwrap_or("PROJECT_PREPARE_FAILED") };
    let mut diagnostic = Diagnostic::error(
        cause_code,
        format!("Project prepare {stage} failed"),
        format!("{raw}. Recovery: {recovery}"),
    );
    diagnostic.facts = json!({
        "schema": SCHEMA,
        "stage": stage,
        "project": project,
        "output": output,
        "cause": raw,
        "target": request.target,
        "variant": if request.development { "development" } else { "production" },
        "requested_runtime_id": request.id,
        "requested_sdk_root": request.sdk_root,
    });
    if let Some(mismatch) = error.downcast_ref::<sdk::RuntimeUnavailable>() {
        diagnostic.facts["runtime_selection"] = json!(mismatch);
        diagnostic.suggested_actions.extend(runtime_actions(mismatch, project));
    }
    let command = retry_command(&diagnostic, project, output, request);
    diagnostic.suggested_actions.push(ActionSuggestion {
        action: "retry_project_prepare".to_string(),
        description: recovery.to_string(),
        command: Some(command),
    });
    diagnostic
}
