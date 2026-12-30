//! What every part of the engine may name: plain vectors and transforms, their
//! validation, the quantization that keeps observations stable across platforms,
//! and limits several parts share.

use serde::{Deserialize, Serialize};

use crate::diagnostics::Diagnostic;

/// The largest integer a JavaScript host reads exactly.
pub const MAX_PRESENTATION_INTEGER: u64 = (1u64 << 53) - 1;
/// The longest id of a texture, in UTF-8 bytes.
pub(crate) const MAX_TEXTURE_ID_BYTES: usize = 2048;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Vec2 {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Vec3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl Default for Vec3 {
    fn default() -> Self {
        Self { x: 0.0, y: 0.0, z: 0.0 }
    }
}

/// The typed 2D transform exposed to Luau.
///
/// Scene and snapshot JSON keep `Entity.transform` as the existing `{x, y}`
/// position and store `rotation`/`scale` as additive sibling fields. The
/// aggregate is only the API shape, so existing position-only scripts keep
/// their current data path.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Transform2DData {
    #[serde(default)]
    pub position: Vec2,
    /// Visual Euler rotation in radians. Positive rotation is
    /// counter-clockwise in the engine's y-up world.
    #[serde(default)]
    pub rotation: f64,
    /// Visual scale. Both components must be finite and strictly positive;
    /// mirroring through negative scale is not part of this contract.
    #[serde(default = "default_scale2d")]
    pub scale: Vec2,
}

pub(crate) fn default_scale2d() -> Vec2 {
    Vec2 { x: 1.0, y: 1.0 }
}

impl Default for Transform2DData {
    fn default() -> Self {
        Self { position: Vec2::default(), rotation: 0.0, scale: default_scale2d() }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Transform3DData {
    #[serde(default)]
    pub position: Vec3,
    /// Euler rotation in radians. The engine stores the transform; game code
    /// owns the meaning of steering and other gameplay-specific orientation.
    #[serde(default)]
    pub rotation: Vec3,
    #[serde(default = "default_scale3d")]
    pub scale: Vec3,
}

fn default_scale3d() -> Vec3 {
    Vec3 { x: 1.0, y: 1.0, z: 1.0 }
}

impl Default for Transform3DData {
    fn default() -> Self {
        Self { position: Vec3::default(), rotation: Vec3::default(), scale: default_scale3d() }
    }
}

impl Default for Vec2 {
    fn default() -> Self {
        Self { x: 0.0, y: 0.0 }
    }
}

pub(crate) fn validate_vec3(value: Vec3, label: &str) -> Result<(), Box<Diagnostic>> {
    if !value.x.is_finite() || !value.y.is_finite() || !value.z.is_finite() {
        return Err(Box::new(Diagnostic::error(
            "SCENE_TRANSFORM3D_INVALID",
            "3D coordinates contain a non-finite number",
            format!("{label} x, y, and z must all be finite numbers."),
        )));
    }
    Ok(())
}

pub(crate) fn validate_vec2(value: Vec2, label: &str) -> Result<(), Box<Diagnostic>> {
    if !value.x.is_finite() || !value.y.is_finite() {
        return Err(Box::new(Diagnostic::error(
            "RUNTIME_VEC2_INVALID",
            "2D vector contains a non-finite number",
            format!("{label} x and y must both be finite numbers."),
        )));
    }
    Ok(())
}

pub(crate) fn validate_transform2d(position: Vec2, rotation: f64, scale: Vec2, label: &str) -> Result<(), Box<Diagnostic>> {
    if !position.x.is_finite() || !position.y.is_finite() || !rotation.is_finite() {
        return Err(Box::new(Diagnostic::error(
            "SCENE_TRANSFORM2D_INVALID",
            "2D Transform contains a non-finite number",
            format!("{label} position x/y and rotation must all be finite numbers."),
        )));
    }
    if scale.x <= 0.0 || scale.y <= 0.0 || !scale.x.is_finite() || !scale.y.is_finite() {
        return Err(Box::new(Diagnostic::error(
            "SCENE_TRANSFORM2D_INVALID",
            "Invalid 2D Transform scale",
            format!("{label} scale x and y must both be finite numbers greater than 0."),
        )));
    }
    Ok(())
}

pub(crate) fn validate_scale3d(scale: Vec3) -> Result<(), Box<Diagnostic>> {
    validate_vec3(scale, "Transform3D scale")?;
    if scale.x <= 0.0 || scale.y <= 0.0 || scale.z <= 0.0 {
        return Err(Box::new(Diagnostic::error(
            "SCENE_TRANSFORM3D_INVALID",
            "Invalid Transform3D scale",
            "Transform3D scale x, y, and z must all be finite numbers greater than 0.",
        )));
    }
    Ok(())
}

pub(crate) fn quantize_vec3(value: Vec3) -> Vec3 {
    Vec3 { x: quantize_observation(value.x), y: quantize_observation(value.y), z: quantize_observation(value.z) }
}

pub(crate) fn quantize_vec2(value: Vec2) -> Vec2 {
    Vec2 { x: quantize_observation(value.x), y: quantize_observation(value.y) }
}

/// Rounds to six decimals, so observations and digests agree across platforms.
pub(crate) fn quantize_observation(value: f64) -> f64 {
    (value * 1_000_000.0).round() / 1_000_000.0
}
