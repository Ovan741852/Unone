//! `game replay`: record a run, replay a recording to find what changed,
//! and the isolated scenario replays.
use std::{fs, path::PathBuf, process::ExitCode};

use anyhow::Result;
use clap::Subcommand;
use unone_engine::EngineResult;

use super::{Globals, print_failure, print_result, read_input_frames};
use crate::diagnostics_replay;

#[derive(Debug, Subcommand)]
pub(crate) enum ReplayCommand {
    /// Embedded usage, schemas and Luau adapter example (no source checkout needed).
    Describe,
    /// Content fingerprints for the current headless project and executable.
    Fingerprint,
    /// Isolated, version-checked scenario replay. Request never changes the source capture.
    Scenario {
        #[arg(long)]
        request: PathBuf,
    },
    #[command(hide = true)]
    ScenarioWorker {
        #[arg(long)]
        request: PathBuf,
        #[arg(long)]
        output: PathBuf,
        #[arg(long)]
        timeout_ms: u64,
    },
    /// Run the project and write every frame to a recording file.
    Record {
        #[arg(long)]
        output: PathBuf,
        #[arg(long, default_value_t = 60)]
        frames: u64,
        #[arg(long, default_value_t = 42)]
        seed: u64,
        #[arg(long)]
        input_sequence: Option<PathBuf>,
    },
    /// Replay a recording against the project as it is now.
    Diff {
        #[arg(long)]
        baseline: PathBuf,
    },
}

pub(crate) fn run(globals: &Globals, command: ReplayCommand) -> Result<ExitCode> {
    match command {
        ReplayCommand::Describe => print_result(EngineResult::success(diagnostics_replay::describe()), globals.json),
        ReplayCommand::Fingerprint => print_result(diagnostics_replay::fingerprint_result(&globals.project), globals.json),
        ReplayCommand::Scenario { request } => print_result(diagnostics_replay::run(&globals.project, &request), globals.json),
        ReplayCommand::ScenarioWorker { request, output, timeout_ms } => {
            let report = diagnostics_replay::worker(&globals.project, &request, timeout_ms);
            fs::write(output, serde_json::to_vec(&report)?)?;
            Ok(ExitCode::SUCCESS)
        }
        ReplayCommand::Record { output, frames, seed, input_sequence } => record(globals, output, frames, seed, input_sequence),
        ReplayCommand::Diff { baseline } => diff(globals, baseline),
    }
}

/// Run the project and write the recording to `output`.
fn record(globals: &Globals, output: PathBuf, frames: u64, seed: u64, input_sequence: Option<PathBuf>) -> Result<ExitCode> {
    let sequence = match input_sequence {
        Some(path) => match read_input_frames(&path) {
            Ok(sequence) => sequence,
            Err(diagnostic) => {
                return print_failure(*diagnostic, globals.json);
            }
        },
        None => Vec::new(),
    };
    let result = unone_engine::record_run(&globals.project, frames, seed, &sequence);
    let Some(recording) = result.value.as_ref() else {
        return print_result(result, globals.json);
    };
    let text = match serde_json::to_string(recording) {
        Ok(text) => text,
        Err(error) => {
            return print_failure(
                unone_engine::Diagnostic::error("RECORDING_WRITE_FAILED", "Could not serialize the recording", error.to_string()),
                globals.json,
            );
        }
    };
    if let Some(parent) = output.parent()
        && !parent.as_os_str().is_empty()
        && let Err(error) = fs::create_dir_all(parent)
    {
        return print_failure(
            unone_engine::Diagnostic::error(
                "RECORDING_WRITE_FAILED",
                "Could not create the recording directory",
                format!("{}: {}", parent.display(), error),
            ),
            globals.json,
        );
    }
    if let Err(error) = fs::write(&output, text) {
        return print_failure(
            unone_engine::Diagnostic::error(
                "RECORDING_WRITE_FAILED",
                "Could not write the recording",
                format!("{}: {}", output.display(), error),
            ),
            globals.json,
        );
    }
    let mut summary = EngineResult::success(serde_json::json!({
        "output": output.display().to_string(),
        "frames": recording.frames,
        "seed": recording.seed,
        "observation_digest": recording.observation_digest,
    }));
    summary.effects.push(format!("recording written to {}", output.display()));
    print_result(summary, globals.json)
}

/// Run the project again and report where it departs from the recording.
fn diff(globals: &Globals, baseline: PathBuf) -> Result<ExitCode> {
    let recording = match unone_engine::read_recording(&baseline) {
        Ok(recording) => recording,
        Err(diagnostic) => {
            return print_failure(*diagnostic, globals.json);
        }
    };
    let result = unone_engine::diff_run(&globals.project, &recording);
    if globals.json {
        return print_result(result, true);
    }
    if let Some(report) = result.value.as_ref() {
        println!("{}", unone_engine::diff_markdown(report));
    }
    for diagnostic in &result.diagnostics {
        eprintln!("{}: {}", diagnostic.code, diagnostic.explanation);
    }
    Ok(if result.ok { ExitCode::SUCCESS } else { ExitCode::from(1) })
}
