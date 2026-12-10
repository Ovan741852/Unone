//! `game project`: inspect, synchronize, check, prepare or create a project.
use std::{path::PathBuf, process::ExitCode};

use anyhow::Result;
use clap::Subcommand;

use super::{Globals, print_result};
use unone_engine::{init_project, inspect_project};

use crate::{prepare, sync};

#[derive(Debug, Subcommand)]
pub(crate) enum ProjectCommand {
    Inspect,
    /// Pack, verify, and activate every project bundle in the required order.
    Sync,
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
    Init {
        #[arg(long, help = "Project name written to project.unone.json")]
        name: String,
    },
}

pub(crate) fn run(globals: &Globals, command: ProjectCommand) -> Result<ExitCode> {
    match command {
        ProjectCommand::Inspect => print_result(inspect_project(&globals.project), globals.json),
        ProjectCommand::Sync => print_result(sync::sync_project(&globals.project), globals.json),
        ProjectCommand::Preflight {
            target,
            runtime_id,
            development,
        } => print_result(
            prepare::project_preflight(
                &globals.project,
                globals.sdk.as_deref(),
                &target,
                runtime_id.as_deref(),
                development,
            ),
            globals.json,
        ),
        ProjectCommand::Prepare {
            target,
            output,
            runtime_id,
            development,
        } => print_result(
            prepare::project_prepare(
                &globals.project,
                globals.sdk.as_deref(),
                &target,
                &output,
                runtime_id.as_deref(),
                development,
            ),
            globals.json,
        ),
        ProjectCommand::Init { name } => {
            print_result(init_project(&globals.project, &name), globals.json)
        }
    }
}
