//! Capacity: the bundled contract's limits, a screen's node budget, the two
//! ways a publish is refused, and the guard that enforces the limits on the
//! raw JSON before typed parsing.
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Deserialize, Serialize)]
pub struct UiContract {
    pub version: u32,
    pub default_max_nodes: usize,
    pub host_max_nodes: usize,
    pub max_component_depth: usize,
    pub max_string_bytes: usize,
    pub max_layout_comparisons: usize,
    pub max_layout_findings: usize,
}

pub fn ui_contract() -> &'static UiContract {
    static CONTRACT: std::sync::OnceLock<UiContract> = std::sync::OnceLock::new();
    CONTRACT.get_or_init(|| serde_json::from_str(include_str!("../ui-contract.json")).expect("bundled UI contract"))
}

/// A publish refused because the tree is over a capacity limit (node budget,
/// nesting depth, string bytes, virtual keys). The same authored code crosses
/// such a limit as its data grows, unlike a malformed tree, so a released
/// player may keep the previous screen instead of stopping the game.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct UiRejection {
    pub code: &'static str,
    /// Simulation frame of the refused publish; filled in by the publisher.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub node: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub used: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,
    pub message: String,
}

impl UiRejection {
    /// Codes a released player may answer by keeping the previous screen.
    pub const CODES: [&'static str; 4] = ["UI_NODE_LIMIT", "UI_DEPTH_LIMIT", "UI_STRING_LIMIT", "UI_VIRTUAL_ITEM_LIMIT"];
}

/// A node a released player could not draw as written: its style was brought
/// into range, or it was left out, and the rest of the screen was published.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct UiRepair {
    pub code: String,
    /// Simulation frame of the publish; filled in by the publisher.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame: Option<u64>,
    pub node: String,
    /// Whether the node is missing from the screen.
    pub left_out: bool,
    pub message: String,
}

impl UiRepair {
    pub(super) fn new(node: String, left_out: bool, message: String) -> Self {
        let code = message.split(':').next().filter(|code| code.starts_with("UI_") && !code.contains(' ')).unwrap_or("UI_NODE_INVALID");
        Self { code: code.to_owned(), frame: None, node, left_out, message }
    }
}

/// Why `ui.setRoot` refused a tree.
#[derive(Debug, Clone, PartialEq)]
pub enum UiPublishError {
    /// Over a capacity limit; see [`UiRejection`].
    Rejected(Box<UiRejection>),
    /// Malformed or contradictory: the authored code must change.
    Invalid(String),
}

impl From<UiRejection> for UiPublishError {
    fn from(rejection: UiRejection) -> Self {
        Self::Rejected(Box::new(rejection))
    }
}

impl From<Box<UiRejection>> for UiPublishError {
    fn from(rejection: Box<UiRejection>) -> Self {
        Self::Rejected(rejection)
    }
}

impl From<String> for UiPublishError {
    fn from(message: String) -> Self {
        Self::Invalid(message)
    }
}

impl From<UiPublishError> for String {
    fn from(error: UiPublishError) -> Self {
        match error {
            UiPublishError::Rejected(rejection) => rejection.message,
            UiPublishError::Invalid(message) => message,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct UiBudget {
    pub max_nodes: usize,
}

/// The node budget a screen asks for (the contract default when it names
/// none), refused outside 1..host_max_nodes.
pub(super) fn requested_node_limit(value: &Value) -> Result<usize, String> {
    let requested = value
        .get("budget")
        .map(|b| serde_json::from_value::<UiBudget>(b.clone()))
        .transpose()
        .map_err(|e| format!("UI_BUDGET_INVALID: {e}; expected budget={{max_nodes: positive integer}}"))?;
    let limit = requested.map_or(ui_contract().default_max_nodes, |b| b.max_nodes);
    if limit == 0 || limit > ui_contract().host_max_nodes {
        return Err(format!(
            "UI_BUDGET_INVALID: requested={limit}, host_max_nodes={}; set budget.max_nodes within 1..host_max_nodes",
            ui_contract().host_max_nodes
        ));
    }
    Ok(limit)
}

/// Guard before recursive typed deserialization. Walks the raw tree in
/// document order, counting nodes (an inline image batch counts each quad) and
/// string bytes, and reports the first exact offending path, including its
/// containing component, without truncation. Returns the string bytes.
pub(super) fn check_capacity(value: &Value, limit: usize) -> Result<usize, Box<UiRejection>> {
    let mut walk = CapacityWalk { limit, indices: Vec::new(), count: 0, bytes: 0 };
    let mut stack = vec![(value, 0usize, 0usize)];
    while let Some((n, index, depth)) = stack.pop() {
        walk.enter(index, depth);
        walk.count_node(n, depth)?;
        walk.check_depth(n, depth)?;
        walk.count_strings(n)?;
        if let Some(children) = n["children"].as_array() {
            for (i, c) in children.iter().enumerate().rev() {
                stack.push((c, i, depth + 1));
            }
        }
    }
    Ok(walk.bytes)
}

/// What `check_capacity` adds for one node, its children left out: nodes
/// (an inline image batch's quads included) and string bytes. Refuses what
/// the guard refuses for the node alone; the caller checks the totals, which
/// only grow, so they pass exactly when every running count does.
#[cfg(feature = "ui")]
pub(super) fn node_capacity(n: &Value, depth: usize) -> Result<(usize, usize), Box<UiRejection>> {
    let mut walk = CapacityWalk { limit: usize::MAX, indices: Vec::new(), count: 0, bytes: 0 };
    walk.count_node(n, depth)?;
    walk.check_depth(n, depth)?;
    walk.count_strings(n)?;
    Ok((walk.count, walk.bytes))
}

/// Node and byte counts only grow by saturating adds: a count that would
/// overflow stays at `usize::MAX`, above every limit, so the tree is refused
/// instead of the count wrapping or panicking.
struct CapacityWalk {
    limit: usize,
    /// Child indices from the root to the current node.
    indices: Vec<usize>,
    count: usize,
    bytes: usize,
}

/// The UTF-8 bytes of `strings`, added the way `CapacityWalk` adds.
fn string_bytes<'a>(strings: impl Iterator<Item = &'a str>) -> usize {
    strings.fold(0, |total, string| total.saturating_add(string.len()))
}

impl CapacityWalk {
    fn enter(&mut self, index: usize, depth: usize) {
        // Retain only index coordinates on the successful hot path. Full
        // diagnostic paths are formatted lazily when validation fails.
        self.indices.truncate(depth.saturating_sub(1));
        if depth > 0 {
            self.indices.push(index);
        }
    }

    fn count_node(&mut self, n: &Value, depth: usize) -> Result<(), Box<UiRejection>> {
        if depth > 0 {
            self.count = self.count.saturating_add(1);
            if n["kind"] == "image_batch"
                && let Some(quads) = n["quads"].as_array()
            {
                self.count = self.count.saturating_add(quads.len());
                self.add_bytes(string_bytes(quads.iter().filter_map(|q| q["asset"].as_str())));
            }
        }
        let (count, limit) = (self.count, self.limit);
        if count > limit {
            return Err(self.reject("UI_NODE_LIMIT", n, count, limit, |path| format!(
                "UI_NODE_LIMIT: path={path}, node={}, used={count}, limit={limit}, host_max_nodes={}; raise screen.budget.max_nodes within the host limit or use one image with slice for each nine-slice panel",
                n["id"], ui_contract().host_max_nodes,
            )));
        }
        Ok(())
    }

    fn check_depth(&self, n: &Value, depth: usize) -> Result<(), Box<UiRejection>> {
        let max = ui_contract().max_component_depth;
        if depth > max + 1 || (n["kind"] == "component" && depth > max) {
            // A leaf may sit one level below the deepest component.
            let limit = max + usize::from(n["kind"] != "component");
            return Err(self.reject("UI_DEPTH_LIMIT", n, depth, limit, |path| {
                format!("UI_DEPTH_LIMIT: {path} exceeds the maximum component nesting depth of {max}",)
            }));
        }
        Ok(())
    }

    fn count_strings(&mut self, n: &Value) -> Result<(), Box<UiRejection>> {
        if let Some(obj) = n.as_object() {
            self.add_bytes(string_bytes(obj.values().filter_map(Value::as_str)));
            if let Some(family) = n["style"]["font_family"].as_str() {
                self.add_bytes(family.len());
            }
            if let Some(component) = n["background_for"]["component"].as_str() {
                self.add_bytes(component.len());
            }
            if let Some(keys) = n["scroll"]["virtual_items"]["keys"].as_array() {
                if keys.len() > 100_000 {
                    return Err(self.reject("UI_VIRTUAL_ITEM_LIMIT", n, keys.len(), 100_000, |path| {
                        format!("UI_VIRTUAL_ITEM_LIMIT: {path}; maximum 100000 keys")
                    }));
                }
                self.add_bytes(string_bytes(keys.iter().filter_map(Value::as_str)));
            }
        }
        let (bytes, limit) = (self.bytes, ui_contract().max_string_bytes);
        if bytes > limit {
            return Err(self.reject("UI_STRING_LIMIT", n, bytes, limit, |path| {
                format!("UI_STRING_LIMIT: {path}, used={bytes}, limit={limit}; reduce UI text/identifiers",)
            }));
        }
        Ok(())
    }

    fn add_bytes(&mut self, bytes: usize) {
        self.bytes = self.bytes.saturating_add(bytes);
    }

    /// The rejection for the current node; `message` receives its path.
    fn reject(&self, code: &'static str, n: &Value, used: usize, limit: usize, message: impl FnOnce(&str) -> String) -> Box<UiRejection> {
        let path = validation_path(&self.indices);
        Box::new(UiRejection {
            message: message(&path),
            code,
            frame: None,
            path: Some(path),
            node: n["id"].as_str().map(str::to_owned),
            used: Some(used),
            limit: Some(limit),
        })
    }
}

fn validation_path(indices: &[usize]) -> String {
    use std::fmt::Write;
    let mut path = String::from("root");
    for index in indices {
        write!(&mut path, ".children[{index}]").expect("writing into a String cannot fail");
    }
    path
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn counts_that_would_overflow_saturate_into_a_rejection() {
        let batch = json!({"kind": "image_batch", "id": "art", "quads": [{"asset": "texture://a"}, {"asset": "texture://b"}]});
        let limit = ui_contract().host_max_nodes;
        let mut walk = CapacityWalk { limit, indices: vec![0], count: usize::MAX, bytes: 0 };
        let rejection = walk.count_node(&batch, 1).unwrap_err();
        assert_eq!((rejection.code, rejection.used, rejection.limit), ("UI_NODE_LIMIT", Some(usize::MAX), Some(limit)));
        let mut walk = CapacityWalk { limit, indices: vec![0], count: 0, bytes: usize::MAX - 1 };
        let rejection = walk.count_strings(&batch).unwrap_err();
        assert_eq!((rejection.code, rejection.used), ("UI_STRING_LIMIT", Some(usize::MAX)));
        assert_eq!(string_bytes(["ab", "c"].into_iter()), 3);
    }
}
