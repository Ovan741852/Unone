//! The one active camera: its orthographic and perspective definitions and
//! the state that switches between them.

use serde::{Deserialize, Serialize};

#[cfg(feature = "dev-tools")]
use super::SceneFile;
use super::{Vec2, Vec3, World, validate_vec2, validate_vec3};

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
}

fn is_zero(value: &f64) -> bool { *value == 0.0 }

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum CameraHandedness {
    #[default]
    Right,
    Left,
}

impl CameraHandedness {
    pub(crate) fn is_right(&self) -> bool { *self == Self::Right }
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
        if !finite || self.x < 0.0 || self.y < 0.0 || self.width <= 0.0 || self.height <= 0.0
            || self.x + self.width > 1.0 + 1e-9 || self.y + self.height > 1.0 + 1e-9 {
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

pub(super) fn default_camera3d_position() -> Vec3 {
    Vec3 {
        x: 0.0,
        y: 3.0,
        z: 8.0,
    }
}

pub(super) fn default_camera3d_fov() -> f64 {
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
pub(super) fn default_view_height() -> f64 {
    10.0
}

impl Default for Camera2DData {
    fn default() -> Self {
        Self {
            position: Vec2::default(),
            zoom: default_zoom(),
            view_height: default_view_height(),
        }
    }
}

/// The runtime's single source of truth for the active camera.
///
/// Orthographic is deliberately a projection of the same Camera concept, not
/// a second camera object. Projection-specific values live together so
/// switching modes does not throw away FOV or orthographic framing, while the
/// old `Camera2DData`/`Camera3DData` types remain boundary adapters for hosts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CameraProjection {
    Orthographic,
    Perspective,
}

#[derive(Debug, Clone)]
pub(crate) struct CameraState {
    pub(crate) projection: CameraProjection,
    pub(crate) position: Vec3,
    pub(crate) target: Vec3,
    pub(crate) fov_degrees: f64,
    pub(crate) orthographic_size: f64,
    pub(crate) curvature: f64,
    pub(crate) rect: Option<CameraRect>,
    pub(crate) handedness: CameraHandedness,
}

impl Default for CameraState {
    fn default() -> Self {
        Self {
            projection: CameraProjection::Orthographic,
            position: Vec3::default(),
            target: Vec3 {
                x: 0.0,
                y: 0.0,
                z: -1.0,
            },
            fov_degrees: default_camera3d_fov(),
            orthographic_size: default_view_height(),
            curvature: 0.0,
            rect: None,
            handedness: CameraHandedness::Right,
        }
    }
}

impl CameraState {
    pub(crate) fn from_orthographic(camera: Camera2DData) -> Self {
        Self {
            projection: CameraProjection::Orthographic,
            position: Vec3 {
                x: camera.position.x,
                y: camera.position.y,
                z: 0.0,
            },
            orthographic_size: camera.view_height / camera.zoom.max(f64::EPSILON),
            ..Self::default()
        }
    }

    pub(crate) fn from_perspective(camera: Camera3DData) -> Self {
        Self {
            projection: CameraProjection::Perspective,
            position: camera.position,
            target: camera.target,
            fov_degrees: camera.fov_degrees,
            curvature: camera.curvature,
            rect: camera.rect,
            handedness: camera.handedness,
            ..Self::default()
        }
    }

    pub(crate) fn projection_name(&self) -> &'static str {
        match self.projection {
            CameraProjection::Orthographic => "orthographic",
            CameraProjection::Perspective => "perspective",
        }
    }

    pub(crate) fn orthographic_data(&self) -> Camera2DData {
        Camera2DData {
            position: Vec2 {
                x: self.position.x,
                y: self.position.y,
            },
            zoom: default_view_height() / self.orthographic_size.max(f64::EPSILON),
            view_height: default_view_height(),
        }
    }

    pub(crate) fn perspective_data(&self) -> Camera3DData {
        Camera3DData {
            position: self.position,
            target: self.target,
            fov_degrees: self.fov_degrees,
            curvature: self.curvature,
            rect: self.rect,
            handedness: self.handedness,
        }
    }
}

impl World {
    pub(crate) fn get_camera_position(&self) -> Vec2 {
        Vec2 {
            x: self.camera_state.position.x,
            y: self.camera_state.position.y,
        }
    }

    pub(crate) fn set_camera_position(&mut self, position: Vec2) -> Result<(), String> {
        validate_vec2(position, "Camera position")
            .map_err(|diagnostic| format!("{}: {}", diagnostic.code, diagnostic.explanation))?;
        self.camera_state.position.x = position.x;
        self.camera_state.position.y = position.y;
        Ok(())
    }

    pub(crate) fn get_camera_zoom(&self) -> f64 {
        default_view_height() / self.camera_state.orthographic_size.max(f64::EPSILON)
    }

    pub(crate) fn set_camera_zoom(&mut self, zoom: f64) -> Result<(), String> {
        if zoom <= 0.0 || !zoom.is_finite() {
            return Err("Camera2D zoom must be a finite number greater than 0.".to_string());
        }
        if self.camera_state.projection != CameraProjection::Orthographic {
            return Err(
                "CAMERA_PROJECTION_INVALID: zoom is only available for orthographic projection"
                    .into(),
            );
        }
        self.camera_state.orthographic_size = default_view_height() / zoom;
        Ok(())
    }

    pub(crate) fn get_camera3d(&self) -> Result<Camera3DData, String> {
        if self.camera_state.projection == CameraProjection::Perspective {
            Ok(self.camera_state.perspective_data())
        } else {
            Err("The current scene has no perspective Camera.".to_string())
        }
    }

    /// The public camera contract is one camera with a projection mode.  The
    /// old `camera`/`camera3d` fields remain as storage adapters for existing
    /// scenes and hosts, but new callers should not need to know that split.
    pub(crate) fn camera_projection(&self) -> &'static str {
        self.camera_state.projection_name()
    }

    pub(crate) fn set_camera_projection(&mut self, projection: &str) -> Result<(), String> {
        match projection {
            "orthographic" => {
                self.camera_state.projection = CameraProjection::Orthographic;
                Ok(())
            }
            "perspective" => {
                if self.camera_state.projection == CameraProjection::Orthographic
                    && self.camera_state.position.z == 0.0
                    && self.camera_state.target.z == -1.0
                {
                    self.camera_state.position.z = default_camera3d_position().z;
                    self.camera_state.target = Vec3 {
                        x: self.camera_state.position.x,
                        y: self.camera_state.position.y,
                        z: 0.0,
                    };
                }
                self.camera_state.projection = CameraProjection::Perspective;
                Ok(())
            }
            other => Err(format!(
                "CAMERA_PROJECTION_INVALID: expected 'orthographic' or 'perspective', got '{other}'"
            )),
        }
    }

    pub(crate) fn camera_orthographic_size(&self) -> f64 {
        self.camera_state.orthographic_size
    }

    pub(crate) fn set_camera_orthographic_size(&mut self, size: f64) -> Result<(), String> {
        if !size.is_finite() || size <= 0.0 {
            return Err(
                "CAMERA_ORTHOGRAPHIC_SIZE_INVALID: size must be finite and greater than 0"
                    .into(),
            );
        }
        if self.camera_state.projection != CameraProjection::Orthographic {
            return Err(
                "CAMERA_PROJECTION_INVALID: orthographicSize is only available for orthographic projection"
                    .into(),
            );
        }
        self.camera_state.orthographic_size = size;
        Ok(())
    }

    #[cfg(feature = "dev-tools")]
    pub(crate) fn set_camera3d(&mut self, camera: Camera3DData) -> Result<(), String> {
        // Reuse scene camera validation rather than a second set of FOV rules.
        crate::scene::validate_typed_scene(&SceneFile {
            camera3d: Some(camera.clone()),
            ..SceneFile::default()
        })
        .map_err(|diagnostic| diagnostic.explanation.clone())?;
        self.set_camera_perspective(camera)
    }

    /// Replace the active perspective projection after runtime/API validation.
    /// This method is intentionally separate from the dev-tools scene editor:
    /// regular Luau can update the active Camera without depending on the
    /// filesystem validation feature.
    pub(crate) fn set_camera_perspective(&mut self, camera: Camera3DData) -> Result<(), String> {
        validate_vec3(camera.position, "Camera position")
            .map_err(|diagnostic| diagnostic.explanation.clone())?;
        validate_vec3(camera.target, "Camera target")
            .map_err(|diagnostic| diagnostic.explanation.clone())?;
        if !(1.0..179.0).contains(&camera.fov_degrees) || !camera.fov_degrees.is_finite() {
            return Err(
                "CAMERA_FOV_INVALID: fovDegrees must be finite and between 1 and 179".into(),
            );
        }
        validate_camera_curvature(camera.curvature)?;
        if let Some(rect) = &camera.rect { rect.validate()?; }
        if self.camera_state.projection != CameraProjection::Perspective {
            return Err("The current scene has no perspective Camera.".into());
        }
        self.camera_state.position = camera.position;
        self.camera_state.target = camera.target;
        self.camera_state.fov_degrees = camera.fov_degrees;
        self.camera_state.curvature = camera.curvature;
        self.camera_state.rect = camera.rect;
        self.camera_state.handedness = camera.handedness;
        Ok(())
    }

    pub(crate) fn set_camera3d_position(&mut self, position: Vec3) -> Result<(), String> {
        validate_vec3(position, "Camera3D position")
            .map_err(|diagnostic| diagnostic.explanation.clone())?;
        if self.camera_state.projection != CameraProjection::Perspective {
            return Err("The current scene has no perspective Camera.".to_string());
        }
        self.camera_state.position = position;
        Ok(())
    }

    pub(crate) fn set_camera3d_target(&mut self, target: Vec3) -> Result<(), String> {
        validate_vec3(target, "Camera3D target")
            .map_err(|diagnostic| diagnostic.explanation.clone())?;
        if self.camera_state.projection != CameraProjection::Perspective {
            return Err("The current scene has no perspective Camera.".to_string());
        }
        self.camera_state.target = target;
        Ok(())
    }
}
