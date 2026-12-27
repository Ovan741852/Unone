//! The CLI's commands: one module per clap group, each with its Subcommand
//! enum and a `run`; main.rs parses and dispatches. The helpers here print
//! an EngineResult the same way for every command.
use std::{
    fs,
    path::{Path, PathBuf},
    process::ExitCode,
};

use anyhow::Result;
use unone_engine::{Diagnostic, EngineResult, InputFrame};

use crate::font_subset;

pub(crate) mod api;
pub(crate) mod asset;
pub(crate) mod bundle;
pub(crate) mod export;
pub(crate) mod platform;
pub(crate) mod play;
pub(crate) mod plugin;
pub(crate) mod project;
pub(crate) mod replay;
pub(crate) mod schema;
pub(crate) mod sdk;
pub(crate) mod systems;
pub(crate) mod ui;

/// The options every command reads, given before or after the subcommand.
pub(crate) struct Globals {
    pub(crate) sdk: Option<PathBuf>,
    pub(crate) project: PathBuf,
    pub(crate) json: bool,
}

/// A successful export or SDK result, with the font-subset warnings its
/// report carries.
pub(crate) fn with_export_warnings(value: serde_json::Value) -> EngineResult<serde_json::Value> {
    let mut warnings = font_subset::diagnostics(&value);
    warnings.extend(crate::export::scene_warnings(&value));
    warnings.extend(crate::export::scene_advice(&value));
    warnings.extend(crate::export::image_plan_warning(&value));
    warnings.extend(crate::export::safe_area_warning(&value));
    warnings.extend(crate::export::native_shader_warnings(&value));
    let mut result = EngineResult::success(value);
    result.diagnostics.extend(warnings);
    result
}

/// Print a command's JSON report (with its font-subset warnings), or its
/// error as SDK_OPERATION_FAILED.
pub(crate) fn print_report(result: Result<serde_json::Value>, json: bool) -> Result<ExitCode> {
    match result {
        Ok(value) => print_result(with_export_warnings(value), json),
        Err(error) => print_result(
            EngineResult::<serde_json::Value>::failure(unone_engine::Diagnostic::error(
                "SDK_OPERATION_FAILED",
                "SDK operation failed",
                format!("{error:#}"),
            )),
            json,
        ),
    }
}

pub(crate) fn print_result<T: serde::Serialize>(result: EngineResult<T>, json: bool) -> Result<ExitCode> {
    if json {
        println!("{}", unone_engine::pretty_json(&result)?);
    } else if result.ok {
        if let Some(value) = result.value {
            println!("{}", unone_engine::pretty_json(&value)?);
        }
        for diagnostic in result.diagnostics {
            eprintln!("[{:?}] {}: {}\n{}", diagnostic.severity, diagnostic.code, diagnostic.summary, diagnostic.explanation);
        }
    } else {
        for diagnostic in &result.diagnostics {
            eprintln!("[{:?}] {}: {}\n{}", diagnostic.severity, diagnostic.code, diagnostic.summary, diagnostic.explanation);
        }
    }
    Ok(if result.ok { ExitCode::SUCCESS } else { ExitCode::from(1) })
}

/// Print a failed EngineResult carrying one diagnostic.
pub(crate) fn print_failure(diagnostic: Diagnostic, json: bool) -> Result<ExitCode> {
    print_result(EngineResult::<serde_json::Value>::failure(diagnostic), json)
}

/// Read a per-frame input sequence file.
pub(crate) fn read_input_frames(path: &Path) -> Result<Vec<InputFrame>, Box<unone_engine::Diagnostic>> {
    fs::read_to_string(path)
        .map_err(|error| format!("{}: {}", path.display(), error))
        .and_then(|text| serde_json::from_str::<Vec<InputFrame>>(&text).map_err(|error| format!("{}: {}", path.display(), error)))
        .map_err(|error| Box::new(unone_engine::Diagnostic::error("INPUT_SEQUENCE_INVALID", "Could not read the input sequence", error)))
}
