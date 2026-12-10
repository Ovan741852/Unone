//! The commands that run the game headless: check, run, test, observe,
//! perf, and a particle definition sampled at a frame.
use std::{fs, path::PathBuf, process::ExitCode};

use anyhow::Result;
use unone_engine::{EngineResult, EngineRuntime, InputFrame, TestSelection, Vec3};

use super::{Globals, print_failure, print_result, read_input_frames};
use crate::test_runs;

pub(crate) fn check(globals: &Globals, types: bool) -> Result<ExitCode> {
    let result = if types {
        EngineRuntime::check_with_types(&globals.project)
    } else {
        EngineRuntime::check(&globals.project)
    };
    print_result(result, globals.json)
}

pub(crate) fn run(
    globals: &Globals,
    frames: u64,
    seed: u64,
    action: Option<String>,
    input_sequence: Option<PathBuf>,
) -> Result<ExitCode> {
    let mut runtime = match EngineRuntime::load_with_seed(&globals.project, seed) {
        Ok(runtime) => runtime,
        Err(diagnostic) => {
            return print_failure(*diagnostic, globals.json);
        }
    };
    if let Some(path) = input_sequence {
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) => {
                return print_failure(unone_engine::Diagnostic::error(
                    "INPUT_SEQUENCE_READ_FAILED",
                    "Could not read the input sequence",
                    format!("{}: {}", path.display(), error),
                ), globals.json);
            }
        };
        let sequence: Vec<InputFrame> = match serde_json::from_str(&text) {
            Ok(sequence) => sequence,
            Err(error) => {
                return print_failure(unone_engine::Diagnostic::error(
                    "INPUT_SEQUENCE_INVALID",
                    "The input sequence is not a valid JSON array of input frames",
                    format!("{}: {}", path.display(), error),
                ), globals.json);
            }
        };
        let result = runtime.run_with_input_sequence(frames, seed, &sequence);
        print_result(runtime.reviewed(result), globals.json)
    } else {
        if let Some(action) = action {
            runtime.set_input(action, true);
        }
        let result = runtime.run(frames, seed);
        print_result(runtime.reviewed(result), globals.json)
    }
}

/// The chosen tests: listed, run here, or spread over `jobs` worker processes.
pub(crate) fn test(globals: &Globals, selection: TestSelection, jobs: usize, list: bool) -> Result<ExitCode> {
    // A worker of --jobs (given --file) leaves the times and the memory to the run that started it.
    let worker = !selection.files.is_empty();
    if list {
        return print_result(EngineRuntime::list_tests(&globals.project, &selection), globals.json);
    }
    let jobs = test_runs::workers(jobs);
    let result = if jobs > 1 {
        test_runs::run(&globals.project, globals.sdk.as_deref(), &selection, jobs)
    } else if worker {
        EngineRuntime::run_tests_with(&globals.project, &selection)
    } else {
        test_runs::run_here(&globals.project, &selection)
    };
    let passed = result.ok
        && result
            .value
            .as_ref()
            .map(|report| report.passed)
            .unwrap_or(false);
    let code = print_result(result, globals.json)?;
    Ok(if passed { code } else { ExitCode::from(1) })
}

pub(crate) fn observe(globals: &Globals) -> Result<ExitCode> {
    let runtime = match EngineRuntime::load(&globals.project) {
        Ok(runtime) => runtime,
        Err(diagnostic) => {
            return print_failure(*diagnostic, globals.json);
        }
    };
    print_result(EngineResult::success(runtime.observe()), globals.json)
}

pub(crate) fn perf(globals: &Globals, frames: u64, seed: u64, input_sequence: Option<PathBuf>) -> Result<ExitCode> {
    let mut runtime = match EngineRuntime::load_with_seed(&globals.project, seed) {
        Ok(runtime) => runtime,
        Err(diagnostic) => {
            return print_failure(*diagnostic, globals.json);
        }
    };
    // A profile should measure what a host actually pays, including
    // handing the observation across the boundary. Only this command
    // asks for it, so `run` and `test` stay free of it.
    runtime.measure_serialization(true);
    let run = match input_sequence {
        Some(path) => {
            let sequence = match read_input_frames(&path) {
                Ok(sequence) => sequence,
                Err(diagnostic) => return print_failure(*diagnostic, globals.json),
            };
            runtime.run_with_input_sequence(frames, seed, &sequence)
        }
        None => runtime.run(frames, seed),
    };
    let Some(report) = run.value.as_ref() else {
        return print_result(run, globals.json);
    };
    // The project's targets: a warning for each one missed, naming where the time goes.
    let review = runtime.performance_review(&report.performance, unone_engine::PerformanceReview::Measure);
    if globals.json {
        let mut result = EngineResult::success(report.performance.clone());
        result.diagnostics = run.diagnostics;
        result.diagnostics.extend(review);
        return print_result(result, true);
    }
    println!(
        "{}",
        unone_engine::performance_markdown(&report.performance)
    );
    if !review.is_empty() {
        println!("## Targets\n");
        for diagnostic in &review {
            println!("- {}: {}\n  {}", diagnostic.code, diagnostic.summary, diagnostic.explanation);
            for action in &diagnostic.suggested_actions {
                println!("  next: {}", action.description);
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

pub(crate) fn particle(globals: &Globals, file: PathBuf, frame: u64, seed: u64) -> Result<ExitCode> {
    let definition: unone_engine::ParticleDefinition =
        serde_json::from_slice(&fs::read(file)?)?;
    let samples = definition
        .sample(seed, frame, Vec3::default())
        .map_err(|e| anyhow::anyhow!(e))?;
    print_result(EngineResult::success(samples), globals.json)
}
