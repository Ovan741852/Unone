//! The project itself: configuration, scaffold, content sync, preview readiness and the
//! engine systems a project turns on or off.
use std::path::Path;

use serde_json::{Value, json};
use unone_engine::{
    EngineResult, init_project, inspect_project, inspect_systems, search_systems, set_system,
};

use super::{Hints, ToolHandler, ToolSpec, object_schema};
use crate::mcp::arguments::{
    ToolReply, optional_bool, optional_string, required_bool, required_string, tool_result,
};

pub(super) static INSPECT: ToolSpec = ToolSpec {
    name: "unone_project_inspect",
    title: "Inspect project",
    description: "Read the current Unone project configuration, entry script, scene, tests, and bundle configuration. No files are modified.",
    input_schema: || object_schema(json!({})),
    hints: Hints::READ_ONLY,
    handler: ToolHandler::Project(inspect),
};

pub(super) static SYNC: ToolSpec = ToolSpec {
    name: "unone_project_sync",
    title: "Synchronize project content",
    description: "Run the engine-owned pack → verify → bundle activation workflow as one operation. The result preserves pack, verify, and activation reports; a failed verify never activates a new generation. This does not install plugins, contact a network, or execute arbitrary commands.",
    input_schema: || object_schema(json!({})),
    hints: Hints::WRITES,
    handler: ToolHandler::Project(sync),
};

pub(super) static PREPARE_INSPECT: ToolSpec = ToolSpec {
    name: "unone_project_prepare_inspect",
    title: "Inspect preview target readiness",
    description: "Target/runtime/system/presentation preflight for the Web or Windows project-prepare handoff. It never packs, activates, exports, or creates an output directory; like every project reader it only refreshes out-of-date declared imports. Use project prepare after this check when a new generation is authorized.",
    input_schema: || {
        object_schema(json!({
            "properties": {
                "target": {"type": "string", "enum": ["web", "windows"]},
                "runtime_id": {"type": "string", "description": "Optional trusted SDK runtime id."},
                "development": {"type": "boolean", "default": false}
            },
            "required": ["target"]
        }))
    },
    hints: Hints::READ_ONLY,
    handler: ToolHandler::Project(prepare_inspect),
};

pub(super) static INIT: ToolSpec = ToolSpec {
    name: "unone_project_init",
    title: "Initialize project scaffold",
    description: "Create a seven-file official-player starter: project config, strict Luau script, scene with declarative particles, player presentation, authoring instructions, and idle/input tests. Root must be new or truly empty, including no .git or plan file; links and parent traversal are rejected. May create missing parent directories. Returns actual files/effects and next actions for the unmodified starter; no implicit pack/install. Partial failure reports created files/directories without deleting them; retry does not resume or overwrite. Starter tests are not game acceptance.",
    input_schema: || {
        object_schema(json!({
            "properties": {
                "name": {"type": "string", "description": "Project name written to project.unone.json."}
            },
            "required": ["name"]
        }))
    },
    hints: Hints::WRITES,
    handler: ToolHandler::Project(init),
};

pub(super) static SYSTEMS_LIST: ToolSpec = ToolSpec {
    name: "unone_systems_list",
    title: "List engine systems",
    description: "Report every engine system, whether this project runs it, and whether that came from the project config or the engine default. Use it before assuming a capability exists: a system marked not_implemented has a contract but no engine or host implementation.",
    input_schema: || object_schema(json!({"properties": {}})),
    hints: Hints::READ_ONLY,
    handler: ToolHandler::Project(systems_list),
};

pub(super) static SYSTEMS_SEARCH: ToolSpec = ToolSpec {
    name: "unone_systems_search",
    title: "Search engine systems",
    description: "Find systems by meaning, for example 物理 or 存檔, so a game can decide what it does not need. Returns what each system provides, what disabling it changes, and when a game would disable it.",
    input_schema: || {
        object_schema(json!({
            "properties": {
                "meaning": {"type": "string", "description": "What the game needs or wants to drop."}
            },
            "required": ["meaning"]
        }))
    },
    hints: Hints::READ_ONLY,
    handler: ToolHandler::Project(systems_search),
};

pub(super) static SYSTEMS_SET: ToolSpec = ToolSpec {
    name: "unone_systems_set",
    title: "Switch an engine system",
    description: "Turn one system on or off in the game's own project.unone.json. Unknown ids, systems the runtime requires, and systems with no implementation are rejected with a semantic error instead of being written silently.",
    input_schema: || {
        object_schema(json!({
            "properties": {
                "id": {"type": "string", "description": "System id, for example physics2d."},
                "enabled": {"type": "boolean", "description": "true to enable, false to disable."}
            },
            "required": ["id", "enabled"]
        }))
    },
    hints: Hints::WRITES,
    handler: ToolHandler::Project(systems_set),
};

fn inspect(project: &Path, _arguments: &Value) -> ToolReply {
    Ok(tool_result(inspect_project(project)))
}

fn sync(project: &Path, _arguments: &Value) -> ToolReply {
    Ok(tool_result(crate::sync::sync_project(project)))
}

fn prepare_inspect(project: &Path, arguments: &Value) -> ToolReply {
    let target = required_string(arguments, "target")?;
    let runtime_id = optional_string(arguments, "runtime_id")?;
    let development = optional_bool(arguments, "development", false)?;
    Ok(tool_result(crate::prepare::project_preflight(
        project,
        None,
        &target,
        runtime_id.as_deref(),
        development,
    )))
}

fn init(project: &Path, arguments: &Value) -> ToolReply {
    let name = required_string(arguments, "name")?;
    Ok(tool_result(init_project(project, &name)))
}

fn systems_list(project: &Path, _arguments: &Value) -> ToolReply {
    Ok(tool_result(inspect_systems(project)))
}

fn systems_search(_project: &Path, arguments: &Value) -> ToolReply {
    let meaning = required_string(arguments, "meaning")?;
    let matches = search_systems(&meaning);
    Ok(tool_result(EngineResult::success(
        unone_engine::SystemSearchReport {
            query: meaning,
            matches,
        },
    )))
}

fn systems_set(project: &Path, arguments: &Value) -> ToolReply {
    let id = required_string(arguments, "id")?;
    let enabled = required_bool(arguments, "enabled")?;
    Ok(tool_result(set_system(project, &id, enabled)))
}
