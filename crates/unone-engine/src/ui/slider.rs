//! Slider gesture geometry, declared by the official slider model.
use serde::{Deserialize, Serialize};

use super::{UI_DESIGN_HEIGHT, UI_DESIGN_WIDTH, UiRect};

#[derive(Debug, Default, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum UiSliderAxis {
    #[default]
    Horizontal,
    Vertical,
}

/// Official slider gesture geometry in the same space as its node: stage
/// y-up, or scroll-local top-left/y-down before host projection. Hosts map
/// track coordinates to a clamped ratio and apply reverse exactly once.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct UiSliderDrag {
    #[serde(default)]
    pub axis: UiSliderAxis,
    #[serde(default)]
    pub reverse: bool,
    #[serde(default = "slider_enabled")]
    pub enabled: bool,
    pub track_rect: UiRect,
    pub hit_rect: UiRect,
}

fn slider_enabled() -> bool {
    true
}

impl UiSliderDrag {
    pub(super) fn validate(&self, local: bool) -> Result<(), String> {
        for (name, rect) in [("track_rect", self.track_rect), ("hit_rect", self.hit_rect)] {
            let valid = [rect.x, rect.y, rect.width, rect.height].iter().all(|n| n.is_finite())
                && (rect.x + rect.width).is_finite() && (rect.y + rect.height).is_finite()
                && rect.width > 0.0 && rect.height > 0.0
                // Hit tolerance may protrude: hosts clip it to the stage and
                // scroll ancestors. Authored visible track bounds stay strict.
                && (name == "hit_rect" || (rect.x >= 0.0 && rect.y >= 0.0
                    && (local || (rect.x + rect.width <= UI_DESIGN_WIDTH && rect.y + rect.height <= UI_DESIGN_HEIGHT))));
            if !valid {
                return Err(format!(
                    "UI_SLIDER_DRAG_INVALID: {name} needs finite bounds and positive width/height; track_rect must have non-negative x/y{}",
                    if local { " in scroll-local coordinates" } else { " inside stage 0..100" }
                ));
            }
        }
        Ok(())
    }
}
