//! `game schema`: a structural JSON Schema generated from the runtime's Rust types.
use std::{fs, path::PathBuf, process::ExitCode};

use anyhow::Result;
use unone_engine::EngineResult;

use super::{Globals, print_failure, print_result};

pub(crate) fn run(globals: &Globals, name: String, output: Option<PathBuf>) -> Result<ExitCode> {
    let Some(schema) = unone_engine::contract_schema(&name) else {
        return print_failure(unone_engine::Diagnostic::error(
            "SCHEMA_UNKNOWN",
            "Unknown schema",
            format!("Choose one of: {}", unone_engine::SCHEMA_NAMES.join(", ")),
        ), globals.json);
    };
    if let Some(path) = output {
        fs::write(
            &path,
            format!("{}\n", serde_json::to_string_pretty(&schema)?),
        )?;
        print_result(
            EngineResult::success(serde_json::json!({"schema":name,"output":path})),
            globals.json,
        )
    } else {
        print_result(EngineResult::success(schema), globals.json)
    }
}
