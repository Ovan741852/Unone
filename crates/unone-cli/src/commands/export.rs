//! `game export`: a game with its release player, its bundles, or an
//! update plan between two exports.
use std::{fs, path::PathBuf, process::ExitCode};

use anyhow::Result;
use clap::Subcommand;

use super::{Globals, print_failure, print_result, with_font_warnings, print_report};
use crate::{export, export_bundles, sdk};

#[derive(Debug, Subcommand)]
pub(crate) enum ExportCommand {
    /// Pack an existing export's content/ into indexed, content-addressed Unone archives.
    Bundles {
        #[arg(long)] package: PathBuf,
        /// Additional exported content path needed at first play (repeatable).
        #[arg(long)] startup: Vec<String>,
    },
    /// Plan a file-level update between two export.json inventories.
    Diff {
        #[arg(long)] from: PathBuf,
        #[arg(long)] to: PathBuf,
    },
    /// Select a compatible precompiled runtime from a portable SDK.
    Platform {
        #[arg(long)] target: String,
        #[arg(long)] output: PathBuf,
        #[arg(long)] runtime_id: Option<String>,
        #[arg(long)] development: bool,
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
        ExportCommand::Platform { target, output, runtime_id, development } => {
            print_report(sdk::export(&globals.project,&output,globals.sdk.as_deref(),&target,runtime_id.as_deref(),development),globals.json)
        }
        ExportCommand::Bundles { package, startup } => {
            print_report(export_bundles::export(&package, &startup), globals.json)
        }
        ExportCommand::Diff { from, to } => {
            let previous = fs::read_to_string(from)?;
            let next = fs::read_to_string(to)?;
            print_report(unone_engine::export_update::plan(&next, &[&previous]), globals.json)
        }
        ExportCommand::Web { output, runtime, development } => web(globals, output, runtime, development),
    }
}

fn web(globals: &Globals, output: PathBuf, runtime: Option<PathBuf>, development: bool) -> Result<ExitCode> {
    let result = if let Some(root)=globals.sdk.as_deref() {
        sdk::template_root(Some(root)).and_then(|templates| export::web_with_templates(&globals.project,&output,runtime.as_deref(),development,&templates))
    } else { export::web(&globals.project, &output, runtime.as_deref(), development) };
    match result {
        Ok(value) => print_result(with_font_warnings(value), globals.json),
        Err(error) => print_failure(unone_engine::Diagnostic::error(
            "EXPORT_FAILED",
            "Web export failed",
            format!(
                "{error:#}. Build the player with scripts/build-web-live.ps1 -Player, correct the reported input, and retry game export web with an empty output directory."
            ),
        ), globals.json),
    }
}
