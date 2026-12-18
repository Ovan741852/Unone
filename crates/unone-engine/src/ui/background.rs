//! Declared decorative ownership (`background_for`) and its scope check.
use serde::{Deserialize, Serialize};

use super::{UiNode, UiRect};

/// Explicit decorative ownership for overlap diagnostics. This declares intent;
/// it does not change coordinates, paint order, input or component styles.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(untagged, deny_unknown_fields)]
pub enum UiBackgroundScope {
    Screen {
        #[serde(deserialize_with = "background_screen_true", serialize_with = "serialize_background_screen")]
        #[cfg_attr(feature = "dev-tools", schemars(schema_with = "background_screen_schema"))]
        screen: bool,
    },
    Component {
        component: String,
    },
}

fn background_screen_true<'de, D: serde::Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    if bool::deserialize(d)? { Ok(true) } else { Err(serde::de::Error::custom("background_for.screen must be true")) }
}

fn serialize_background_screen<S: serde::Serializer>(value: &bool, serializer: S) -> Result<S::Ok, S::Error> {
    if *value { serializer.serialize_bool(true) } else { Err(serde::ser::Error::custom("background_for.screen must be true")) }
}

#[cfg(feature = "dev-tools")]
fn background_screen_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({"type": "boolean", "const": true})
}

pub(super) fn validate_background_scopes<'a>(
    nodes: &'a [UiNode],
    ancestors: &mut Vec<(&'a str, UiRect)>,
    local: bool,
) -> Result<(), String> {
    for node in nodes {
        check_background(node, ancestors, local)?;
        match node {
            UiNode::Component { id, rect, children, .. } => {
                ancestors.push((id, *rect));
                validate_background_scopes(children, ancestors, local)?;
                ancestors.pop();
            }
            UiNode::ScrollView { children, .. } => {
                validate_background_scopes(children, &mut Vec::new(), true)?;
            }
            _ => {}
        }
    }
    Ok(())
}

/// One node's `background_for`, against the components above it in its
/// coordinate space (`ancestors`, nearest last).
pub(super) fn check_background(node: &UiNode, ancestors: &[(&str, UiRect)], local: bool) -> Result<(), String> {
    let Some(scope) = node.background_for() else { return Ok(()) };
    let bounds = match scope {
        UiBackgroundScope::Screen { .. } if local => {
            return Err(format!("UI_BACKGROUND_SCOPE: node '{}' cannot target screen across a scroll content boundary", node.id()));
        }
        UiBackgroundScope::Screen { .. } => UiRect { x: 0.0, y: 0.0, width: 100.0, height: 100.0 },
        UiBackgroundScope::Component { component } => ancestors.iter().rev().find(|(id, _)| *id == component.as_str()).map(|(_, rect)| *rect).ok_or_else(|| {
            format!(
                "UI_BACKGROUND_SCOPE: node '{}' background_for.component '{}' must name an ancestor component in the same coordinate space",
                node.id(),
                component
            )
        })?,
    };
    if !fits(node.rect(), &bounds) {
        return Err(format!("UI_BACKGROUND_BOUNDS: node '{}' must fit inside its declared background_for scope", node.id()));
    }
    Ok(())
}

/// Whether `rect` lies inside `bounds`, within a small tolerance.
pub(super) fn fits(rect: &UiRect, bounds: &UiRect) -> bool {
    let epsilon = 1e-8;
    let dx = rect.x - bounds.x;
    let dy = rect.y - bounds.y;
    // Differences avoid overflowing right/bottom sums in local scroll
    // coordinates, which deliberately have no stage-size ceiling.
    !(dx < -epsilon || dy < -epsilon || rect.width > bounds.width + epsilon - dx || rect.height > bounds.height + epsilon - dy)
}
