//! One stretch-painted image of an image batch.
use serde::{Deserialize, Serialize};

use super::UiRect;
use super::image_batch;
use super::parse::ensure_asset_id;
use super::placement::validate_rect;

/// One stretch-painted image in an ordered stage-space artwork composite.
/// Source uses top-left pixel coordinates; destination uses stage y-up units.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct UiImageQuad {
    pub asset: String,
    pub rect: UiRect,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<UiRect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f64>,
    /// Red, green and blue multipliers in 0..1 for the sampled texture; alpha is unchanged.
    /// Absent means white: the texture's own colours.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "image_quad_tint")]
    #[cfg_attr(feature = "dev-tools", schemars(with = "Option<[f64; 3]>"))]
    pub tint: Option<[f64; 3]>,
}

const IMAGE_QUAD_TINT_ERROR: &str = "UI_IMAGE_BATCH_TINT: tint must be an array of three finite numbers between 0 and 1";

/// Name the tint rule for any malformed value, not serde's generic
/// "invalid length" or "invalid type". Range is checked by validation, so a
/// quad built in Rust is held to the same rule.
fn image_quad_tint<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<[f64; 3]>, D::Error> {
    let Some(value) = Option::<serde_json::Value>::deserialize(deserializer)? else { return Ok(None) };
    match value.as_array().map(Vec::as_slice) {
        Some([r, g, b]) => match (r.as_f64(), g.as_f64(), b.as_f64()) {
            (Some(r), Some(g), Some(b)) => Ok(Some([r, g, b])),
            _ => Err(serde::de::Error::custom(IMAGE_QUAD_TINT_ERROR)),
        },
        _ => Err(serde::de::Error::custom(IMAGE_QUAD_TINT_ERROR)),
    }
}

impl UiImageQuad {
    pub(super) fn validate(&self, bounds: UiRect) -> Result<(), String> {
        validate_rect(self.rect)?;
        self.validate_local(bounds)
    }

    pub(super) fn validate_local(&self, bounds: UiRect) -> Result<(), String> {
        ensure_asset_id(&self.asset)?;
        image_batch::validate_local_rect(self.rect)?;
        let r = self.rect;
        let dx=r.x-bounds.x;
        let dy=r.y-bounds.y;
        if dx < -1e-8 || dy < -1e-8
            || r.width > bounds.width + 1e-8 - dx
            || r.height > bounds.height + 1e-8 - dy {
            return Err("UI_IMAGE_BATCH_BOUNDS: every quad must fit inside its batch rectangle".into());
        }
        if self.opacity.is_some_and(|v| !v.is_finite() || !(0.0..=1.0).contains(&v)) {
            return Err("UI_IMAGE_BATCH_OPACITY: opacity must be finite and between 0 and 1".into());
        }
        if self.tint.is_some_and(|rgb| rgb.iter().any(|v| !v.is_finite() || !(0.0..=1.0).contains(v))) {
            return Err(IMAGE_QUAD_TINT_ERROR.into());
        }
        if let Some(s) = self.source
            && ([s.x, s.y, s.width, s.height, s.x+s.width, s.y+s.height].iter().any(|v| !v.is_finite())
                || s.x < 0.0 || s.y < 0.0 || s.width <= 0.0 || s.height <= 0.0) {
            return Err("UI_IMAGE_BATCH_SOURCE: source must have finite non-negative x/y and positive pixel dimensions".into());
        }
        Ok(())
    }

    /// Hosts call this after decoding image dimensions. A bad crop must not
    /// silently paint the entire source image or sample outside its pixels.
    pub fn source_for_size(&self, width: f64, height: f64) -> Result<UiRect, String> {
        if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
            return Err("UI_IMAGE_BATCH_SOURCE_BOUNDS: decoded image dimensions must be positive and finite".into());
        }
        let s = self.source.unwrap_or(UiRect { x: 0.0, y: 0.0, width, height });
        if [s.x, s.y, s.width, s.height].iter().any(|v| !v.is_finite())
            || s.x < 0.0 || s.y < 0.0 || s.width <= 0.0 || s.height <= 0.0
            || s.x + s.width > width || s.y + s.height > height {
            return Err(format!("UI_IMAGE_BATCH_SOURCE_BOUNDS: crop exceeds decoded image {width}x{height}"));
        }
        Ok(s)
    }
}
