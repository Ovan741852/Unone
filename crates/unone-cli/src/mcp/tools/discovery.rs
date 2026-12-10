//! Finding what already exists before building it: platform capabilities, the find
//! search and the public engine API index.
use std::{ops::RangeInclusive, path::Path};

use serde_json::{Value, json};
use unone_engine::{
    Diagnostic, EngineResult, api_describe, api_search_result, platform_capabilities,
};

use super::{Hints, ToolHandler, ToolSpec, object_schema};
use crate::mcp::arguments::{ToolReply, optional_bool, optional_u64_in, required_string, tool_result};

/// Candidates per source, as the find schema advertises and its handler enforces.
const FIND_LIMIT: RangeInclusive<u64> = 1..=20;

pub(super) static PLATFORM_CAPABILITIES: ToolSpec = ToolSpec {
    name: "unone_platform_capabilities",
    title: "Inspect platform capabilities",
    description: "Report verified native/Web capabilities and explicitly pending host work. Do not infer a pending platform from a compile-only result.",
    input_schema: || object_schema(json!({})),
    hints: Hints::READ_ONLY,
    handler: ToolHandler::Project(capabilities),
};

pub(super) static PLATFORM_SNAPSHOT: ToolSpec = ToolSpec {
    name: "unone_platform_snapshot",
    title: "Snapshot current AI capabilities",
    description: "Aggregate the current platform, runtime, renderer, and plugin capability states with explicit verified/partial/pending status, limitations, evidence, and minimal examples. This is read-only and does not start plugins or probe a renderer.",
    input_schema: || object_schema(json!({})),
    hints: Hints::READ_ONLY,
    handler: ToolHandler::Project(snapshot),
};

pub(super) static FIND: ToolSpec = ToolSpec {
    name: "unone_find",
    title: "Find before you build",
    description: "Before writing a new system, effect, tool or integration, search everything that may already do it: engine APIs, built-in render passes (fog, AO, bloom, grade, vignette, FXAA...), systems, official runtime packages, local plugins, and the Koncrate plugin marketplace through the user's signed-in Koncrate Viewer. Any language. Read-only: nothing is installed, enabled or bought. Candidates come in the order to prefer them, each with next.argv or a note; value.sources reports each source, including whether the marketplace was reached. Pass offline=true to keep the search text on this machine.",
    input_schema: || {
        object_schema(json!({
            "properties": {
                "need": {"type": "string", "description": "What you need in plain words, such as distance fog, pinch zoom or 掃描線."},
                "offline": {"type": "boolean", "description": "Skip the marketplace; default false."},
                "limit": {"type": "integer", "minimum": FIND_LIMIT.start(), "maximum": FIND_LIMIT.end(), "description": "Candidates per source; default 5."}
            },
            "required": ["need"]
        }))
    },
    // Unless offline, the search text leaves this machine for the marketplace.
    hints: Hints::READ_ONLY.open_world(),
    handler: ToolHandler::Project(find),
};

pub(super) static API_SEARCH: ToolSpec = ToolSpec {
    name: "unone_api_search",
    title: "Search engine API by meaning",
    description: "Find the smallest public engine API matching a natural-language need. Pass meaning=\"\" to list the complete public engine API index. A non-empty no-match search remains successful and explains how to inspect primitives and systems before assuming an engine capability is missing; inspect value.suggested_next_actions for structured executable/argv, with project-dependent actions bound to this caller project or marked not ready. Results include purpose, when_not_to_use, side effects, frame semantics, errors, and examples.",
    input_schema: || {
        object_schema(json!({
            "properties": {
                "meaning": {"type": "string", "description": "Natural-language intent, such as move an entity or read pointer input."}
            },
            "required": ["meaning"]
        }))
    },
    hints: Hints::READ_ONLY,
    handler: ToolHandler::Project(api_search),
};

pub(super) static API_DESCRIBE: ToolSpec = ToolSpec {
    name: "unone_api_describe",
    title: "Describe engine API",
    description: "Return semantic metadata for one public engine API, including common errors and related APIs.",
    input_schema: || {
        object_schema(json!({
            "properties": {
                "name": {"type": "string", "description": "API name, for example entity.setPosition."}
            },
            "required": ["name"]
        }))
    },
    hints: Hints::READ_ONLY,
    handler: ToolHandler::Project(api_describe_tool),
};

fn capabilities(_project: &Path, _arguments: &Value) -> ToolReply {
    Ok(tool_result(platform_capabilities()))
}

fn snapshot(project: &Path, _arguments: &Value) -> ToolReply {
    Ok(tool_result(crate::capabilities::snapshot(project)))
}

fn find(project: &Path, arguments: &Value) -> ToolReply {
    let need = required_string(arguments, "need")?;
    let offline = optional_bool(arguments, "offline", false)?;
    let limit = optional_u64_in(arguments, "limit", 5, FIND_LIMIT)?;
    Ok(tool_result(crate::find::find(
        project,
        &need,
        Some(limit as usize),
        crate::find::Marketplace::from_env(offline),
    )))
}

fn api_search(project: &Path, arguments: &Value) -> ToolReply {
    let meaning = required_string(arguments, "meaning")?;
    Ok(tool_result(api_search_result(project, &meaning)))
}

fn api_describe_tool(_project: &Path, arguments: &Value) -> ToolReply {
    let name = required_string(arguments, "name")?;
    let Some(descriptor) = api_describe(&name) else {
        let mut diagnostic = Diagnostic::error(
            "API_NOT_FOUND",
            "No such Engine API",
            format!(
                "The public API has no '{}'; use unone_api_search to find available capabilities.",
                name
            ),
        );
        diagnostic.facts = json!({"name": name});
        return Err(Box::new(diagnostic));
    };
    Ok(tool_result(EngineResult::success(descriptor)))
}
