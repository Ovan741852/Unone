//! Gates and evidence about a game: every gate at once, frame cost, recorded-run
//! differences, versioned replay scenarios and the UI drawn as text.
use std::{ops::RangeInclusive, path::Path};

use serde_json::{Value, json};
use unone_engine::{Diagnostic, EngineResult, EngineRuntime, LayoutReport};

use super::{Hints, ToolHandler, ToolSpec, object_schema};
use crate::mcp::arguments::{
    ToolReply, optional_bool, optional_string, optional_u64, optional_u64_in, required_string,
    tool_result,
};

/// The bounds the schemas below advertise and the handlers enforce.
const PERF_FRAMES: RangeInclusive<u64> = 1..=u64::MAX;
const PREVIEW_COLS: RangeInclusive<u64> = 16..=400;
const PREVIEW_ROWS: RangeInclusive<u64> = 8..=200;

pub(super) static VERIFY: ToolSpec = ToolSpec {
    name: "unone_verify",
    title: "Run every gate",
    description: "Run all four gates a game must pass — Luau types, strict asset declarations, screen layout structure, and the deterministic tests — and return one verdict with what each step found. Every step runs even after one fails, so a caller sees the whole picture instead of only the first break. Each step names the single command that reproduces it. Prefer this over running the gates one at a time.",
    input_schema: || object_schema(json!({"properties": {}})),
    hints: Hints::READ_ONLY,
    handler: ToolHandler::Project(verify),
};

pub(super) static PERF: ToolSpec = ToolSpec {
    name: "unone_perf",
    title: "Measure frame cost",
    description: "Run the project and report where a frame's time goes: script, physics and observe phases with their share, mean/median/p95 frame time, the slowest frames with the game spans each ran, how many frames missed the fixed timestep budget, the Luau heap size, and what a frame contained. Timings are wall clock and never enter the observation digest, so measuring cannot change what a run means. The engine does not guess what fast enough is: with targets declared in project.unone.json `performance` it warns for each one missed (PERF_*_OVER_TARGET) and names the phase and game spans to start with; without them it warns that none are declared (PERF_TARGETS_UNDECLARED).",
    input_schema: || {
        object_schema(json!({
            "properties": {
                "frames": {"type": "integer", "minimum": PERF_FRAMES.start(), "default": 600, "description": "Frames to measure; more frames make the percentiles meaningful."},
                "seed": {"type": "integer", "minimum": 0, "default": 42}
            }
        }))
    },
    hints: Hints::READ_ONLY,
    handler: ToolHandler::Project(perf),
};

pub(super) static REPLAY_DIFF: ToolSpec = ToolSpec {
    name: "unone_replay_diff",
    title: "Find what a change altered",
    description: "Replay a recording made by `game replay record` against the project as it is now, and report the first frame that stops matching plus every field that differs there, as dotted paths into the observation. A changed digest only says something differs; this says which frame and which field. Recordings hold no wall-clock timing, so a slower machine never shows up as a difference.",
    input_schema: || {
        object_schema(json!({
            "properties": {
                "baseline": {"type": "string", "description": "Path to a recording file written by game replay record."}
            },
            "required": ["baseline"]
        }))
    },
    hints: Hints::READ_ONLY,
    handler: ToolHandler::Project(replay_diff),
};

pub(super) static UI_PREVIEW: ToolSpec = ToolSpec {
    name: "unone_ui_preview",
    title: "Draw the UI as text",
    description: "Run the project, then draw the published UI tree as a character grid and report structural layout problems: nodes that overlap, and text that cannot fit the box it declares. An AI author cannot see the screen, and every other gate passes while controls sit on top of each other, so read this before claiming a screen is done. It reports structure only and says nothing about whether the screen looks good. Set strict=true for a failing gate.",
    input_schema: || {
        object_schema(json!({
            "properties": {
                "frames": {"type": "integer", "minimum": 0, "default": 1, "description": "Frames to run before drawing."},
                "seed": {"type": "integer", "minimum": 0, "default": 42},
                "cols": {"type": "integer", "minimum": PREVIEW_COLS.start(), "maximum": PREVIEW_COLS.end(), "description": "Grid columns; defaults to 96."},
                "rows": {"type": "integer", "minimum": PREVIEW_ROWS.start(), "maximum": PREVIEW_ROWS.end(), "description": "Grid rows; defaults to 48."},
                "strict": {"type": "boolean", "default": false, "description": "Turn layout findings into ok=false."},
                "save_fixture": {"type":"string","description":"Tool-only project-relative JSON save restored before Game.start; never exported."}
                ,"overlap_policy":{"type":"object","description":"version:1, screens:{screen:[{behind,front,reason}]}; only earlier background images or panels may be exempted."}
            }
        }))
    },
    hints: Hints::READ_ONLY,
    handler: ToolHandler::Project(ui_preview_tool),
};

pub(super) static REPLAY_FINGERPRINT: ToolSpec = ToolSpec {
    name: "unone_replay_fingerprint",
    title: "Fingerprint headless replay target",
    description: "Hash a private snapshot of declared project assets and Luau sources plus the actual CLI binary. Use this explicit target for replay scenario; no game execution.",
    input_schema: || object_schema(json!({"properties":{}})),
    hints: Hints::READ_ONLY,
    handler: ToolHandler::Project(replay_fingerprint),
};

pub(super) static REPLAY_DESCRIBE: ToolSpec = ToolSpec {
    name: "unone_replay_describe",
    title: "Learn the replay contract",
    description: "Return embedded usage, reproduction/result schemas and a real Luau adapter example. No repository checkout or Viewer required.",
    input_schema: || object_schema(json!({"properties":{}})),
    hints: Hints::READ_ONLY,
    handler: ToolHandler::Project(replay_describe),
};

pub(super) static REPLAY_SCENARIO: ToolSpec = ToolSpec {
    name: "unone_replay_scenario",
    title: "Replay a versioned scenario",
    description: "Run a request JSON in an isolated worker. Checks fingerprints, offline scenario schema and complete inputs; returns reproduced/not_reproduced/incompatible/incomplete/execution_failed plus independent regression verdicts, profiler and optional memory samples. Headless start captures only; no checkpoint restoration. Does not change source capture or production save.",
    input_schema: || {
        object_schema(
            json!({"properties":{"request":{"type":"string","description":"Path to request JSON; see docs/diagnostics-replay.md"}},"required":["request"]}),
        )
    },
    hints: Hints::READ_ONLY,
    handler: ToolHandler::Project(replay_scenario),
};

fn verify(project: &Path, _arguments: &Value) -> ToolReply {
    Ok(tool_result(unone_engine::verify(project)))
}

fn perf(project: &Path, arguments: &Value) -> ToolReply {
    let frames = optional_u64_in(arguments, "frames", 600, PERF_FRAMES)?;
    let seed = optional_u64(arguments, "seed", 42)?;
    let mut runtime = match EngineRuntime::load_with_seed(project, seed) {
        Ok(runtime) => runtime,
        Err(diagnostic) => return Ok(tool_result(EngineResult::<Value>::failure(*diagnostic))),
    };
    let run = runtime.run(frames, seed);
    Ok(match run.value {
        Some(report) => {
            let review = runtime.performance_review(
                &report.performance,
                unone_engine::PerformanceReview::Measure,
            );
            let mut result = EngineResult::success(report.performance);
            result.diagnostics = run.diagnostics;
            result.diagnostics.extend(review);
            tool_result(result)
        }
        None => {
            let mut result = EngineResult::<Value>::failure(Diagnostic::error(
                "PERF_RUN_FAILED",
                "The requested frames did not complete, so no measurement is available",
                "Use game run or game verify to find the runtime problem first.",
            ));
            result.diagnostics.extend(run.diagnostics);
            tool_result(result)
        }
    })
}

fn replay_diff(project: &Path, arguments: &Value) -> ToolReply {
    let baseline = required_string(arguments, "baseline")?;
    Ok(match unone_engine::read_recording(Path::new(&baseline)) {
        Ok(recording) => tool_result(unone_engine::diff_run(project, &recording)),
        Err(diagnostic) => tool_result(EngineResult::<Value>::failure(*diagnostic)),
    })
}

fn replay_fingerprint(project: &Path, _arguments: &Value) -> ToolReply {
    Ok(tool_result(crate::diagnostics_replay::fingerprint_result(
        project,
    )))
}

fn replay_describe(_project: &Path, _arguments: &Value) -> ToolReply {
    Ok(tool_result(EngineResult::success(
        crate::diagnostics_replay::describe(),
    )))
}

fn replay_scenario(project: &Path, arguments: &Value) -> ToolReply {
    let path = required_string(arguments, "request")?;
    Ok(tool_result(crate::diagnostics_replay::run(
        project,
        Path::new(&path),
    )))
}

struct UiPreviewRequest<'a> {
    frames: u64,
    seed: u64,
    cols: usize,
    rows: usize,
    strict: bool,
    save_fixture: Option<String>,
    overlap_policy: Option<&'a Value>,
}

fn ui_preview_tool(project: &Path, arguments: &Value) -> ToolReply {
    // Fields are read in this order, so the first wrong argument is the one reported.
    let request = UiPreviewRequest {
        frames: optional_u64(arguments, "frames", 1)?,
        seed: optional_u64(arguments, "seed", 42)?,
        cols: optional_u64_in(arguments, "cols", unone_engine::DEFAULT_LAYOUT_COLS as u64, PREVIEW_COLS)? as usize,
        rows: optional_u64_in(arguments, "rows", unone_engine::DEFAULT_LAYOUT_ROWS as u64, PREVIEW_ROWS)? as usize,
        strict: optional_bool(arguments, "strict", false)?,
        save_fixture: optional_string(arguments, "save_fixture")?,
        overlap_policy: arguments.get("overlap_policy"),
    };
    Ok(tool_result(ui_preview(project, &request)))
}

/// Run the project and report its UI layout, so a caller can read the screen.
fn ui_preview(project: &Path, request: &UiPreviewRequest<'_>) -> EngineResult<LayoutReport> {
    let mut runtime = match EngineRuntime::load_ui_preview(
        project,
        request.seed,
        request.save_fixture.as_deref(),
    ) {
        Ok(runtime) => runtime,
        Err(diagnostic) => return EngineResult::failure(*diagnostic),
    };
    let run = runtime.run(request.frames, request.seed);
    if !run.ok {
        let mut result = EngineResult::<LayoutReport>::failure(Diagnostic::error(
            "UI_PREVIEW_RUN_FAILED",
            "The requested frames did not complete, so there is no UI tree to draw",
            "Use game run or game check to find the runtime problem first.",
        ));
        result.diagnostics.extend(run.diagnostics);
        return result;
    }
    let Some(tree) = runtime.observe().presented_ui() else {
        return EngineResult::failure(Diagnostic::error(
            "UI_TREE_NOT_PUBLISHED",
            "The game has not published a UI tree",
            format!(
                "After {} frames the observation still has no ui; the game must call api.ui.setRoot first.",
                request.frames
            ),
        ));
    };
    let mut report = unone_engine::inspect_layout(&tree, request.cols, request.rows);
    if let Some(policy) = request.overlap_policy
        && let Err(error) = unone_engine::apply_overlap_policy(&mut report, policy)
    {
        return EngineResult::failure(Diagnostic::error(
            "UI_OVERLAP_POLICY_INVALID",
            "Unsafe or stale overlap policy",
            error,
        ));
    }
    layout_result(report, request.strict)
}

/// Reports every structural finding as a diagnostic: an error that fails the result under
/// strict, otherwise a warning.
fn layout_result(report: LayoutReport, strict: bool) -> EngineResult<LayoutReport> {
    let findings = report.findings.clone();
    let mut result = EngineResult::success(report);
    for finding in &findings {
        let mut diagnostic = if strict {
            Diagnostic::error(
                finding.code.clone(),
                "The UI layout has structural findings",
                finding.detail.clone(),
            )
        } else {
            Diagnostic::warning(
                finding.code.clone(),
                "The UI layout has structural findings",
                finding.detail.clone(),
            )
        };
        diagnostic.facts = json!({"nodes": finding.nodes});
        diagnostic
            .suggested_actions
            .push(unone_engine::ActionSuggestion {
                action: "resolve_layout_finding".to_string(),
                description: finding.resolution.clone(),
                command: Some("game ui preview --strict".to_string()),
            });
        result.diagnostics.push(diagnostic);
    }
    if strict && !findings.is_empty() {
        result.ok = false;
    }
    result
}
