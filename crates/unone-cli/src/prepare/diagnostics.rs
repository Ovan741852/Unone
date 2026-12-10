//! Diagnostics for a failed prepare or preflight: the cause code, the facts
//! a host needs, and recovery commands that work without the CLI on PATH.
use serde_json::json;
use std::path::Path;
use unone_engine::{ActionSuggestion, CodedError, Diagnostic};

use super::{RuntimeRequest, SCHEMA};
use crate::sdk;

pub(super) fn preflight_diagnostic(
    stage: &str,
    error: &anyhow::Error,
    project: &Path,
    request: RuntimeRequest<'_>,
    recovery: &str,
) -> Diagnostic {
    retarget_to_preflight(prepare_diagnostic(stage, error, project, Path::new("<not-created>"), request, recovery), project, request)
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
            "Re-run the read-only project preflight for the concrete {} target; it never creates an output directory.",
            request.target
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
    diagnostic.facts["runtime_selection"]["sdk_root"]
        .as_str()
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
        } else {
            command.push_str(&quote(arg));
        }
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
    let mut diagnostic =
        Diagnostic::error(cause_code(error), format!("Project prepare {stage} failed"), format!("{raw}. Recovery: {recovery}"));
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
/// The code a stage failed with, read from the error's type, never its text:
/// SDK_RUNTIME_UNAVAILABLE for a runtime selection that found nothing, else
/// the code of the outermost [`CodedError`] in the chain, even beneath context
/// that adds only words, and PROJECT_PREPARE_FAILED for anything uncoded, such
/// as an I/O or JSON error, whatever its message starts with.
fn cause_code(error: &anyhow::Error) -> &str {
    if error.is::<sdk::RuntimeUnavailable>() {
        "SDK_RUNTIME_UNAVAILABLE"
    } else {
        error.downcast_ref::<CodedError>().map_or("PROJECT_PREPARE_FAILED", CodedError::code)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Context;

    fn code_of(error: anyhow::Error) -> String {
        cause_code(&error).to_owned()
    }

    fn io_error() -> std::io::Error {
        std::io::Error::new(std::io::ErrorKind::NotFound, "gone")
    }

    #[test]
    fn the_code_comes_from_the_outermost_coded_layer() {
        let coded = || CodedError::new("SDK_RUNTIME_HASH_MISMATCH", "runtime/web.wasm");
        assert_eq!(code_of(coded().into()), "SDK_RUNTIME_HASH_MISMATCH");
        assert_eq!(code_of(CodedError::bare("SDK_DUPLICATE_PATH").into()), "SDK_DUPLICATE_PATH");
        // Context that adds only words keeps the code beneath it, as it keeps a missing runtime.
        assert_eq!(code_of(anyhow::Error::new(coded()).context("Reading the SDK")), "SDK_RUNTIME_HASH_MISMATCH");
        // A coded context names the failure, whatever it wraps.
        assert_eq!(code_of(Err::<(), _>(io_error()).context(CodedError::bare("SDK_FILE_MISSING")).unwrap_err()), "SDK_FILE_MISSING");
        let both = anyhow::Error::new(coded()).context(CodedError::new("PREPARE_RUNTIME_DESCRIPTOR_INVALID", "missing a"));
        assert_eq!(code_of(both), "PREPARE_RUNTIME_DESCRIPTOR_INVALID");
        let option = None::<()>.context(CodedError::bare("SDK_RUNTIME_FILES_REQUIRED")).unwrap_err();
        assert_eq!(code_of(option), "SDK_RUNTIME_FILES_REQUIRED");
    }

    #[test]
    fn a_message_that_starts_with_capitals_names_no_code() {
        let eof = serde_json::from_slice::<serde_json::Value>(b"").unwrap_err();
        assert!(eof.to_string().starts_with("EOF while parsing"), "{eof}");
        assert_eq!(code_of(eof.into()), "PROJECT_PREPARE_FAILED");
        // Engine explanations can start with a path (`<path>: <error>`) or a capital.
        let root = tempfile::tempdir().unwrap();
        let missing = root.path().join("missing");
        let explanation = unone_engine::ProjectPaths::discover(&missing).unwrap_err().explanation;
        assert!(explanation.starts_with(&missing.display().to_string()), "{explanation}");
        assert_eq!(code_of(anyhow::anyhow!(explanation)), "PROJECT_PREPARE_FAILED");
        for text in [r"C:\sdk\runtime.json: access denied", "SDK_HASH_MISMATCH: untrusted file", "A rollback restore calls Game.loadState"]
        {
            assert_eq!(code_of(anyhow::anyhow!(text)), "PROJECT_PREPARE_FAILED", "{text}");
        }
        assert_eq!(code_of(anyhow::Error::new(io_error()).context("SDK_FILE_MISSING")), "PROJECT_PREPARE_FAILED");
    }

    #[test]
    fn each_kind_of_producer_reports_the_code_its_message_starts_with() {
        let project = tempfile::tempdir().unwrap();
        std::fs::write(project.path().join("project.unone.json"), r#"{"name":"t","entry_script":"main.luau"}"#).unwrap();
        std::fs::write(project.path().join("main.luau"), "").unwrap();
        std::fs::write(project.path().join(unone_engine::IMAGE_PLAN_FILE), "{").unwrap();
        let background = crate::hosts::StartupScreen { background: Some("teal".into()), ..Default::default() };
        let cases = [
            // bail! and ensure! messages
            (crate::hosts::require_exportable("ios").err().unwrap(), "SDK_TARGET_UNSUPPORTED"),
            (crate::hosts::validate_startup_logo("logo.png", b"").unwrap_err(), "STARTUP_LOGO_SIZE_INVALID"),
            // A coded context over an uncoded cause, and a parser error re-told under a code
            (crate::sdk::descriptor_packages(&json!({"runtime_packages": 5})).unwrap_err(), "SDK_RUNTIME_PACKAGES_INVALID"),
            (crate::truetype_subset::coverage(b"not a font").unwrap_err(), "UI_FONT_INVALID"),
            // The engine's coded errors and its diagnostics
            (background.validate().unwrap_err(), "STARTUP_BACKGROUND_INVALID"),
            (crate::export::content(project.path()).err().unwrap(), "IMAGE_PLAN_INVALID"),
        ];
        for (error, code) in cases {
            let text = format!("{error:#}");
            assert_eq!(code_of(error), code, "{text}");
            assert!(text.starts_with(&format!("{code}: ")), "{text}");
        }
    }

    #[test]
    fn an_engine_diagnostic_passed_on_as_its_explanation_reports_the_engine_code() {
        let project = tempfile::tempdir().unwrap();
        std::fs::write(project.path().join("project.unone.json"), r#"{"name":"t","entry_script":"main.luau"}"#).unwrap();
        let game = "return { start = function() end, update = function() end, saveState = function() end }";
        std::fs::write(project.path().join("main.luau"), game).unwrap();
        let error = crate::export::content(project.path()).err().unwrap();
        let text = format!("{error:#}");
        assert_eq!(code_of(error), "GAME_STATE_HOOKS_INCOMPLETE", "{text}");
        assert!(text.starts_with("A rollback restore calls Game.loadState"), "{text}");
    }
}
