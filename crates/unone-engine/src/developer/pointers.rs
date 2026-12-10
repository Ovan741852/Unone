//! JSON pointers into an observation snapshot: selector resolution, requested-path
//! validation and the bounded change list between two snapshots.
use serde_json::{Value, json};

use super::{MAX_CHANGES, Selector, error};
use crate::Diagnostic;

fn escape(value: &str) -> String {
    value.replace('~', "~0").replace('/', "~1")
}

pub(super) fn validate_paths(paths: &[String]) -> Result<(), Box<Diagnostic>> {
    if paths.len() > 64 {
        return Err(error(
            "SELECTOR_INVALID",
            "At most 64 JSON pointers may be requested",
        ));
    }
    for path in paths {
        if !path.is_empty() && !path.starts_with('/') {
            return Err(error(
                "SELECTOR_INVALID",
                format!("JSON pointer '{path}' does not start with '/'; use \"\" for the whole selection or \"/field\" for a part of it"),
            ));
        }
        let mut chars = path.chars();
        while let Some(character) = chars.next() {
            if character == '~' && !matches!(chars.next(), Some('0' | '1')) {
                return Err(error(
                    "SELECTOR_INVALID",
                    "JSON pointer escapes must be ~0 or ~1",
                ));
            }
        }
    }
    Ok(())
}

pub(super) fn paths_overlap(a: &str, b: &str) -> bool {
    a == b
        || a.is_empty()
        || b.is_empty()
        || a.starts_with(&format!("{b}/"))
        || b.starts_with(&format!("{a}/"))
}

pub(super) fn selector_prefix(
    snapshot: &Value,
    selector: Option<&Selector>,
) -> Result<String, Box<Diagnostic>> {
    let prefix = match selector {
        None | Some(Selector::Scene) => String::new(),
        Some(Selector::Entity { id }) => format!("/entities/{}", escape(id)),
        Some(Selector::Ui { id }) => {
            find_ui_pointer(&snapshot["ui"], id, "/ui").ok_or_else(|| {
                error(
                    "SELECTOR_NOT_FOUND",
                    format!("UI node '{id}' does not exist"),
                )
            })?
        }
        Some(Selector::Effect { handle }) => {
            let index = snapshot["effects"]
                .as_array()
                .and_then(|items| items.iter().position(|item| item["handle"] == *handle))
                .ok_or_else(|| {
                    error(
                        "SELECTOR_NOT_FOUND",
                        format!("Effect '{handle}' does not exist"),
                    )
                })?;
            format!("/effects/{index}")
        }
    };
    Ok(prefix)
}

fn find_ui_pointer(value: &Value, id: &str, path: &str) -> Option<String> {
    let children = value.get("children")?.as_array()?;
    for (index, child) in children.iter().enumerate() {
        let child_path = format!("{path}/children/{index}");
        if child.get("id").and_then(Value::as_str) == Some(id) {
            return Some(child_path);
        }
        if let Some(found) = find_ui_pointer(child, id, &child_path) {
            return Some(found);
        }
    }
    None
}

pub(super) fn select(
    snapshot: &Value,
    selector: Option<&Selector>,
) -> Result<Value, Box<Diagnostic>> {
    let prefix = selector_prefix(snapshot, selector)?;
    snapshot.pointer(&prefix).cloned().ok_or_else(|| {
        error(
            "SELECTOR_NOT_FOUND",
            format!("Selection '{prefix}' does not exist"),
        )
    })
}

// Stable JSON pointers; present flags distinguish a missing field from a JSON null.
pub(super) fn differences(before: &Value, after: &Value) -> (Vec<Value>, usize) {
    fn walk(
        path: &str,
        before: Option<&Value>,
        after: Option<&Value>,
        out: &mut Vec<Value>,
        omitted: &mut usize,
    ) {
        if before == after {
            return;
        }
        if let (Some(Value::Object(left)), Some(Value::Object(right))) = (before, after) {
            let keys: std::collections::BTreeSet<_> = left.keys().chain(right.keys()).collect();
            for key in keys {
                walk(
                    &format!("{path}/{}", escape(key)),
                    left.get(key),
                    right.get(key),
                    out,
                    omitted,
                );
            }
        } else if out.len() < MAX_CHANGES {
            out.push(json!({"path": path, "before": before, "after": after,
                "before_present": before.is_some(), "after_present": after.is_some()}));
        } else {
            *omitted += 1;
        }
    }
    let mut out = Vec::new();
    let mut omitted = 0;
    walk("", Some(before), Some(after), &mut out, &mut omitted);
    (out, omitted)
}
