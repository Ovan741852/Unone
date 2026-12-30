//! One stretch-painted image of an image batch.
use serde::{Deserialize, Deserializer, Serialize, de::Error as _};

use super::UiRect;
use super::ids::ensure_asset_id;
use super::placement::validate_rect;

/// Local-to-stage affine transform: x'=a*x+c*y+tx, y'=b*x+d*y+ty.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct UiImageTransform {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub tx: f64,
    pub ty: f64,
}

impl Default for UiImageTransform {
    fn default() -> Self {
        Self { a: 1., b: 0., c: 0., d: 1., tx: 0., ty: 0. }
    }
}

impl UiImageTransform {
    pub fn point(&self, x: f64, y: f64) -> (f64, f64) {
        (self.a * x + self.c * y + self.tx, self.b * x + self.d * y + self.ty)
    }

    pub(crate) fn validate(&self, bounds: UiRect) -> Result<(), String> {
        if [self.a, self.b, self.c, self.d, self.tx, self.ty].iter().any(|n| !n.is_finite()) {
            return Err("UI_IMAGE_BATCH_TRANSFORM: all six affine values must be finite".into());
        }
        for x in [bounds.x, bounds.x + bounds.width] {
            for y in [bounds.y, bounds.y + bounds.height] {
                let (x, y) = self.point(x, y);
                if !x.is_finite() || !y.is_finite() {
                    return Err("UI_IMAGE_BATCH_TRANSFORM: transformed content bounds overflow".into());
                }
            }
        }
        Ok(())
    }
}

pub(super) fn validate_local_rect(r: UiRect) -> Result<(), String> {
    if [r.x, r.y, r.width, r.height, r.x + r.width, r.y + r.height].iter().any(|n| !n.is_finite()) || r.width <= 0. || r.height <= 0. {
        return Err("UI_IMAGE_BATCH_BOUNDS: local rectangles need finite coordinates and positive dimensions".into());
    }
    Ok(())
}

/// One stretch-painted image in an ordered stage-space artwork composite.
/// Source uses top-left pixel coordinates; destination uses stage y-up units.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct UiImageQuad {
    pub asset: String,
    pub rect: UiRect,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "present_source")]
    #[cfg_attr(feature = "dev-tools", schemars(with = "Option<UiRect>"))]
    pub source: Option<UiRect>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "present_opacity")]
    #[cfg_attr(feature = "dev-tools", schemars(with = "Option<f64>"))]
    pub opacity: Option<f64>,
    /// Red, green and blue multipliers in 0..1 for the sampled texture; alpha is unchanged.
    /// Absent means white: the texture's own colours.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "image_quad_tint")]
    #[cfg_attr(feature = "dev-tools", schemars(with = "Option<[f64; 3]>"))]
    pub tint: Option<[f64; 3]>,
    /// Turns, scales, slants or moves this quad: x'=a*x+c*y+tx, y'=b*x+d*y+ty
    /// over the corners of `rect`, in the batch's own coordinates. A transformed
    /// quad may leave the batch rectangle, which clips it.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "present_transform")]
    #[cfg_attr(feature = "dev-tools", schemars(with = "Option<UiImageTransform>"))]
    pub transform: Option<UiImageTransform>,
}

/// Image pixels a crop may start or end past the edge through rounding.
const CROP_ROUNDING: f64 = 1e-6;
const IMAGE_QUAD_TINT_ERROR: &str = "UI_IMAGE_BATCH_TINT: tint must be an array of three finite numbers between 0 and 1";

/// Reads a present optional quad key, refusing null, which `#[serde(default)]`
/// alone reads as absent. A tree refuses a null field before this
/// (`refuse_null_fields`); a content definition is not a tree, so its quads
/// refuse null here, with the same code.
fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(deserializer: D, field: &str) -> Result<T, D::Error> {
    Option::<T>::deserialize(deserializer)?
        .ok_or_else(|| D::Error::custom(format!("UI_FIELD_NULL: quad {field} is null; omit the field to leave it unset")))
}

fn present_source<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<UiRect>, D::Error> {
    present(deserializer, "source").map(Some)
}

fn present_opacity<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<f64>, D::Error> {
    present(deserializer, "opacity").map(Some)
}

/// Named fields only: a derived struct would also take a bare list, which Web hosts refuse.
struct NamedTransform(UiImageTransform);

impl<'de> Deserialize<'de> for NamedTransform {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Fields;
        impl<'de> serde::de::Visitor<'de> for Fields {
            type Value = NamedTransform;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("UI_IMAGE_BATCH_TRANSFORM: transform needs finite a, b, c, d, tx and ty")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                UiImageTransform::deserialize(serde::de::value::MapAccessDeserializer::new(map)).map(NamedTransform)
            }
        }
        deserializer.deserialize_map(Fields)
    }
}

fn present_transform<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<UiImageTransform>, D::Error> {
    present::<D, NamedTransform>(deserializer, "transform").map(|t| Some(t.0))
}

/// Name the tint rule for any malformed value, not serde's generic
/// "invalid length" or "invalid type". Range is checked by validation, so a
/// quad built in Rust is held to the same rule.
fn image_quad_tint<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<[f64; 3]>, D::Error> {
    let value: serde_json::Value = present(deserializer, "tint")?;
    match value.as_array().map(Vec::as_slice) {
        Some([r, g, b]) => match (r.as_f64(), g.as_f64(), b.as_f64()) {
            (Some(r), Some(g), Some(b)) => Ok(Some([r, g, b])),
            _ => Err(D::Error::custom(IMAGE_QUAD_TINT_ERROR)),
        },
        _ => Err(D::Error::custom(IMAGE_QUAD_TINT_ERROR)),
    }
}

impl UiImageQuad {
    pub(super) fn validate(&self, bounds: UiRect) -> Result<(), String> {
        validate_rect(self.rect)?;
        self.validate_local(bounds)
    }

    pub(super) fn validate_local(&self, bounds: UiRect) -> Result<(), String> {
        ensure_asset_id(&self.asset)?;
        validate_local_rect(self.rect)?;
        let r = self.rect;
        let dx = r.x - bounds.x;
        let dy = r.y - bounds.y;
        if let Some(transform) = self.transform {
            transform.validate(r)?;
        } else if dx < -1e-8 || dy < -1e-8 || r.width > bounds.width + 1e-8 - dx || r.height > bounds.height + 1e-8 - dy {
            return Err("UI_IMAGE_BATCH_BOUNDS: every quad must fit inside its batch rectangle".into());
        }
        if self.opacity.is_some_and(|v| !v.is_finite() || !(0.0..=1.0).contains(&v)) {
            return Err("UI_IMAGE_BATCH_OPACITY: opacity must be finite and between 0 and 1".into());
        }
        if self.tint.is_some_and(|rgb| rgb.iter().any(|v| !v.is_finite() || !(0.0..=1.0).contains(v))) {
            return Err(IMAGE_QUAD_TINT_ERROR.into());
        }
        if let Some(s) = self.source
            && ([s.x, s.y, s.width, s.height, s.x + s.width, s.y + s.height].iter().any(|v| !v.is_finite())
                || s.x < -CROP_ROUNDING
                || s.y < -CROP_ROUNDING
                || s.width <= 0.0
                || s.height <= 0.0)
        {
            return Err("UI_IMAGE_BATCH_SOURCE: source must have finite non-negative x/y and positive pixel dimensions".into());
        }
        Ok(())
    }

    /// Hosts call this after decoding image dimensions. A bad crop must not
    /// silently paint the entire source image or sample outside its pixels.
    /// A crop worked out as a share of the image may end a rounding error past
    /// its edge (170.00000000000003 of 170), or start one before it: that one
    /// is cut to the edge.
    pub fn source_for_size(&self, width: f64, height: f64) -> Result<UiRect, String> {
        if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
            return Err("UI_IMAGE_BATCH_SOURCE_BOUNDS: decoded image dimensions must be positive and finite".into());
        }
        let s = self.source.unwrap_or(UiRect { x: 0.0, y: 0.0, width, height });
        if [s.x, s.y, s.width, s.height].iter().any(|v| !v.is_finite())
            || s.x < -CROP_ROUNDING
            || s.y < -CROP_ROUNDING
            || s.width <= 0.0
            || s.height <= 0.0
            || s.x >= width
            || s.y >= height
            || s.x + s.width > width + CROP_ROUNDING
            || s.y + s.height > height + CROP_ROUNDING
        {
            return Err(format!("UI_IMAGE_BATCH_SOURCE_BOUNDS: crop exceeds decoded image {width}x{height}"));
        }
        let (x, y) = (s.x.max(0.0), s.y.max(0.0));
        Ok(UiRect { x, y, width: s.width.min(width - x), height: s.height.min(height - y) })
    }
}
