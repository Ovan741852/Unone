//! `game sdk`: inspect a portable SDK, or (publishers) pack one.
use std::{path::PathBuf, process::ExitCode};

use anyhow::Result;
use clap::Subcommand;

use super::{Globals, print_report};
use crate::sdk;

#[derive(Debug, Subcommand)]
pub(crate) enum SdkCommand {
    /// Validate the SDK and list installed runtimes and target support.
    Inspect,
    /// Publisher-only: package this release CLI, host templates and runtimes.
    Pack {
        #[arg(long)]
        source_root: PathBuf,
        #[arg(long, required = true)]
        runtime: Vec<PathBuf>,
        /// A luau-analyze executable to ship beside the CLI, which then checks
        /// types without any setup.
        #[arg(long)]
        analyzer: Option<PathBuf>,
        #[arg(long)]
        output: PathBuf,
    },
}

pub(crate) fn run(globals: &Globals, command: SdkCommand) -> Result<ExitCode> {
    let result = match command {
        SdkCommand::Inspect => sdk::inspect(globals.sdk.as_deref()),
        SdkCommand::Pack { source_root, runtime, analyzer, output } => sdk::pack(&source_root, &runtime, analyzer.as_deref(), &output),
    };
    print_report(result, globals.json)
}
