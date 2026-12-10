//! Running the game: the persistent developer session, the contract check, headless
//! frames, the deterministic tests and the initial observation.
use std::{ops::RangeInclusive, path::Path};

use serde_json::{Value, json};
use unone_engine::{Diagnostic, EngineResult, EngineRuntime, InputFrame};

use super::{Hints, ToolHandler, ToolSpec, object_schema};
use crate::mcp::arguments::{
    ToolReply, optional_bool, optional_string, optional_string_array, optional_u64,
    optional_u64_in, tool_result,
};

/// Rollback ticks, as the test schema advertises, its handler enforces and
/// `game test --rollback` accepts.
const TEST_ROLLBACK: RangeInclusive<u64> = 1..=64;

pub(super) static SESSION: ToolSpec = ToolSpec {
    name: "unone_session",
    title: "Control, observe and diagnose a persistent developer session",
    description: "Open one headless runtime per connection. Snapshot selects stable entity/UI ids and JSON pointers. Step applies keyboard/pointer input for 1..600 deterministic ticks. Journal reads bounded history; watch polls incremental filtered changes without ticking (use next_cursor, honor lost_events). Enact previews or atomically applies transient typed edits between ticks using expected_revision; it never saves authoring files. Perf exposes measured runtime phase costs, counts and memory for AI analysis, not an automatic bottleneck verdict; rendering/transport are excluded. Recording exports inputs/edits and expected digests; replay reruns them independently and reports the first divergence. A script failure freezes mutations but preserves inspection and recording. Close releases the session. This does not attach to a separately running browser/native preview.",
    input_schema: unone_engine::developer_request_schema,
    hints: Hints::WRITES,
    handler: ToolHandler::Session,
};

pub(super) static CHECK: ToolSpec = ToolSpec {
    name: "unone_check",
    title: "Check Luau project",
    description: "Run the project contract check; set types=true to also run the pinned official luau-analyze adapter.",
    input_schema: || {
        object_schema(json!({
            "properties": {
                "types": {"type": "boolean", "default": false}
            }
        }))
    },
    hints: Hints::READ_ONLY,
    handler: ToolHandler::Project(check),
};

pub(super) static RUN: ToolSpec = ToolSpec {
    name: "unone_run",
    title: "Run deterministic game frames",
    description: "Run the current project headlessly and return world state, semantic trace, diagnostics, and observation_digest. Use input_sequence for explicit actions and world-space pointer replay.",
    input_schema: || {
        object_schema(json!({
            "properties": {
                "frames": {"type": "integer", "minimum": 0, "default": 60},
                "seed": {"type": "integer", "minimum": 0, "default": 42},
                "action": {"type": "string", "description": "One semantic action held for the run."},
                "input_sequence": {
                    "type": "array",
                    "description": "Per-frame objects with actions and optional world-space pointer.",
                    "items": {"type": "object"}
                }
            }
        }))
    },
    hints: Hints::READ_ONLY,
    handler: ToolHandler::Project(run),
};

pub(super) static TEST: ToolSpec = ToolSpec {
    name: "unone_test",
    title: "Run game tests",
    description: "Run the project's deterministic test manifests and return every case, failure, digest, and semantic diagnostic.",
    input_schema: || {
        object_schema(json!({
            "properties": {
                "filter": {
                    "type": "array",
                    "description": "Only tests whose name or project-relative path contains one of these texts; omitted runs every test.",
                    "items": {"type": "string"}
                },
                "rollback": {
                    "type": "integer",
                    "minimum": TEST_ROLLBACK.start(),
                    "maximum": TEST_ROLLBACK.end(),
                    "description": "Roll each test back this many ticks before every tick (checkpoint, predicted input, restore) and fail where it differs from the straight run; see docs/rollback.md."
                }
            }
        }))
    },
    hints: Hints::READ_ONLY,
    handler: ToolHandler::Project(test),
};

pub(super) static OBSERVE: ToolSpec = ToolSpec {
    name: "unone_observe",
    title: "Observe initial world",
    description: "Load the project and return the initial semantic world snapshot. Use run for a post-simulation observation.",
    input_schema: || object_schema(json!({})),
    hints: Hints::READ_ONLY,
    handler: ToolHandler::Project(observe),
};

fn check(project: &Path, arguments: &Value) -> ToolReply {
    let types = optional_bool(arguments, "types", false)?;
    Ok(tool_result(if types {
        EngineRuntime::check_with_types(project)
    } else {
        EngineRuntime::check(project)
    }))
}

fn run(project: &Path, arguments: &Value) -> ToolReply {
    let frames = optional_u64(arguments, "frames", 60)?;
    let seed = optional_u64(arguments, "seed", 42)?;
    let action = optional_string(arguments, "action")?;
    let input_sequence = match arguments.get("input_sequence") {
        None => None,
        Some(value) => match serde_json::from_value::<Vec<InputFrame>>(value.clone()) {
            Ok(sequence) => Some(sequence),
            Err(error) => {
                return Err(Box::new(Diagnostic::error(
                    "INPUT_SEQUENCE_INVALID",
                    "input_sequence is not a valid array of input frames",
                    error.to_string(),
                )));
            }
        },
    };
    if action.is_some() && input_sequence.is_some() {
        return Err(Box::new(Diagnostic::error(
            "MCP_ARGUMENT_CONFLICT",
            "Tool arguments conflict",
            "arguments.action and arguments.input_sequence cannot both be provided; choose one input mode.",
        )));
    }

    let mut runtime = match EngineRuntime::load_with_seed(project, seed) {
        Ok(runtime) => runtime,
        Err(diagnostic) => return Ok(tool_result(EngineResult::<Value>::failure(*diagnostic))),
    };
    if let Some(sequence) = input_sequence {
        let result = runtime.run_with_input_sequence(frames, seed, &sequence);
        return Ok(tool_result(runtime.reviewed(result)));
    }
    if let Some(action) = action {
        runtime.set_input(action, true);
    }
    let result = runtime.run(frames, seed);
    Ok(tool_result(runtime.reviewed(result)))
}

fn test(project: &Path, arguments: &Value) -> ToolReply {
    let filters = optional_string_array(arguments, "filter")?;
    // Omitted means no rollback; 0 is out of range, as it is for the CLI.
    let rollback = match arguments.get("rollback") {
        None => None,
        Some(_) => Some(optional_u64_in(arguments, "rollback", 1, TEST_ROLLBACK)? as u32),
    };
    Ok(tool_result(EngineRuntime::run_tests_with(
        project,
        &unone_engine::TestSelection {
            filters,
            rollback,
            ..Default::default()
        },
    )))
}

fn observe(project: &Path, _arguments: &Value) -> ToolReply {
    Ok(match EngineRuntime::load(project) {
        Ok(runtime) => tool_result(EngineResult::success(runtime.observe())),
        Err(diagnostic) => tool_result(EngineResult::<Value>::failure(*diagnostic)),
    })
}
