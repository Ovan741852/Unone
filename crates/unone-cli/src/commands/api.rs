//! `game api`: search and describe the Engine API, and write its Luau type
//! contract.
use std::{fs, path::PathBuf, process::ExitCode};

use anyhow::Result;
use clap::Subcommand;

use super::{Globals, print_failure, print_result};
use std::io::Write;

use unone_engine::{EngineResult, api_describe, api_search_result};

#[derive(Debug, Subcommand)]
pub(crate) enum ApiCommand {
    /// Search public engine APIs by meaning; `game api search ""` lists the complete public API index.
    Search {
        #[arg(help = "Natural-language intent; use \"\" to list the complete public engine API index")]
        meaning: String,
    },
    Describe {
        name: String,
    },
    /// Print canonical Luau types, write a contract file, or refresh an explicitly marked script block.
    Typings {
        #[arg(
            long,
            conflicts_with = "update_script",
            help = "Write the type contract to a new file; use --update-script for existing game scripts"
        )]
        output: Option<PathBuf>,
        #[arg(
            long,
            conflicts_with = "output",
            help = "Refresh exactly one marked API type block in this existing project-relative script"
        )]
        update_script: Option<String>,
    },
}

pub(crate) fn run(globals: &Globals, command: ApiCommand) -> Result<ExitCode> {
    match command {
        ApiCommand::Search { meaning } => print_result(api_search_result(&globals.project, &meaning), globals.json),
        ApiCommand::Typings { output, update_script } => typings(globals, output, update_script),
        ApiCommand::Describe { name } => match api_describe(&name) {
            Some(descriptor) => print_result(EngineResult::success(descriptor), globals.json),
            None => print_failure(
                unone_engine::Diagnostic::error(
                    "API_NOT_FOUND",
                    "No such Engine API",
                    format!("The public API has no '{}'; run game api search <meaning> to see available capabilities.", name),
                ),
                globals.json,
            ),
        },
    }
}

/// Print the Luau type contract, write it to a new file, or refresh the
/// marked block of a game script.
fn typings(globals: &Globals, output: Option<PathBuf>, update_script: Option<String>) -> Result<ExitCode> {
    if let Some(script) = update_script {
        return print_result(unone_engine::update_api_typings(&globals.project, &script), globals.json);
    }
    let types = unone_engine::api_typings();
    let Some(path) = output else {
        if globals.json {
            return print_result(EngineResult::success(serde_json::json!({"typings": types})), true);
        }
        println!("{types}");
        return Ok(ExitCode::SUCCESS);
    };
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
        && let Err(error) = fs::create_dir_all(parent)
    {
        return print_failure(
            unone_engine::Diagnostic::error(
                "API_TYPINGS_WRITE_FAILED",
                "Could not create the type contract output directory",
                format!("{}: {}", parent.display(), error),
            ),
            globals.json,
        );
    }
    let write_result =
        fs::OpenOptions::new().write(true).create_new(true).open(&path).and_then(|mut file| file.write_all(types.as_bytes()));
    if let Err(error) = write_result {
        return print_failure(
            unone_engine::Diagnostic::error(
                if error.kind() == std::io::ErrorKind::AlreadyExists { "API_TYPINGS_OUTPUT_EXISTS" } else { "API_TYPINGS_WRITE_FAILED" },
                "Could not write the type contract",
                format!(
                    "{}: {}. Output must be a new file; use --update-script to refresh a marked game script without replacing gameplay.",
                    path.display(),
                    error
                ),
            ),
            globals.json,
        );
    }
    let mut result = EngineResult::success(serde_json::json!({
        "output": path.display().to_string(),
        "bytes": types.len(),
    }));
    result.effects.push(format!("engine type contract written to {}", path.display()));
    print_result(result, globals.json)
}
