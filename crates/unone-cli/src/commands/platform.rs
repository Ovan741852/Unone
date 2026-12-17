//! `game platform`: what this platform can do, and a project's snapshot.
use std::process::ExitCode;

use anyhow::Result;
use clap::Subcommand;

use super::{Globals, print_result};
use crate::capabilities;

#[derive(Debug, Subcommand)]
pub(crate) enum PlatformCommand {
    /// List what each export target and its renderer support.
    Capabilities,
    /// Aggregate platform, renderer, runtime and plugin readiness for AI use.
    Snapshot,
}

pub(crate) fn run(globals: &Globals, command: PlatformCommand) -> Result<ExitCode> {
    match command {
        PlatformCommand::Capabilities => print_result(unone_engine::platform_capabilities(), globals.json),
        PlatformCommand::Snapshot => print_result(capabilities::snapshot(&globals.project), globals.json),
    }
}
