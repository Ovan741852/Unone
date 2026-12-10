//! `game plugin`: discover, test and call optional AI-facing plugins.
use std::{fs, path::PathBuf, process::ExitCode};

use anyhow::Result;
use clap::Subcommand;

use super::{Globals, print_failure, print_result};
use crate::plugins;

#[derive(Debug, Subcommand)]
pub(crate) enum PluginCommand {
    /// List plugins visible to this project and engine package.
    List,
    /// Inspect one plugin manifest and its AI-facing tools.
    Inspect {
        #[arg(long, help = "Plugin id, for example org.unone.blender")]
        id: String,
    },
    /// Run a plugin's deterministic self-test.
    Test {
        #[arg(long, help = "Plugin id, for example org.unone.blender")]
        id: String,
    },
    /// Call one plugin tool with a JSON object from a file.
    Call {
        #[arg(long, help = "Plugin id")]
        id: String,
        #[arg(long, help = "Tool name declared by the plugin")]
        tool: String,
        #[arg(long, help = "JSON input file; omitted input is {}")]
        input: Option<PathBuf>,
    },
}

pub(crate) fn run(globals: &Globals, command: PluginCommand) -> Result<ExitCode> {
    match command {
        PluginCommand::List => print_result(plugins::list(&globals.project), globals.json),
        PluginCommand::Inspect { id } => {
            print_result(plugins::inspect(&globals.project, &id), globals.json)
        }
        PluginCommand::Test { id } => print_result(plugins::test(&globals.project, &id), globals.json),
        PluginCommand::Call { id, tool, input } => {
            let input = match input {
                Some(path) => match fs::read_to_string(&path)
                    .map_err(|error| format!("{}: {}", path.display(), error))
                    .and_then(|text| {
                        serde_json::from_str::<serde_json::Value>(&text)
                            .map_err(|error| format!("{}: {}", path.display(), error))
                    }) {
                    Ok(value) => value,
                    Err(error) => {
                        return print_failure(unone_engine::Diagnostic::error(
                            "PLUGIN_INPUT_INVALID",
                            "The plugin input is not valid JSON",
                            error,
                        ), globals.json);
                    }
                },
                None => serde_json::json!({}),
            };
            print_result(plugins::call(&globals.project, &id, &tool, input), globals.json)
        }
    }
}
