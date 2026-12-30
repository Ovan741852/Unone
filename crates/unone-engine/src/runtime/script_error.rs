//! What a Luau error means to whoever reads it: the diagnostic with its place
//! in the script, and whether a lenient policy may go on after it.
use crate::{
    diagnostics::{ActionSuggestion, Diagnostic, SourceLocation},
    project_paths::ProjectPaths,
};

/// Whether a lenient policy may skip the rest of a failed update and run the
/// next one. Running out of memory and the developer time limit never are.
pub(super) fn recoverable_update_error(error: &mlua::Error, diagnostic: &Diagnostic) -> bool {
    fn out_of_memory(error: &mlua::Error) -> bool {
        match error {
            mlua::Error::MemoryError(_) => true,
            mlua::Error::CallbackError { cause, .. } => out_of_memory(cause),
            _ => false,
        }
    }
    diagnostic.code == "LUAU_RUNTIME_ERROR" && !out_of_memory(error)
}

/// Only promote a location explicitly reported for this exact loaded chunk.
/// Unknown/truncated chunk names remain unknown rather than guessing a line.
fn reported_chunk_line(script_file: &str, message: &str) -> Option<u32> {
    [format!("[string \"{script_file}\"]:"), format!("{script_file}:")].iter().find_map(|prefix| {
        let offset = message.find(prefix)? + prefix.len();
        let suffix = &message[offset..];
        let digits = suffix.split_once(':')?.0;
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        digits.parse::<u32>().ok().filter(|n| *n > 0)
    })
}

pub(super) fn script_diagnostic(paths: &ProjectPaths, message: String) -> Diagnostic {
    let reported_line = reported_chunk_line(&paths.entry_script.display().to_string(), &message);
    let mut diagnostic = Diagnostic::error("LUAU_RUNTIME_ERROR", "Luau script could not be loaded or executed", message.clone());
    diagnostic.facts = serde_json::json!({
        "script": paths.entry_script.display().to_string(),
        "runtime": "Luau",
        "message": message,
    });
    diagnostic.source = Some(SourceLocation { file: paths.entry_script.display().to_string(), line: reported_line, column: None });
    diagnostic.likely_causes = vec![
        "The entry script syntax or Engine API calls do not satisfy the current contract".to_string(),
        "The script uses a missing Entity or field at runtime".to_string(),
    ];
    diagnostic.suggested_actions = vec![
        ActionSuggestion {
            action: "check_script".to_string(),
            description: "Check the entry script contract first.".to_string(),
            command: Some("game check --json".to_string()),
        },
        ActionSuggestion {
            action: "inspect_project".to_string(),
            description: "Confirm the scene and Entity ids.".to_string(),
            command: Some("game project inspect --json".to_string()),
        },
    ];
    if let Some((_, detail)) = message.split_once("API_UNKNOWN_MEMBER: ") {
        let detail = detail.lines().next().unwrap_or(detail);
        if let Some((name, _)) = detail.split_once(" does not exist.") {
            diagnostic.summary = format!("{name} does not exist");
        }
        diagnostic.likely_causes = vec!["The API name was guessed, or comes from another engine".to_string()];
        if let Some((_, command)) = detail.split_once("Find the right API with: ") {
            diagnostic.suggested_actions = vec![ActionSuggestion {
                action: "search_api".to_string(),
                description: "Find the API that does this, then use its exact name.".to_string(),
                command: Some(command.to_string()),
            }];
        }
    }
    #[cfg(feature = "dev-tools")]
    super::script_watchdog::describe(&message, &mut diagnostic);
    diagnostic
}
