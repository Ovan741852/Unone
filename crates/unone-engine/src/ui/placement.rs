//! The design space, and how a node declares its place in it: an absolute
//! rect, an anchor resolved against the real viewport aspect, or a scroll
//! view's top-left viewport.
use serde::{Deserialize, Serialize};

use super::raw::RawUiNode;

/// The cross-platform UI design space. Hosts map this normalized space to
/// their viewport, pixels, DPI and safe area.
pub const UI_DESIGN_WIDTH: f64 = 100.0;
pub const UI_DESIGN_HEIGHT: f64 = 100.0;

/// Viewport shape a project is authored against when it says nothing else.
pub const UI_REFERENCE_ASPECT: f64 = 16.0 / 9.0;

/// Where an anchored node hangs from, and which of its own corners it hangs by.
///
/// A named corner is the whole point: an author who cannot see the screen picks
/// a word correctly far more often than four normalized floats, which is what
/// every RectTransform-style anchor system asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum UiAnchor {
    TopLeft,
    Top,
    TopRight,
    Left,
    Center,
    Right,
    BottomLeft,
    Bottom,
    BottomRight,
}

impl UiAnchor {
    /// Fraction of the design space this anchor sits at, x then y (y up).
    fn fractions(self) -> (f64, f64) {
        let x = match self {
            Self::TopLeft | Self::Left | Self::BottomLeft => 0.0,
            Self::Top | Self::Center | Self::Bottom => 0.5,
            Self::TopRight | Self::Right | Self::BottomRight => 1.0,
        };
        let y = match self {
            Self::BottomLeft | Self::Bottom | Self::BottomRight => 0.0,
            Self::Left | Self::Center | Self::Right => 0.5,
            Self::TopLeft | Self::Top | Self::TopRight => 1.0,
        };
        (x, y)
    }

    /// Which way an offset pushes the node away from its edge.
    fn offset_signs(self) -> (f64, f64) {
        let x = match self {
            Self::TopRight | Self::Right | Self::BottomRight => -1.0,
            _ => 1.0,
        };
        let y = match self {
            Self::TopLeft | Self::Top | Self::TopRight => -1.0,
            _ => 1.0,
        };
        (x, y)
    }
}

/// Logical coordinates for a host-rendered UI element.
///
/// Both axes run 0..100 and **y points up**: y = 0 is the bottom of the screen
/// and a rect grows upward from its y. Most UI systems are y-down, so this is
/// the easiest thing for an author who cannot see the screen to get wrong.
///
/// The platform host maps this design space to its viewport. The engine does
/// receives host safe-area measurements in this stage space, independent of pixel density.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct UiRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub(super) struct UiViewport {
    left: f64,
    top: f64,
    width: f64,
    height: f64,
}

/// Anchored offsets and sizes are in vertical units: percent of the viewport
/// height, on both axes. One unit system means an author never has to reason
/// about the aspect, and a box keeps its shape when the aspect changes.
#[derive(Debug, Clone, Copy, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub(super) struct RawOffset {
    #[serde(default)]
    x: f64,
    #[serde(default)]
    y: f64,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub(super) struct RawSize {
    width: f64,
    height: f64,
}

/// The node's rect in its containing space, checked for that space: a stage
/// rect stays on the stage or within one stage of it; scroll content is local, top-left and y-down.
pub(super) fn node_rect(node: &RawUiNode, scroll_view: bool, aspect: f64, local: bool) -> Result<UiRect, String> {
    let rect = match node.viewport {
        Some(viewport) => viewport_rect(node, viewport, scroll_view, local)?,
        None => resolve_rect(node, aspect)?,
    };
    if local {
        if node.anchor.is_some() {
            return Err(format!("UI_SCROLL_LOCAL_RECT: '{}' needs a local rect, not a stage anchor", node.id));
        }
        if [rect.x, rect.y, rect.width, rect.height].iter().any(|v| !v.is_finite())
            || rect.x < 0.0
            || rect.y < 0.0
            || rect.width <= 0.0
            || rect.height <= 0.0
        {
            return Err(format!("UI_SCROLL_LOCAL_RECT: '{}' needs finite non-negative x/y and positive width/height", node.id));
        }
    } else {
        validate_rect(rect)?;
    }
    Ok(rect)
}

/// A scroll view's viewport, given top-left in its containing space.
fn viewport_rect(node: &RawUiNode, v: UiViewport, scroll_view: bool, local: bool) -> Result<UiRect, String> {
    if !scroll_view || node.rect.is_some() || node.anchor.is_some() || node.size.is_some() || node.pivot.is_some() || node.offset.is_some()
    {
        return Err(format!("UI_SCROLL_VIEWPORT: '{}' uses viewport={{left,top,width,height}} only, not rect/anchor", node.id));
    }
    Ok(UiRect { x: v.left, y: if local { v.top } else { 100.0 - v.top - v.height }, width: v.width, height: v.height })
}

/// Turn a node's declared placement into a design-space rect.
///
/// Anchored numbers are vertical units, so the x axis is divided by the real
/// aspect: a box declared 20 wide is always as wide as 20% of the screen height,
/// whatever shape the screen is.
fn resolve_rect(node: &RawUiNode, aspect: f64) -> Result<UiRect, String> {
    match (node.rect, node.anchor) {
        (Some(_), Some(_)) => Err(format!("ui.setRoot node '{}' declares both rect and anchor; pick one placement", node.id)),
        (Some(rect), None) => {
            if node.offset.is_some() || node.size.is_some() || node.pivot.is_some() {
                return Err(format!("ui.setRoot node '{}' uses rect, so offset, size and pivot do not apply", node.id));
            }
            Ok(rect)
        }
        (None, Some(anchor)) => anchored_rect(node, anchor, aspect),
        (None, None) => Err(format!("ui.setRoot node '{}' needs either a rect or an anchor", node.id)),
    }
}

fn anchored_rect(node: &RawUiNode, anchor: UiAnchor, aspect: f64) -> Result<UiRect, String> {
    let size = node.size.ok_or_else(|| format!("ui.setRoot anchored node '{}' requires a size", node.id))?;
    if !size.width.is_finite() || !size.height.is_finite() {
        return Err(format!("ui.setRoot node '{}' size must be finite numbers", node.id));
    }
    if size.width <= 0.0 || size.height <= 0.0 {
        return Err(format!("ui.setRoot node '{}' size must be greater than zero", node.id));
    }
    let offset = node.offset.unwrap_or(RawOffset { x: 0.0, y: 0.0 });
    if !offset.x.is_finite() || !offset.y.is_finite() {
        return Err(format!("ui.setRoot node '{}' offset must be finite numbers", node.id));
    }
    // Vertical units on both axes: divide x by the aspect so the shape
    // survives a different screen.
    let width = size.width / aspect;
    let height = size.height;
    let (anchor_x, anchor_y) = anchor.fractions();
    let (sign_x, sign_y) = anchor.offset_signs();
    let pivot = node.pivot.unwrap_or(anchor);
    let (pivot_x, pivot_y) = pivot.fractions();
    let x = anchor_x * UI_DESIGN_WIDTH + sign_x * offset.x / aspect - pivot_x * width;
    let y = anchor_y * UI_DESIGN_HEIGHT + sign_y * offset.y - pivot_y * height;
    Ok(UiRect { x, y, width, height })
}

/// A part may reach over the edge of the stage, or wait outside it, so that it
/// can slide in and out; what is outside is not drawn. One stage length on each
/// side is the limit, which still catches rects written in pixels.
pub(super) fn validate_rect(rect: UiRect) -> Result<(), String> {
    if !rect.x.is_finite() || !rect.y.is_finite() || !rect.width.is_finite() || !rect.height.is_finite() {
        return Err("ui.setRoot rect values must be finite".to_string());
    }
    if rect.width <= 0.0 || rect.height <= 0.0 {
        return Err("ui.setRoot rect width and height must be greater than zero".to_string());
    }
    if rect.x < -UI_DESIGN_WIDTH
        || rect.y < -UI_DESIGN_HEIGHT
        || rect.x + rect.width > 2.0 * UI_DESIGN_WIDTH
        || rect.y + rect.height > 2.0 * UI_DESIGN_HEIGHT
    {
        return Err(format!(
            "ui.setRoot rect must stay within one stage of the normalized 0..100 design space, that is inside -100..200 (x={}, y={}, width={}, height={})",
            rect.x, rect.y, rect.width, rect.height
        ));
    }
    Ok(())
}
