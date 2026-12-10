//! Typed readers for `tools/call` arguments and the tool result envelope.
//!
//! A reader's `Err` is a caller mistake. Tool handlers propagate it with `?`, and the
//! registry reports it as a failed tool result (`isError: true`), never as a JSON-RPC error.
use std::ops::RangeInclusive;

use serde_json::{Value, json};
use unone_engine::{Diagnostic, EngineResult};

/// What a stateless tool handler returns: the tool result, or a caller mistake.
pub(super) type ToolReply = Result<Value, Box<Diagnostic>>;

pub(super) fn required_string(arguments: &Value, name: &str) -> Result<String, Box<Diagnostic>> {
    optional_string(arguments, name)?.ok_or_else(|| {
        Box::new(Diagnostic::error(
            "MCP_ARGUMENT_REQUIRED",
            "A required tool argument is missing",
            format!("Provide arguments.{name} (string)."),
        ))
    })
}

pub(super) fn optional_string(
    arguments: &Value,
    name: &str,
) -> Result<Option<String>, Box<Diagnostic>> {
    match arguments.get(name) {
        None => Ok(None),
        Some(Value::String(value)) => Ok(Some(value.clone())),
        Some(_) => Err(wrong_type(format!("arguments.{name} must be a string."))),
    }
}

pub(super) fn optional_bool(
    arguments: &Value,
    name: &str,
    default: bool,
) -> Result<bool, Box<Diagnostic>> {
    match arguments.get(name) {
        None => Ok(default),
        Some(Value::Bool(value)) => Ok(*value),
        Some(_) => Err(wrong_type(format!("arguments.{name} must be a boolean."))),
    }
}

pub(super) fn required_bool(arguments: &Value, name: &str) -> Result<bool, Box<Diagnostic>> {
    match arguments.get(name) {
        Some(Value::Bool(value)) => Ok(*value),
        Some(_) | None => Err(wrong_type(format!(
            "arguments.{name} must be a boolean and cannot be omitted."
        ))),
    }
}

pub(super) fn optional_u64(
    arguments: &Value,
    name: &str,
    default: u64,
) -> Result<u64, Box<Diagnostic>> {
    let not_unsigned = || wrong_type(format!("arguments.{name} must be a non-negative integer."));
    match arguments.get(name) {
        None => Ok(default),
        Some(Value::Number(value)) => value.as_u64().ok_or_else(not_unsigned),
        Some(_) => Err(not_unsigned()),
    }
}

/// `optional_u64` held to the bounds its schema advertises. An end of `u64::MAX`
/// stands for a schema with only a minimum.
pub(super) fn optional_u64_in(
    arguments: &Value,
    name: &str,
    default: u64,
    bounds: RangeInclusive<u64>,
) -> Result<u64, Box<Diagnostic>> {
    let value = optional_u64(arguments, name, default)?;
    if bounds.contains(&value) {
        return Ok(value);
    }
    let (minimum, maximum) = (*bounds.start(), *bounds.end());
    let allowed = if maximum == u64::MAX {
        format!("at least {minimum}")
    } else {
        format!("between {minimum} and {maximum}")
    };
    let mut diagnostic = Diagnostic::error(
        "MCP_ARGUMENT_INVALID",
        "Tool argument is out of range",
        format!("arguments.{name} must be {allowed}; got {value}."),
    );
    diagnostic.facts = json!({"field": name, "value": value, "minimum": minimum,
        "maximum": (maximum != u64::MAX).then_some(maximum)});
    Err(Box::new(diagnostic))
}

pub(super) fn optional_string_array(
    arguments: &Value,
    name: &str,
) -> Result<Vec<String>, Box<Diagnostic>> {
    match arguments.get(name) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(values)) => values
            .iter()
            .map(|value| {
                value.as_str().map(str::to_string).ok_or_else(|| {
                    wrong_type(format!("Every item in arguments.{name} must be a string."))
                })
            })
            .collect(),
        Some(_) => Err(wrong_type(format!(
            "arguments.{name} must be an array of strings."
        ))),
    }
}

/// `MCP_ARGUMENT_INVALID` for an argument whose JSON type or shape is wrong.
pub(super) fn wrong_type(detail: impl Into<String>) -> Box<Diagnostic> {
    Box::new(Diagnostic::error(
        "MCP_ARGUMENT_INVALID",
        "Tool argument has the wrong type",
        detail,
    ))
}

pub(super) fn argument_error(diagnostic: Diagnostic) -> Value {
    tool_result(EngineResult::<Value>::failure(diagnostic))
}

/// Wraps an engine result as MCP tool content: pretty JSON text plus `isError`.
pub(super) fn tool_result<T: serde::Serialize>(result: EngineResult<T>) -> Value {
    let is_error = !result.ok;
    let text = unone_engine::pretty_json(&result)
        .unwrap_or_else(|error| json!({"serialization_error": error.to_string()}).to_string());
    json!({
        "content": [{"type": "text", "text": text}],
        "isError": is_error
    })
}
