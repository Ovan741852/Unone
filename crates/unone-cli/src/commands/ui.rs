//! `game ui`: inspect the game's native UI layout headless, or import a
//! view from an HTML/CSS authoring source.
use std::{fs, path::PathBuf, process::ExitCode};

use anyhow::Result;
use clap::Subcommand;

use super::{Globals, print_failure, print_result, read_input_frames};
use anyhow::Context;
use unone_engine::{EngineResult, EngineRuntime};

use crate::sdk;

#[derive(Debug, Subcommand)]
pub(crate) enum UiCommand {
    /// Import an HTML element as native assets, layout and action regions. See import-html --help.
    #[command(disable_help_flag = true)]
    ImportHtml {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true, value_name = "IMPORTER_ARGS")]
        args: Vec<std::ffi::OsString>,
    },
    /// Check every screen declared in ui_previews for overlapping UI. Run it after changing a screen: `game verify` does not.
    Check {
        #[arg(long, help = "Check only the ui_previews entry with this name")]
        name: Option<String>,
    },
    /// Run the project, then draw the published UI tree as a character grid.
    Preview {
        #[arg(long, default_value_t = 1, help = "Frames to run before drawing")]
        frames: u64,
        #[arg(long, default_value_t = 42)]
        seed: u64,
        #[arg(long)]
        input_sequence: Option<PathBuf>,
        #[arg(long, help = "Tool-only project-relative JSON save restored before Game.start; never exported")]
        save_fixture: Option<String>,
        #[arg(long, default_value_t = unone_engine::DEFAULT_LAYOUT_COLS)]
        cols: usize,
        #[arg(long, default_value_t = unone_engine::DEFAULT_LAYOUT_ROWS)]
        rows: usize,
        #[arg(long, help = "Turn structural layout findings into a failing gate")]
        strict: bool,
        #[arg(long, help = "Explicit per-screen background-image or panel overlap intents (JSON)")]
        overlap_policy: Option<PathBuf>,
    },
}

pub(crate) fn run(globals: &Globals, command: UiCommand) -> Result<ExitCode> {
    match command {
        UiCommand::ImportHtml { args } => {
            let tool = sdk::root(globals.sdk.as_deref())?.join("tools/html-view/cli.mjs");
            anyhow::ensure!(tool.is_file(), "HTML_VIEW_TOOL_MISSING: {}", tool.display());
            let status = std::process::Command::new("node")
                .arg(&tool)
                .args(args)
                .status()
                .with_context(|| format!("Could not start Node.js for {}", tool.display()))?;
            Ok(ExitCode::from(status.code().and_then(|n| u8::try_from(n).ok()).unwrap_or(1)))
        }
        UiCommand::Check { name } => print_result(unone_engine::check_layouts(&globals.project, name.as_deref()), globals.json),
        UiCommand::Preview { frames, seed, input_sequence, save_fixture, cols, rows, strict, overlap_policy } => {
            preview(globals, PreviewOptions { frames, seed, input_sequence, save_fixture, cols, rows, strict, overlap_policy })
        }
    }
}

/// What `ui preview` was asked for.
struct PreviewOptions {
    frames: u64,
    seed: u64,
    input_sequence: Option<PathBuf>,
    save_fixture: Option<String>,
    cols: usize,
    rows: usize,
    strict: bool,
    overlap_policy: Option<PathBuf>,
}

/// Run the project, then report the published UI tree's layout and
/// structural findings.
fn preview(globals: &Globals, options: PreviewOptions) -> Result<ExitCode> {
    let PreviewOptions { frames, seed, input_sequence, save_fixture, cols, rows, strict, overlap_policy } = options;
    let mut runtime = match EngineRuntime::load_ui_preview(&globals.project, seed, save_fixture.as_deref()) {
        Ok(runtime) => runtime,
        Err(diagnostic) => {
            return print_failure(*diagnostic, globals.json);
        }
    };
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
    if !run.ok {
        return print_result(run, globals.json);
    }
    let Some(tree) = runtime.observe().presented_ui() else {
        return print_failure(
            unone_engine::Diagnostic::error(
                "UI_TREE_NOT_PUBLISHED",
                "The game has not published a UI tree",
                format!("After {frames} frames the observation still has no ui; the game must call api.ui.setRoot first."),
            ),
            globals.json,
        );
    };
    let mut report = unone_engine::inspect_layout(&tree, cols, rows);
    if let Some(path) = overlap_policy {
        let policy: serde_json::Value = serde_json::from_slice(&fs::read(path)?)?;
        if let Err(error) = unone_engine::apply_overlap_policy(&mut report, &policy) {
            return print_failure(
                unone_engine::Diagnostic::error("UI_OVERLAP_POLICY_INVALID", "Unsafe or stale overlap policy", error),
                globals.json,
            );
        }
    }
    let findings = report.findings.clone();
    let markdown = unone_engine::layout_markdown(&report);
    let mut result = EngineResult::success(report);
    result.diagnostics.extend(findings.iter().map(|finding| finding_diagnostic(finding, strict)));
    if strict && !findings.is_empty() {
        result.ok = false;
    }
    if globals.json {
        return print_result(result, true);
    }
    println!("{markdown}");
    Ok(if result.ok { ExitCode::SUCCESS } else { ExitCode::from(1) })
}

/// A layout finding as a diagnostic: an error under --strict, else a warning.
fn finding_diagnostic(finding: &unone_engine::LayoutFinding, strict: bool) -> unone_engine::Diagnostic {
    let mut diagnostic = if strict {
        unone_engine::Diagnostic::error(finding.code.clone(), "The UI layout has structural findings", finding.detail.clone())
    } else {
        unone_engine::Diagnostic::warning(finding.code.clone(), "The UI layout has structural findings", finding.detail.clone())
    };
    diagnostic.facts = serde_json::json!({"nodes": finding.nodes});
    diagnostic.suggested_actions.push(unone_engine::ActionSuggestion {
        action: "resolve_layout_finding".to_string(),
        description: finding.resolution.clone(),
        command: Some("game ui preview --strict".to_string()),
    });
    diagnostic
}
