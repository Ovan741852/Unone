//! What a scene says of its camera: the orthographic and the perspective form,
//! their defaults and what makes them valid.

use serde::{Deserialize, Serialize};

use crate::values::{Vec2, Vec3};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Camera3DData {
    #[serde(default = "default_camera3d_position")]
    pub position: Vec3,
    #[serde(default)]
    pub target: Vec3,
    #[serde(default = "default_camera3d_fov")]
    pub fov_degrees: f64,
    /// Bends world geometry around the target point: in view space relative to
    /// the target, y -= curvature * (x^2 + z^2). 0 disables it.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub curvature: f64,
    /// Normalized viewport (lower-left origin) the view renders into; None is
    /// the whole surface.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rect: Option<CameraRect>,
    /// How world coordinates map to the screen. `left` keeps x right, y up and
    /// z away from the viewer at identity, as in Direct3D and Unity.
    #[serde(default, skip_serializing_if = "CameraHandedness::is_right")]
    pub handedness: CameraHandedness,
    /// The world direction that points to the top of the picture. A world
    /// whose ground is the xy plane says z here, so that the horizon stays
    /// level whichever way the camera looks; any other direction rolls it.
    #[serde(default = "default_camera3d_up", skip_serializing_if = "is_default_up")]
    pub up: Vec3,
}

fn is_default_up(up: &Vec3) -> bool {
    *up == default_camera3d_up()
}

fn is_zero(value: &f64) -> bool {
    *value == 0.0
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum CameraHandedness {
    #[default]
    Right,
    Left,
}

impl CameraHandedness {
    pub(crate) fn is_right(&self) -> bool {
        *self == Self::Right
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct CameraRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl CameraRect {
    pub(crate) fn validate(&self) -> Result<(), String> {
        let finite = [self.x, self.y, self.width, self.height].iter().all(|n| n.is_finite());
        if !finite
            || self.x < 0.0
            || self.y < 0.0
            || self.width <= 0.0
            || self.height <= 0.0
            || self.x + self.width > 1.0 + 1e-9
            || self.y + self.height > 1.0 + 1e-9
        {
            return Err("CAMERA_RECT_INVALID: rect must be a nonempty normalized rectangle inside 0..1".into());
        }
        Ok(())
    }
}

pub(crate) fn validate_camera_curvature(curvature: f64) -> Result<(), String> {
    if !curvature.is_finite() || curvature.abs() > 1000.0 {
        return Err("CAMERA_CURVATURE_INVALID: curvature must be finite within +/-1000".into());
    }
    Ok(())
}

/// Looking straight along `up` is allowed: hosts then pick a side, as they do
/// for a camera straight above its target.
pub(crate) fn validate_camera_up(up: Vec3) -> Result<(), String> {
    let length = (up.x * up.x + up.y * up.y + up.z * up.z).sqrt();
    if !length.is_finite() || length < 1e-6 {
        return Err("CAMERA_UP_INVALID: up must be a finite direction that is not zero".into());
    }
    Ok(())
}

pub(crate) fn default_camera3d_up() -> Vec3 {
    Vec3 { x: 0.0, y: 1.0, z: 0.0 }
}

pub(crate) fn default_camera3d_position() -> Vec3 {
    Vec3 { x: 0.0, y: 3.0, z: 8.0 }
}

pub(crate) fn default_camera3d_fov() -> f64 {
    60.0
}

impl Default for Camera3DData {
    fn default() -> Self {
        Self {
            position: default_camera3d_position(),
            target: Vec3::default(),
            fov_degrees: default_camera3d_fov(),
            curvature: 0.0,
            rect: None,
            handedness: CameraHandedness::Right,
            up: default_camera3d_up(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Camera2DData {
    #[serde(default)]
    pub position: Vec2,
    #[serde(default = "default_zoom")]
    pub zoom: f64,
    /// World units visible vertically at zoom 1, centred on `position`.
    ///
    /// Without this a host cannot know how much world a frame shows, so every
    /// host invented its own constant and the same scene framed differently in
    /// each one. The visible height is `view_height / zoom`, and the visible
    /// width is that times the host's viewport aspect.
    #[serde(default = "default_view_height")]
    pub view_height: f64,
}

fn default_zoom() -> f64 {
    1.0
}

/// Matches the scale every host had hard-coded before the field existed, so a
/// scene that says nothing keeps the framing it already had.
pub(crate) fn default_view_height() -> f64 {
    10.0
}

impl Default for Camera2DData {
    fn default() -> Self {
        Self { position: Vec2::default(), zoom: default_zoom(), view_height: default_view_height() }
    }
}

impl Camera2DData {
    /// World units a picture shows vertically.
    pub fn visible_height(&self) -> f64 {
        (self.view_height / self.zoom).max(0.0001)
    }
}
