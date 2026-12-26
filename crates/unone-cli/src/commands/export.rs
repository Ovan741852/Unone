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

use super::{Globals, print_failure, print_report, print_result, with_export_warnings};
use crate::{export, export_bundles, sdk};

#[derive(Debug, Subcommand)]
pub(crate) enum ExportCommand {
    /// Pack an existing export's content/ into indexed, content-addressed, uncompressed archives for installing a native player. The Web player does not read them; see docs/web-download-size.md to shrink a Web download.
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
    /// Export with a finished player from the SDK: the usual way to a playable page or program.
    Platform {
        /// Which of the SDK's players to export with.
        #[arg(long, value_parser = ["web", "windows", "android-arm64", "android-x86_64"])]
        target: String,
        #[arg(long)]
        output: PathBuf,
        #[arg(long)]
        runtime_id: Option<String>,
        #[arg(long)]
        development: bool,
        /// Web only. Keep the individual player modules for debugging.
        #[arg(long)]
        single_files: bool,
    },
    /// Export the Web player and game to an empty directory, with a compatible player from --sdk unless --runtime names one.
    Web {
        #[arg(long)]
        output: PathBuf,
        #[arg(long)]
        /// A player runtime directory (with runtime.json), instead of the one the SDK would select.
        runtime: Option<PathBuf>,
        /// Include development inspection APIs and the human debug panel.
        #[arg(long)]
        development: bool,
        /// Keep the individual player modules for debugging.
        #[arg(long)]
        single_files: bool,
    },
}

pub(crate) fn run(globals: &Globals, command: ExportCommand) -> Result<ExitCode> {
    match command {
        ExportCommand::Platform { target, output, runtime_id, development, single_files } => print_report(
            sdk::export(
                &globals.project,
                &output,
                globals.sdk.as_deref(),
                &target,
                runtime_id.as_deref(),
                development,
                export::WebOptions { measure: true, single_files },
            ),
            globals.json,
        ),
        ExportCommand::Bundles { package, startup } => print_result(bundles(&package, &startup), globals.json),
        ExportCommand::Diff { from, to } => print_result(diff(&from, &to), globals.json),
        ExportCommand::Web { output, runtime, development, single_files } => web(globals, output, runtime, development, single_files),
    }
}

/// `export bundles`, failing as EXPORT_FAILED like the other exports.
fn bundles(package: &Path, startup: &[String]) -> EngineResult<Value> {
    match export_bundles::export(package, startup) {
        Ok(value) => with_export_warnings(value),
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
        Ok(value) => with_export_warnings(value),
        Err(explanation) => EngineResult::failure(Diagnostic::error(
            "EXPORT_INVENTORY_INVALID",
            "Could not read the export inventory",
            format!("{explanation}. Pass the export.json files that two game export runs wrote."),
        )),
    }
}

/// The SDK whose finished player `export web` uses: none when the caller named a runtime or built one for this project.
fn player_sdk(project: &Path, sdk: Option<&Path>, runtime: Option<&Path>, development: bool) -> Option<PathBuf> {
    if runtime.is_some() || export::default_runtime(project, development).join("runtime.json").is_file() {
        return None;
    }
    sdk::root(sdk).ok()
}

fn web(globals: &Globals, output: PathBuf, runtime: Option<PathBuf>, development: bool, single_files: bool) -> Result<ExitCode> {
    let options = export::WebOptions { measure: true, single_files };
    let result = if let Some(root) = player_sdk(&globals.project, globals.sdk.as_deref(), runtime.as_deref(), development) {
        sdk::export(&globals.project, &output, Some(&root), "web", None, development, options)
    } else if let Some(root) = globals.sdk.as_deref() {
        sdk::template_root(Some(root)).and_then(|templates| {
            export::web_export(&globals.project, &output, runtime.as_deref(), development, &templates, Some(root), single_files)
        })
    } else {
        export::web(&globals.project, &output, runtime.as_deref(), development, options)
    };
    match result {
        Ok(value) => print_result(with_export_warnings(value), globals.json),
        Err(error) => print_failure(
            unone_engine::Diagnostic::error(
                "EXPORT_FAILED",
                "Web export failed",
                format!(
                    "{error:#}. Correct the reported input and retry game export web with an empty output directory. `game --sdk <directory> sdk inspect` lists the players an SDK carries; in an engine checkout, build one with scripts/build-web-live.ps1 -Player."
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
    fn export_web_takes_the_player_of_an_sdk_unless_there_is_a_built_one() {
        let (project, sdk) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let player = |runtime: Option<&Path>| player_sdk(project.path(), Some(sdk.path()), runtime, true);
        assert_eq!(player(None), Some(sdk.path().canonicalize().unwrap()));
        assert_eq!(player(Some(Path::new("built"))), None, "a named runtime is the caller's choice");
        let built = export::default_runtime(project.path(), true);
        fs::create_dir_all(&built).unwrap();
        fs::write(built.join("runtime.json"), "{}").unwrap();
        assert_eq!(player(None), None, "a runtime built for this project is used");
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
