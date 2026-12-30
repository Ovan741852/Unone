//! The design space, and how a node declares its place in it: an absolute
//! rect, an anchor resolved against the real viewport aspect, or a scroll
//! view's top-left viewport.
use serde::{Deserialize, Serialize};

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
    pub(super) fn fractions(self) -> (f64, f64) {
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
    pub(super) fn offset_signs(self) -> (f64, f64) {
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
    pub(super) left: f64,
    pub(super) top: f64,
    pub(super) width: f64,
    pub(super) height: f64,
}

/// Anchored offsets and sizes are in vertical units: percent of the viewport
/// height, on both axes. One unit system means an author never has to reason
/// about the aspect, and a box keeps its shape when the aspect changes.
#[derive(Debug, Clone, Copy, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub(super) struct RawOffset {
    #[serde(default)]
    pub(super) x: f64,
    #[serde(default)]
    pub(super) y: f64,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub(super) struct RawSize {
    pub(super) width: f64,
    pub(super) height: f64,
}

/// Where a node sits: its nesting depth (top-level nodes are 1) and whether
/// its coordinates are scroll content (local, top-left, y-down) or the stage.
#[derive(Debug, Clone, Copy)]
pub(super) struct Scope {
    pub(super) depth: usize,
    pub(super) local: bool,
}

impl Scope {
    pub(super) const TOP: Self = Self { depth: 1, local: false };

    /// A child of a component: one level deeper, in the same space.
    pub(super) fn child(self) -> Self {
        Self { depth: self.depth + 1, local: self.local }
    }

    /// A child of a scroll view: one level deeper, in local content space.
    pub(super) fn scroll_content(self) -> Self {
        Self { depth: self.depth + 1, local: true }
    }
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
