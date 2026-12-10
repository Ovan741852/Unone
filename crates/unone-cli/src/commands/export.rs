//! `game export`: a game with its release player, its bundles, or an
//! update plan between two exports.
use std::{
    fs,
    path::{Path, PathBuf},
    process::ExitCode,
};

use anyhow::Result;
use clap::Subcommand;
use serde_json::Value;
use unone_engine::{Diagnostic, EngineResult};

use super::{Globals, print_failure, print_report, print_result, with_font_warnings};
use crate::{export, export_bundles, sdk};

#[derive(Debug, Subcommand)]
pub(crate) enum ExportCommand {
    /// Pack an existing export's content/ into indexed, content-addressed Unone archives.
    Bundles {
        #[arg(long)]
        package: PathBuf,
        /// Additional exported content path needed at first play (repeatable).
        #[arg(long)]
        startup: Vec<String>,
    },
    /// Plan a file-level update between two export.json inventories.
    Diff {
        #[arg(long)]
        from: PathBuf,
        #[arg(long)]
        to: PathBuf,
    },
    /// Select a compatible precompiled runtime from a portable SDK.
    Platform {
        #[arg(long)]
        target: String,
        #[arg(long)]
        output: PathBuf,
        #[arg(long)]
        runtime_id: Option<String>,
        #[arg(long)]
        development: bool,
    },
    Web {
        #[arg(long)]
        output: PathBuf,
        #[arg(long)]
        runtime: Option<PathBuf>,
        /// Include development inspection APIs and the human debug panel.
        #[arg(long)]
        development: bool,
    },
}

pub(crate) fn run(globals: &Globals, command: ExportCommand) -> Result<ExitCode> {
    match command {
        ExportCommand::Platform { target, output, runtime_id, development } => print_report(
            sdk::export(&globals.project, &output, globals.sdk.as_deref(), &target, runtime_id.as_deref(), development),
            globals.json,
        ),
        ExportCommand::Bundles { package, startup } => print_result(bundles(&package, &startup), globals.json),
        ExportCommand::Diff { from, to } => print_result(diff(&from, &to), globals.json),
        ExportCommand::Web { output, runtime, development } => web(globals, output, runtime, development),
    }
}

/// `export bundles`, failing as EXPORT_FAILED like the other exports.
fn bundles(package: &Path, startup: &[String]) -> EngineResult<Value> {
    match export_bundles::export(package, startup) {
        Ok(value) => with_font_warnings(value),
        Err(error) => EngineResult::failure(Diagnostic::error(
            "EXPORT_FAILED",
            "Bundle export failed",
            format!(
                "{error:#}. Pass --package the directory of a finished player export (the one holding content/project.json), correct the reported input, and retry game export bundles."
            ),
        )),
    }
}

/// `export diff`: EXPORT_INVENTORY_INVALID when either export.json cannot be
/// read or is not a version 1 inventory.
fn diff(from: &Path, to: &Path) -> EngineResult<Value> {
    let read = |path: &Path| fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()));
    let planned = read(from).and_then(|previous| {
        let next = read(to)?;
        unone_engine::export_update::plan(&next, &[&previous])
            .map_err(|error| format!("{error:#} (comparing --from {} with --to {})", from.display(), to.display()))
    });
    match planned {
        Ok(value) => with_font_warnings(value),
        Err(explanation) => EngineResult::failure(Diagnostic::error(
            "EXPORT_INVENTORY_INVALID",
            "Could not read the export inventory",
            format!("{explanation}. Pass the export.json files that two game export runs wrote."),
        )),
    }
}

fn web(globals: &Globals, output: PathBuf, runtime: Option<PathBuf>, development: bool) -> Result<ExitCode> {
    let result = if let Some(root) = globals.sdk.as_deref() {
        sdk::template_root(Some(root))
            .and_then(|templates| export::web_with_templates(&globals.project, &output, runtime.as_deref(), development, &templates))
    } else {
        export::web(&globals.project, &output, runtime.as_deref(), development)
    };
    match result {
        Ok(value) => print_result(with_font_warnings(value), globals.json),
        Err(error) => print_failure(
            unone_engine::Diagnostic::error(
                "EXPORT_FAILED",
                "Web export failed",
                format!(
                    "{error:#}. Build the player with scripts/build-web-live.ps1 -Player, correct the reported input, and retry game export web with an empty output directory."
                ),
            ),
            globals.json,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bundle_export_that_fails_is_an_export_failure() {
        let package = tempfile::tempdir().unwrap();
        let result = bundles(package.path(), &[]);
        assert!(!result.ok);
        let diagnostic = &result.diagnostics[0];
        assert_eq!((diagnostic.code.as_str(), diagnostic.summary.as_str()), ("EXPORT_FAILED", "Bundle export failed"));
        assert!(diagnostic.explanation.contains(&package.path().join("content").display().to_string()), "{}", diagnostic.explanation);
    }

    #[test]
    fn an_inventory_that_cannot_be_read_or_compared_is_invalid() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("from.json"), dir.path().join("to.json"));
        let inventory = serde_json::json!({"version": 1, "files": [{"path": "content/game", "bytes": 1, "sha256": "a".repeat(64)}]});
        fs::write(&from, inventory.to_string()).unwrap();
        let missing = diff(&from, &to);
        assert!(!missing.ok);
        assert_eq!(missing.diagnostics[0].code, "EXPORT_INVENTORY_INVALID");
        assert!(missing.diagnostics[0].explanation.starts_with(&to.display().to_string()), "{}", missing.diagnostics[0].explanation);
        fs::write(&to, r#"{"version": 2, "files": []}"#).unwrap();
        let unsupported = diff(&from, &to);
        assert_eq!(unsupported.diagnostics[0].code, "EXPORT_INVENTORY_INVALID");
        assert!(
            unsupported.diagnostics[0].explanation.contains("unsupported export inventory version"),
            "{}",
            unsupported.diagnostics[0].explanation
        );
        fs::write(&to, inventory.to_string()).unwrap();
        let planned = diff(&from, &to);
        assert!(planned.ok);
        assert_eq!(planned.value.unwrap()["reuse_bytes"], 1);
    }
}
