//! `game project`: inspect, synchronize, check, prepare or create a project.
use std::{path::PathBuf, process::ExitCode};

use anyhow::Result;
use clap::Subcommand;

use super::{Globals, print_result};
use unone_engine::{init_project, inspect_project};

use crate::{modules, prepare, sync};

#[derive(Debug, Subcommand)]
pub(crate) enum ProjectCommand {
    /// Show the project's resolved files, systems and settings.
    Inspect,
    /// Pack, verify, and activate every project bundle in the required order.
    Sync,
    /// Put shared Luau modules of this SDK (docs/shared-modules.md) into `unone/` beside the entry script and bring the ones already there up to date. Without names: only the latter, and a list of what there is.
    Modules { names: Vec<String> },
    /// Target/runtime/system/presentation compatibility check for prepare. Creates no output; only out-of-date declared imports are refreshed.
    Preflight {
        #[arg(long, value_parser = ["web", "windows"])]
        target: String,
        #[arg(long)]
        runtime_id: Option<String>,
        #[arg(long)]
        development: bool,
    },
    /// Verify, synchronize, export, and return a trusted Web/native launch descriptor.
    Prepare {
        #[arg(long, value_parser = ["web", "windows"])]
        target: String,
        #[arg(long)]
        output: PathBuf,
        #[arg(long)]
        runtime_id: Option<String>,
        #[arg(long)]
        development: bool,
    },
    /// Create an official-player starter with declarative particles, authoring instructions and two movement smoke tests in a new or truly empty directory.
    #[command(visible_aliases = ["create", "new"])]
    Init {
        #[arg(long, help = "Project name written to project.unone.json")]
        name: String,
    },
}

pub(crate) fn run(globals: &Globals, command: ProjectCommand) -> Result<ExitCode> {
    match command {
        ProjectCommand::Inspect => print_result(inspect_project(&globals.project), globals.json),
        ProjectCommand::Sync => print_result(sync::sync_project(&globals.project), globals.json),
        ProjectCommand::Modules { names } => {
            print_result(unone_engine::EngineResult::success(modules::bring_up_to_date(&globals.project, &names)?), globals.json)
        }
        ProjectCommand::Preflight { target, runtime_id, development } => print_result(
            prepare::project_preflight(&globals.project, globals.sdk.as_deref(), &target, runtime_id.as_deref(), development),
            globals.json,
        ),
        ProjectCommand::Prepare { target, output, runtime_id, development } => print_result(
            prepare::project_prepare(&globals.project, globals.sdk.as_deref(), &target, &output, runtime_id.as_deref(), development, true),
            globals.json,
        ),
        ProjectCommand::Init { name } => print_result(init_project(&globals.project, &name), globals.json),
    }
}
