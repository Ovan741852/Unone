//! The one active camera: its orthographic and perspective definitions and
//! the state that switches between them.

use crate::{
    scene::{
        Camera2DData, Camera3DData, CameraHandedness, CameraRect, default_camera3d_fov, default_camera3d_position, default_camera3d_up,
        default_view_height, validate_camera_curvature, validate_camera_up,
    },
    values::{Vec2, Vec3, quantize_observation, quantize_vec2, quantize_vec3, validate_vec2, validate_vec3},
};

/// Which projection the camera uses now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CameraProjection {
    Orthographic,
    Perspective,
}

/// The runtime's single source of truth for the active camera.
///
/// Orthographic is deliberately a projection of the same Camera concept, not
/// a second camera object. Projection-specific values live together so
/// switching modes does not throw away FOV or orthographic framing, while the
/// old `Camera2DData`/`Camera3DData` types remain boundary adapters for hosts.
/// Fields are private to the world module: change them through the methods,
/// which validate.
#[derive(Debug, Clone)]
pub(crate) struct CameraState {
    pub(super) projection: CameraProjection,
    pub(super) position: Vec3,
    pub(super) target: Vec3,
    pub(super) fov_degrees: f64,
    pub(super) orthographic_size: f64,
    pub(super) curvature: f64,
    pub(super) rect: Option<CameraRect>,
    pub(super) handedness: CameraHandedness,
    pub(super) up: Vec3,
}

impl Default for CameraState {
    fn default() -> Self {
        Self {
            projection: CameraProjection::Orthographic,
            position: Vec3::default(),
            target: Vec3 { x: 0.0, y: 0.0, z: -1.0 },
            fov_degrees: default_camera3d_fov(),
            orthographic_size: default_view_height(),
            curvature: 0.0,
            rect: None,
            handedness: CameraHandedness::Right,
            up: default_camera3d_up(),
        }
    }
}

impl CameraState {
    pub(super) fn from_orthographic(camera: Camera2DData) -> Self {
        Self {
            projection: CameraProjection::Orthographic,
            position: Vec3 { x: camera.position.x, y: camera.position.y, z: 0.0 },
            orthographic_size: camera.view_height / camera.zoom.max(f64::EPSILON),
            ..Self::default()
        }
    }

    pub(super) fn from_perspective(camera: Camera3DData) -> Self {
        Self {
            projection: CameraProjection::Perspective,
            position: camera.position,
            target: camera.target,
            fov_degrees: camera.fov_degrees,
            curvature: camera.curvature,
            rect: camera.rect,
            handedness: camera.handedness,
            up: camera.up,
            ..Self::default()
        }
    }

    /// The public camera contract is one camera with a projection mode.  The
    /// old `camera`/`camera3d` fields remain as storage adapters for existing
    /// scenes and hosts, but new callers should not need to know that split.
    pub(crate) fn projection_name(&self) -> &'static str {
        match self.projection {
            CameraProjection::Orthographic => "orthographic",
            CameraProjection::Perspective => "perspective",
        }
    }

    pub(super) fn orthographic_data(&self) -> Camera2DData {
        Camera2DData {
            position: Vec2 { x: self.position.x, y: self.position.y },
            zoom: default_view_height() / self.orthographic_size.max(f64::EPSILON),
            view_height: default_view_height(),
        }
    }

    pub(super) fn perspective_data(&self) -> Camera3DData {
        Camera3DData {
            position: self.position,
            target: self.target,
            fov_degrees: self.fov_degrees,
            curvature: self.curvature,
            rect: self.rect,
            handedness: self.handedness,
            up: self.up,
        }
    }

    pub(crate) fn position2d(&self) -> Vec2 {
        Vec2 { x: self.position.x, y: self.position.y }
    }

    pub(crate) fn set_position2d(&mut self, position: Vec2) -> Result<(), String> {
        validate_vec2(position, "Camera position").map_err(|diagnostic| format!("{}: {}", diagnostic.code, diagnostic.explanation))?;
        self.position.x = position.x;
        self.position.y = position.y;
        Ok(())
    }

    pub(crate) fn zoom(&self) -> f64 {
        default_view_height() / self.orthographic_size.max(f64::EPSILON)
    }

    pub(crate) fn set_zoom(&mut self, zoom: f64) -> Result<(), String> {
        if zoom <= 0.0 || !zoom.is_finite() {
            return Err("Camera2D zoom must be a finite number greater than 0.".to_string());
        }
        if self.projection != CameraProjection::Orthographic {
            return Err("CAMERA_PROJECTION_INVALID: zoom is only available for orthographic projection".into());
        }
        self.orthographic_size = default_view_height() / zoom;
        Ok(())
    }

    pub(crate) fn perspective(&self) -> Result<Camera3DData, String> {
        if self.projection == CameraProjection::Perspective {
            Ok(self.perspective_data())
        } else {
            Err("The current scene has no perspective Camera.".to_string())
        }
    }

    pub(crate) fn set_projection(&mut self, projection: &str) -> Result<(), String> {
        match projection {
            "orthographic" => {
                self.projection = CameraProjection::Orthographic;
                Ok(())
            }
            "perspective" => {
                if self.projection == CameraProjection::Orthographic && self.position.z == 0.0 && self.target.z == -1.0 {
                    self.position.z = default_camera3d_position().z;
                    self.target = Vec3 { x: self.position.x, y: self.position.y, z: 0.0 };
                }
                self.projection = CameraProjection::Perspective;
                Ok(())
            }
            other => Err(format!("CAMERA_PROJECTION_INVALID: expected 'orthographic' or 'perspective', got '{other}'")),
        }
    }

    pub(crate) fn orthographic_size(&self) -> f64 {
        self.orthographic_size
    }

    pub(crate) fn set_orthographic_size(&mut self, size: f64) -> Result<(), String> {
        if !size.is_finite() || size <= 0.0 {
            return Err("CAMERA_ORTHOGRAPHIC_SIZE_INVALID: size must be finite and greater than 0".into());
        }
        if self.projection != CameraProjection::Orthographic {
            return Err("CAMERA_PROJECTION_INVALID: orthographicSize is only available for orthographic projection".into());
        }
        self.orthographic_size = size;
        Ok(())
    }

    /// Replace every perspective value at once, after checking them all.
    /// Fails, changing nothing, unless the camera is already perspective.
    /// Luau bindings and developer edits both come here.
    pub(crate) fn set_perspective(&mut self, camera: Camera3DData) -> Result<(), String> {
        validate_vec3(camera.position, "Camera position").map_err(|diagnostic| diagnostic.explanation.clone())?;
        validate_vec3(camera.target, "Camera target").map_err(|diagnostic| diagnostic.explanation.clone())?;
        if !(1.0..179.0).contains(&camera.fov_degrees) || !camera.fov_degrees.is_finite() {
            return Err("CAMERA_FOV_INVALID: fovDegrees must be finite and between 1 and 179".into());
        }
        validate_camera_curvature(camera.curvature)?;
        if let Some(rect) = &camera.rect {
            rect.validate()?;
        }
        validate_camera_up(camera.up)?;
        if self.projection != CameraProjection::Perspective {
            return Err("The current scene has no perspective Camera.".into());
        }
        self.position = camera.position;
        self.target = camera.target;
        self.fov_degrees = camera.fov_degrees;
        self.curvature = camera.curvature;
        self.rect = camera.rect;
        self.handedness = camera.handedness;
        self.up = camera.up;
        Ok(())
    }

    pub(crate) fn set_position3d(&mut self, position: Vec3) -> Result<(), String> {
        validate_vec3(position, "Camera3D position").map_err(|diagnostic| diagnostic.explanation.clone())?;
        if self.projection != CameraProjection::Perspective {
            return Err("The current scene has no perspective Camera.".to_string());
        }
        self.position = position;
        Ok(())
    }

    pub(crate) fn set_target(&mut self, target: Vec3) -> Result<(), String> {
        validate_vec3(target, "Camera3D target").map_err(|diagnostic| diagnostic.explanation.clone())?;
        if self.projection != CameraProjection::Perspective {
            return Err("The current scene has no perspective Camera.".to_string());
        }
        self.target = target;
        Ok(())
    }

    /// What an observation shows: the orthographic view always, the perspective
    /// one only while it is active. Zoom is derived from the orthographic size
    /// before it is quantized.
    pub(super) fn observed(&self) -> (Camera2DData, Option<Camera3DData>) {
        let camera = self.orthographic_data();
        let camera2d = Camera2DData {
            position: quantize_vec2(camera.position),
            zoom: quantize_observation(camera.zoom),
            view_height: quantize_observation(camera.view_height),
        };
        let camera3d = (self.projection == CameraProjection::Perspective).then(|| {
            let camera = self.perspective_data();
            Camera3DData {
                position: quantize_vec3(camera.position),
                target: quantize_vec3(camera.target),
                fov_degrees: quantize_observation(camera.fov_degrees),
                // Small coefficients are meaningful; quantizing would erase them.
                curvature: camera.curvature,
                rect: camera.rect,
                handedness: camera.handedness,
                up: quantize_vec3(camera.up),
            }
        });
        (camera2d, camera3d)
    }
}
