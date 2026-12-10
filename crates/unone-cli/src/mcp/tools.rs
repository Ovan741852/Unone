//! The MCP tool registry. Each tool is one [`ToolSpec`]: its name, the definition that
//! `tools/list` advertises and the handler that `tools/call` runs are declared together in
//! one literal next to the handler, and both methods read the same [`TOOLS`] table.
//!
//! Adding a tool: write a `pub(super) static NAME: ToolSpec` and its handler in the family
//! module that owns the capability, then add `&family::NAME` to [`TOOLS`] at the position
//! `tools/list` should show it and to [`UNKNOWN_TOOL_ORDER`]. A spec in neither list is an
//! unused static (a compiler warning); a spec in only one of them fails the registry test
//! in `mcp.rs`.
use std::path::Path;

use serde_json::{Map, Value, json};
use unone_engine::{DeveloperProtocol, Diagnostic};

use super::arguments::{ToolReply, argument_error, tool_result};

mod assets;
mod diagnostics;
mod discovery;
mod plugins;
mod project;
mod runtime;

pub(super) struct ToolSpec {
    pub(super) name: &'static str,
    title: &'static str,
    description: &'static str,
    /// The advertised input schema. Its top-level `properties` are also the accepted
    /// argument names of a [`ToolHandler::Project`] tool.
    input_schema: fn() -> Value,
    hints: Hints,
    handler: ToolHandler,
}

/// MCP behaviour annotations.
#[derive(Clone, Copy)]
struct Hints {
    read_only: bool,
    idempotent: bool,
    /// `openWorldHint`: the tool may reach something beyond this machine's project and
    /// engine, such as the plugin marketplace or a plugin's own process.
    open_world: bool,
}

impl Hints {
    const READ_ONLY: Self = Self {
        read_only: true,
        idempotent: true,
        open_world: false,
    };
    const WRITES: Self = Self {
        read_only: false,
        idempotent: false,
        open_world: false,
    };

    const fn open_world(self) -> Self {
        Self {
            open_world: true,
            ..self
        }
    }
}

enum ToolHandler {
    /// The connection's persistent developer session. It validates its own typed request,
    /// so no argument check runs before it.
    Session,
    /// A stateless call against the project. Arguments the schema does not advertise are
    /// rejected before it runs; an `Err` is reported as a failed tool result.
    Project(fn(&Path, &Value) -> ToolReply),
}

/// Every tool, in `tools/list` order.
pub(super) static TOOLS: &[&ToolSpec] = &[
    &runtime::SESSION,
    &plugins::LIST,
    &plugins::INSPECT,
    &plugins::CALL,
    &project::INSPECT,
    &project::SYNC,
    &project::PREPARE_INSPECT,
    &project::INIT,
    &assets::INSPECT,
    &assets::DESCRIBE,
    &assets::USAGES,
    &assets::READ,
    &assets::INIT,
    &diagnostics::VERIFY,
    &diagnostics::PERF,
    &diagnostics::REPLAY_DIFF,
    &diagnostics::UI_PREVIEW,
    &project::SYSTEMS_LIST,
    &project::SYSTEMS_SEARCH,
    &project::SYSTEMS_SET,
    &discovery::PLATFORM_CAPABILITIES,
    &diagnostics::REPLAY_FINGERPRINT,
    &diagnostics::REPLAY_DESCRIBE,
    &diagnostics::REPLAY_SCENARIO,
    &discovery::PLATFORM_SNAPSHOT,
    &discovery::FIND,
    &discovery::API_SEARCH,
    &discovery::API_DESCRIBE,
    &runtime::CHECK,
    &runtime::RUN,
    &runtime::TEST,
    &runtime::OBSERVE,
    &assets::BUNDLE_PACK,
    &assets::BUNDLE_INSPECT,
    &assets::BUNDLE_INSTALL,
];

/// The `available` list of an "Unknown tool" error. It predates this registry and keeps
/// its published order, which differs from `tools/list`: project init comes before sync
/// and prepare-inspect, and the three replay tools follow replay diff.
static UNKNOWN_TOOL_ORDER: &[&ToolSpec] = &[
    &runtime::SESSION,
    &plugins::LIST,
    &plugins::INSPECT,
    &plugins::CALL,
    &project::INSPECT,
    &project::INIT,
    &project::SYNC,
    &project::PREPARE_INSPECT,
    &assets::INSPECT,
    &assets::DESCRIBE,
    &assets::USAGES,
    &assets::READ,
    &assets::INIT,
    &diagnostics::VERIFY,
    &diagnostics::PERF,
    &diagnostics::REPLAY_DIFF,
    &diagnostics::REPLAY_FINGERPRINT,
    &diagnostics::REPLAY_DESCRIBE,
    &diagnostics::REPLAY_SCENARIO,
    &diagnostics::UI_PREVIEW,
    &project::SYSTEMS_LIST,
    &project::SYSTEMS_SEARCH,
    &project::SYSTEMS_SET,
    &discovery::PLATFORM_CAPABILITIES,
    &discovery::PLATFORM_SNAPSHOT,
    &discovery::FIND,
    &discovery::API_SEARCH,
    &discovery::API_DESCRIBE,
    &runtime::CHECK,
    &runtime::RUN,
    &runtime::TEST,
    &runtime::OBSERVE,
    &assets::BUNDLE_PACK,
    &assets::BUNDLE_INSPECT,
    &assets::BUNDLE_INSTALL,
];

pub(super) fn find(name: &str) -> Option<&'static ToolSpec> {
    TOOLS.iter().copied().find(|spec| spec.name == name)
}

/// The `tools/list` payload.
pub(super) fn definitions() -> Vec<Value> {
    TOOLS.iter().map(|spec| spec.definition()).collect()
}

pub(super) fn available_names() -> Vec<&'static str> {
    UNKNOWN_TOOL_ORDER.iter().map(|spec| spec.name).collect()
}

impl ToolSpec {
    fn definition(&self) -> Value {
        json!({
            "name": self.name,
            "title": self.title,
            "description": self.description,
            "inputSchema": (self.input_schema)(),
            "annotations": {
                "readOnlyHint": self.hints.read_only,
                "idempotentHint": self.hints.idempotent,
                "openWorldHint": self.hints.open_world
            }
        })
    }

    /// Runs the tool for one `tools/call` whose arguments are already known to be an object.
    pub(super) fn invoke(
        &self,
        project: &Path,
        developer: &mut DeveloperProtocol,
        arguments: Value,
    ) -> Value {
        match self.handler {
            ToolHandler::Session => tool_result(developer.execute_json(project, arguments)),
            ToolHandler::Project(handler) => {
                // The advertised property set is also the accepted property set. Never
                // silently discard a misspelled argument before calling the typed engine.
                if let Some(rejected) = self.reject_unknown_argument(&arguments) {
                    return rejected;
                }
                handler(project, &arguments)
                    .unwrap_or_else(|diagnostic| argument_error(*diagnostic))
            }
        }
    }

    fn reject_unknown_argument(&self, arguments: &Value) -> Option<Value> {
        let arguments = arguments.as_object()?;
        let schema = (self.input_schema)();
        let empty = Map::new();
        let properties = schema
            .get("properties")
            .and_then(Value::as_object)
            .unwrap_or(&empty);
        let key = arguments
            .keys()
            .find(|key| !properties.contains_key(*key))?;
        let mut diagnostic = Diagnostic::error(
            "MCP_ARGUMENT_UNKNOWN",
            "Unknown tool argument",
            format!("Tool '{}' does not accept '{key}'", self.name),
        );
        diagnostic.facts = json!({"tool": self.name, "field": key, "accepted_fields": properties.keys().collect::<Vec<_>>()});
        Some(argument_error(diagnostic))
    }
}

/// An input schema that accepts exactly the listed properties.
fn object_schema(extra: Value) -> Value {
    let mut schema = json!({"type": "object", "additionalProperties": false});
    if let (Some(base), Some(extra_object)) = (schema.as_object_mut(), extra.as_object()) {
        for (key, value) in extra_object {
            base.insert(key.clone(), value.clone());
        }
    }
    schema
}

#[cfg(test)]
pub(in crate::mcp) use assets::bundle_install_arguments;
