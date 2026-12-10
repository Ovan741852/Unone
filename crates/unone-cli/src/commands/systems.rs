//! `game systems`: list, search and switch the engine systems a project runs.
use std::process::ExitCode;

use anyhow::Result;
use clap::Subcommand;

use super::{Globals, print_result};
use unone_engine::{EngineResult, inspect_systems, search_systems, set_system};

#[derive(Debug, Subcommand)]
pub(crate) enum SystemsCommand {
    /// Report every declared engine system and whether this project runs it.
    List,
    /// Find systems by meaning, for example "物理" or "存檔".
    Search { meaning: String },
    /// Turn one system on or off in project.unone.json.
    Set {
        #[arg(long, help = "System id, for example physics2d")]
        id: String,
        #[arg(
            long,
            action = clap::ArgAction::Set,
            help = "true to enable, false to disable"
        )]
        enabled: bool,
    },
}

pub(crate) fn run(globals: &Globals, command: SystemsCommand) -> Result<ExitCode> {
    match command {
        SystemsCommand::List => print_result(inspect_systems(&globals.project), globals.json),
        SystemsCommand::Search { meaning } => {
            let matches = search_systems(&meaning);
            let mut result = EngineResult::success(unone_engine::SystemSearchReport {
                query: meaning,
                matches,
            });
            if result
                .value
                .as_ref()
                .is_some_and(|report| report.matches.is_empty())
            {
                result.diagnostics.push(unone_engine::Diagnostic::warning(
                    "SYSTEM_SEARCH_EMPTY",
                    "No system matched",
                    "Try a different purpose keyword, or run game systems list for the complete list.",
                ));
            }
            print_result(result, globals.json)
        }
        SystemsCommand::Set { id, enabled } => {
            print_result(set_system(&globals.project, &id, enabled), globals.json)
        }
    }
}
