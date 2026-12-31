//! Reusable cursor declaration. Games own the choice of picture, its pose and its timing; hosts put it where the mouse is.
use serde::{Deserialize, Serialize};

use crate::ui::UiRect;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum CursorFilter {
    Nearest,
    Linear,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum UiCursor {
    Default,
    Hidden,
    Image {
        asset: String,
        width: u32,
        height: u32,
        hotspot_x: u32,
        hotspot_y: u32,
        filter: CursorFilter,
        /// How tall the picture stands, in percent of the stage's height; `width`, `height` and the hotspot are then only its
        /// proportions. Absent: they are pixels of the drawing buffer.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<f64>,
        /// The part of the picture that shows, in its own pixels from the top left. Absent: all of it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source: Option<UiRect>,
        /// Radians clockwise around the hotspot.
        #[serde(default, skip_serializing_if = "is_zero")]
        rotation: f64,
        /// Stretch away from the hotspot, before the rotation. A negative one mirrors.
        #[serde(default = "one", skip_serializing_if = "is_one")]
        scale_x: f64,
        #[serde(default = "one", skip_serializing_if = "is_one")]
        scale_y: f64,
        /// How far the hotspot stands from the mouse, in declared pixels, right and down.
        #[serde(default, skip_serializing_if = "is_zero")]
        offset_x: f64,
        #[serde(default, skip_serializing_if = "is_zero")]
        offset_y: f64,
    },
}

const IMAGE_FIELDS: [&str; 14] = [
    "kind", "asset", "width", "height", "hotspot_x", "hotspot_y", "filter", "size", "source", "rotation", "scale_x", "scale_y", "offset_x",
    "offset_y",
];
/// Larger, and the picture belongs in the game's own UI.
const MAX_SCALE: f64 = 4.;

fn one() -> f64 {
    1.
}
fn is_one(value: &f64) -> bool {
    *value == 1.
}
fn is_zero(value: &f64) -> bool {
    *value == 0.
}

impl UiCursor {
    pub fn from_json(value: serde_json::Value) -> Result<Self, String> {
        let object = value.as_object().ok_or("UI_CURSOR_INVALID: object required")?;
        let allowed: &[&str] = if object.get("kind").and_then(|v| v.as_str()) == Some("image") { &IMAGE_FIELDS } else { &["kind"] };
        if object.keys().any(|key| !allowed.contains(&key.as_str())) {
            return Err("UI_CURSOR_INVALID: unknown declaration field".into());
        }
        let cursor: Self = serde_json::from_value(value).map_err(|e| format!("UI_CURSOR_INVALID: {e}"))?;
        cursor.validate()?;
        Ok(cursor)
    }

    /// Drawing-buffer pixels for each declared one, on a stage of this many lines.
    pub fn unit(&self, stage_height: f64) -> f64 {
        match self {
            Self::Image { size: Some(size), height, .. } => size / 100. * stage_height / f64::from(*height),
            _ => 1.,
        }
    }

    fn validate(&self) -> Result<(), String> {
        let Self::Image {
            asset, width, height, hotspot_x, hotspot_y, size, source, rotation, scale_x, scale_y, offset_x, offset_y, ..
        } = self
        else {
            return Ok(());
        };
        let named = (asset.starts_with("texture://") || asset.starts_with("asset://")) && asset.len() <= 512 && asset.trim() == asset;
        let sized = (1..=512).contains(width) && (1..=512).contains(height) && hotspot_x < width && hotspot_y < height;
        if !named || !sized {
            return Err("UI_CURSOR_INVALID: declared image asset, integer1..512 pixel dimensions and in-image hotspot required".into());
        }
        if size.is_some_and(|size| !(0.5..=25.).contains(&size)) {
            return Err("UI_CURSOR_INVALID: size must be 0.5 to 25 percent of the stage height".into());
        }
        if !rotation.is_finite() || [scale_x, scale_y].iter().any(|scale| !scale.is_finite() || scale.abs() > MAX_SCALE) {
            return Err("UI_CURSOR_INVALID: rotation must be finite radians and each scale between -4 and 4".into());
        }
        if [offset_x, offset_y].iter().any(|offset| !(-512. ..=512.).contains(*offset)) {
            return Err("UI_CURSOR_INVALID: each offset must be between -512 and 512 pixels".into());
        }
        if source.is_some_and(|s| {
            ![s.x, s.y, s.width, s.height].iter().all(|v| v.is_finite()) || s.x < 0. || s.y < 0. || s.width <= 0. || s.height <= 0.
        }) {
            return Err("UI_CURSOR_INVALID: source must have finite non-negative x/y and positive pixel dimensions".into());
        }
        Ok(())
    }
}
