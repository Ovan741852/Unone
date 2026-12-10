//! Scroll views: local content, momentum and virtualized item windows.
use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use super::UiRect;
use super::placement::validate_rect;

/// Scroll content is local, top-left, y-down, in the same axis units as rect.
/// Only the viewport uses the containing space. No implicit flow layout.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct UiScroll {
    #[serde(default = "vertical_axis")]
    pub axis: String,
    #[serde(default = "enabled_scroll")]
    pub enabled: bool,
    /// Presentation-only drag momentum; opt in without changing simulation.
    #[serde(default)]
    pub inertia: bool,
    /// Exponential velocity decay per second, in (0, 100].
    #[serde(default = "scroll_deceleration")]
    pub deceleration: f64,
    #[serde(default)]
    pub reset_key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wheel_rect: Option<UiRect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub virtual_items: Option<UiVirtualItems>,
}
fn vertical_axis() -> String {
    "vertical".into()
}
fn enabled_scroll() -> bool {
    true
}
fn scroll_deceleration() -> f64 {
    8.0
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct UiVirtualItems {
    #[serde(deserialize_with = "virtual_keys")]
    pub keys: Vec<String>,
    pub row_height: f64,
    pub column_width: f64,
    pub columns: usize,
    pub gap_x: f64,
    pub gap_y: f64,
    pub revision: u32,
    /// Inclusive, one-based materialized range. Empty data uses (0, 0).
    pub first: usize,
    pub last: usize,
}
fn virtual_keys<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    if value.as_object().is_some_and(|o| o.is_empty()) {
        return Ok(Vec::new());
    }
    serde_json::from_value(value).map_err(serde::de::Error::custom)
}

impl UiScroll {
    /// Checks a scroll_view's spec; `materialized` is how many children the
    /// node holds, which a virtual window must match.
    pub(super) fn validate(&self, id: &str, rect: UiRect, local: bool, materialized: usize) -> Result<(), String> {
        if !matches!(self.axis.as_str(), "vertical" | "horizontal" | "both") {
            return Err(format!("UI_SCROLL_AXIS: '{id}' expected vertical, horizontal or both"));
        }
        if !self.deceleration.is_finite() || self.deceleration <= 0.0 || self.deceleration > 100.0 {
            return Err(format!("UI_SCROLL_DECELERATION: '{id}' needs a finite number in (0, 100] per second"));
        }
        if let Some(r) = self.wheel_rect {
            if local {
                return Err(format!("UI_SCROLL_WHEEL_RECT: nested '{id}' uses its viewport only"));
            }
            validate_rect(r)?;
        }
        if let Some(v) = &self.virtual_items {
            v.validate(id, &self.axis, rect, materialized)?;
        }
        Ok(())
    }
}

impl UiVirtualItems {
    fn validate(&self, id: &str, axis: &str, rect: UiRect, materialized: usize) -> Result<(), String> {
        let v = self;
        let mut keys = BTreeSet::new();
        if axis != "vertical"
            || v.columns == 0
            || v.columns > 1024
            || [v.row_height, v.column_width].iter().any(|n| !n.is_finite() || *n <= 0.0)
            || [v.gap_x, v.gap_y].iter().any(|n| !n.is_finite() || *n < 0.0)
            || v.column_width * v.columns as f64 + v.gap_x * (v.columns - 1) as f64 > rect.width + 1e-8
            || !(v.keys.len().div_ceil(v.columns.max(1)) as f64 * (v.row_height + v.gap_y)).is_finite()
            || v.keys.len() > 100_000
            || v.keys.iter().any(|k| k.trim().is_empty() || !keys.insert(k))
            || (v.keys.is_empty() && (v.first != 0 || v.last != 0))
            || (!v.keys.is_empty() && (v.first == 0 || v.first > v.last || v.last > v.keys.len()))
        {
            return Err(format!(
                "UI_VIRTUAL_SPEC: '{id}' needs unique stable keys, positive cell size, fitting columns and a valid inclusive range"
            ));
        }
        let expected = if v.keys.is_empty() { 0 } else { v.last - v.first + 1 };
        if materialized != expected {
            return Err(format!("UI_VIRTUAL_WINDOW: '{id}' needs one wrapper per materialized item ({expected})"));
        }
        Ok(())
    }
}
