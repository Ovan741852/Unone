//! JSON-RPC 2.0 framing and the MCP lifecycle: one request in, at most one response out.
//!
//! [`handle_message`] validates the envelope, then selects the method handler in one match.
//! A request without an id is a notification and never gets a response, whatever happens.
use std::path::Path;

use serde_json::{Map, Value, json};

use super::{ProtocolState, tools};

const LATEST_PROTOCOL_VERSION: &str = "2025-11-25";
const SUPPORTED_PROTOCOL_VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26"];

const INSTRUCTIONS: &str = "Use the unone_* tools to inspect, run, test, and diagnose the current game project. Results contain structured EngineResult JSON; prefer diagnostics, facts, likely_causes, suggested_actions, world state, and observation_digest over screenshots.";

pub(super) fn handle_message(
    message: Value,
    project: &Path,
    state: &mut ProtocolState,
) -> Option<Value> {
    let request = match Request::parse(&message) {
        Ok(request) => request,
        Err(response) => return Some(response),
    };
    let id = request.id.as_ref();
    match request.method {
        "initialize" => Some(initialize(id?, request.params, state)),
        "notifications/initialized" => {
            if state.initialize_seen {
                state.initialized = true;
            }
            None
        }
        "ping" => Some(success_response(id?, json!({}))),
        "tools/list" => Some(tools_list(id?, state)),
        "tools/call" => Some(tools_call(id?, request.params, project, state)),
        method => Some(error_response(
            Some(id?),
            -32601,
            "Method not found",
            json!({"method": method}),
        )),
    }
}

/// A JSON-RPC message whose envelope is valid; `params` is present only when it is an object.
struct Request<'a> {
    id: Option<Value>,
    method: &'a str,
    params: Option<&'a Map<String, Value>>,
}

impl<'a> Request<'a> {
    /// The envelope checks run in this order; each failure is the response to send.
    fn parse(message: &'a Value) -> Result<Self, Value> {
        let Some(object) = message.as_object() else {
            return Err(invalid_request(
                None,
                "MCP stdio message must be a JSON object",
            ));
        };
        let id = object.get("id").cloned();
        if let Some(request_id) = &id
            && !(request_id.is_string() || request_id.is_number())
        {
            return Err(invalid_request(
                None,
                "request id must be a string or number",
            ));
        }
        let Some(method) = object.get("method").and_then(Value::as_str) else {
            return Err(invalid_request(id.as_ref(), "request method is required"));
        };
        Ok(Self {
            id,
            method,
            params: object.get("params").and_then(Value::as_object),
        })
    }
}

fn initialize(id: &Value, params: Option<&Map<String, Value>>, state: &mut ProtocolState) -> Value {
    let Some(params) = params else {
        return invalid_params(id, "initialize.params must be an object");
    };
    let Some(requested_version) = params.get("protocolVersion").and_then(Value::as_str) else {
        return invalid_params(id, "initialize.params.protocolVersion is required");
    };
    let negotiated_version = if SUPPORTED_PROTOCOL_VERSIONS.contains(&requested_version) {
        requested_version
    } else {
        LATEST_PROTOCOL_VERSION
    };
    // Nothing after initialize depends on the negotiated version: every supported
    // version gets the same tools, and only the HTTP transport (not this stdio one)
    // must echo it on later messages, so it is answered here and not kept.
    state.initialize_seen = true;
    state.initialized = false;
    success_response(
        id,
        json!({
            "protocolVersion": negotiated_version,
            "capabilities": {"tools": {"listChanged": false}},
            "serverInfo": {
                "name": "unone",
                "title": "Unone AI-native game engine",
                "version": env!("CARGO_PKG_VERSION")
            },
            "instructions": INSTRUCTIONS
        }),
    )
}

fn tools_list(id: &Value, state: &ProtocolState) -> Value {
    if !state.initialized {
        return not_initialized(id);
    }
    success_response(id, json!({"tools": tools::definitions()}))
}

fn tools_call(
    id: &Value,
    params: Option<&Map<String, Value>>,
    project: &Path,
    state: &mut ProtocolState,
) -> Value {
    if !state.initialized {
        return not_initialized(id);
    }
    let Some(params) = params else {
        return invalid_params(id, "tools/call.params must be an object");
    };
    let Some(name) = params.get("name").and_then(Value::as_str) else {
        return invalid_params(id, "tools/call.params.name is required");
    };
    let arguments = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| Value::Object(Map::new()));
    if !arguments.is_object() {
        return invalid_params(id, "tools/call.params.arguments must be an object");
    }
    let Some(tool) = tools::find(name) else {
        return error_response(
            Some(id),
            -32602,
            "Unknown tool",
            json!({"tool": name, "available": tools::available_names()}),
        );
    };
    success_response(id, tool.invoke(project, &mut state.developer, arguments))
}

fn not_initialized(id: &Value) -> Value {
    error_response(
        Some(id),
        -32002,
        "Server not initialized",
        json!({"next": "send notifications/initialized after initialize"}),
    )
}

fn invalid_request(id: Option<&Value>, reason: &str) -> Value {
    error_response(id, -32600, "Invalid Request", json!({"reason": reason}))
}

fn invalid_params(id: &Value, reason: &str) -> Value {
    error_response(
        Some(id),
        -32602,
        "Invalid params",
        json!({"reason": reason}),
    )
}

fn success_response(id: &Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

pub(super) fn error_response(id: Option<&Value>, code: i64, message: &str, data: Value) -> Value {
    let mut response = Map::new();
    response.insert("jsonrpc".to_string(), json!("2.0"));
    if let Some(id) = id {
        response.insert("id".to_string(), id.clone());
    }
    response.insert(
        "error".to_string(),
        json!({"code": code, "message": message, "data": data}),
    );
    Value::Object(response)
}
