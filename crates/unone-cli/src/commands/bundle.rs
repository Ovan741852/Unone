//! `game bundle`: pack, inspect and install the project's content bundles.
use std::{path::PathBuf, process::ExitCode};

use anyhow::Result;
use clap::Subcommand;

use super::{Globals, print_failure, print_result};
use unone_engine::{BundleManager, pack_project};

#[derive(Debug, Subcommand)]
pub(crate) enum BundleCommand {
    /// Generate the minimal project/script/scene manifest and configure the project.
    Pack {
        #[arg(long, help = "Manifest path relative to the project root")]
        output: Option<PathBuf>,
    },
    /// Show the active content generation and whether it matches the project's files.
    Inspect,
    /// Verify packed bundles and make them the active content generation for local tools and the native player.
    Install {
        #[arg(value_name = "ID", help = "Bundle id from the project manifest")]
        id: Option<String>,
        #[arg(long, help = "Select every bundle in the manifest (mutually exclusive with ID)")]
        all: bool,
    },
}

pub(crate) fn run(globals: &Globals, command: BundleCommand) -> Result<ExitCode> {
    if let BundleCommand::Pack { output } = command {
        return print_result(pack_project(&globals.project, output.as_deref()), globals.json);
    }
    let manager = match BundleManager::from_project(&globals.project) {
        Ok(manager) => manager,
        Err(diagnostic) => {
            return print_failure(*diagnostic, globals.json);
        }
    };
    match command {
        BundleCommand::Pack { .. } => unreachable!("bundle pack was handled above"),
        BundleCommand::Inspect => print_result(manager.inspect(), globals.json),
        BundleCommand::Install { id, all } => print_result(manager.install_selected(id.as_deref(), all), globals.json),
    }
}
