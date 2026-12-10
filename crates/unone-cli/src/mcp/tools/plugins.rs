//! Optional out-of-process plugins: discovery, manifests and declared tool calls.
use std::path::Path;

use serde_json::{Value, json};

use super::{Hints, ToolHandler, ToolSpec, object_schema};
use crate::mcp::arguments::{ToolReply, required_string, tool_result, wrong_type};

pub(super) static LIST: ToolSpec = ToolSpec {
    name: "unone_plugin_list",
    title: "List optional plugins",
    description: "Discover installed AI-facing plugins from the project and engine package. Plugins are optional; use their declared tools only when the capability is needed.",
    input_schema: || object_schema(json!({})),
    hints: Hints::READ_ONLY,
    handler: ToolHandler::Project(list),
};

pub(super) static INSPECT: ToolSpec = ToolSpec {
    name: "unone_plugin_inspect",
    title: "Inspect an optional plugin",
    description: "Read one plugin manifest, capabilities, permissions, and AI-facing tool schemas without starting the plugin process.",
    input_schema: || {
        object_schema(json!({
            "properties": {
                "id": {"type": "string", "description": "Plugin id, for example org.unone.blender."}
            },
            "required": ["id"]
        }))
    },
    hints: Hints::READ_ONLY,
    handler: ToolHandler::Project(inspect),
};

pub(super) static CALL: ToolSpec = ToolSpec {
    name: "unone_plugin_call",
    title: "Call an optional plugin tool",
    description: "Call one declared plugin tool through the versioned Unone plugin protocol. The plugin runs out of process and returns structured JSON; it may create staged artifacts but must not silently mutate the game.",
    input_schema: || {
        object_schema(json!({
            "properties": {
                "id": {"type": "string", "description": "Plugin id."},
                "tool": {"type": "string", "description": "Tool name from unone_plugin_inspect."},
                "input": {"type": "object", "description": "Tool-specific JSON object."}
            },
            "required": ["id", "tool"]
        }))
    },
    // The plugin is someone else's process: the engine cannot bound what it reaches.
    hints: Hints::WRITES.open_world(),
    handler: ToolHandler::Project(call),
};

fn list(project: &Path, _arguments: &Value) -> ToolReply {
    Ok(tool_result(crate::plugins::list(project)))
}

fn inspect(project: &Path, arguments: &Value) -> ToolReply {
    let id = required_string(arguments, "id")?;
    Ok(tool_result(crate::plugins::inspect(project, &id)))
}

fn call(project: &Path, arguments: &Value) -> ToolReply {
    let id = required_string(arguments, "id")?;
    let tool = required_string(arguments, "tool")?;
    let input = arguments.get("input").cloned().unwrap_or_else(|| json!({}));
    if !input.is_object() {
        return Err(wrong_type("arguments.input must be an object."));
    }
    Ok(tool_result(crate::plugins::call(
        project, &id, &tool, input,
    )))
}
