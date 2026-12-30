//! A node's declared placement, turned into its rect.
use crate::ui::{
    UI_DESIGN_HEIGHT, UI_DESIGN_WIDTH, UiAnchor, UiRect,
    placement::{RawOffset, UiViewport, validate_rect},
    raw::RawUiNode,
};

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
