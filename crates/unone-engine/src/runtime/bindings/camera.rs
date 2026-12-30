//! `api.camera` (one camera, orthographic or perspective) and the older
//! `api.camera3d` alias.
#[cfg(feature = "camera3d")]
use super::namespace::Whole;
use super::namespace::{Arg, Namespace, Needs, PerFunction, SimMut, Wording, Xy, Xyz, field, missing_field, only_keys, within};
use super::{Lua, Table, Value};
use crate::values::{Vec2, Vec3, validate_vec2, validate_vec3};
use crate::world::CameraState;
use mlua::IntoLua;

/// Only `getPosition` has always used the hint wording; new functions use
/// `CAMERA2D`.
const CAMERA2D_HINT: Needs = Needs::System("camera2d", Wording::CameraHint);
const CAMERA2D: Needs = Needs::System("camera2d", Wording::Short);

pub(super) fn camera(ns: &Namespace<'_, PerFunction>) -> mlua::Result<()> {
    ns.read("getPosition", CAMERA2D_HINT, |sim, (): ()| {
        let position = sim.world().camera.position2d();
        Ok(Xy(position))
    })?;
    ns.change("setPosition", CAMERA2D, |sim, Xy(position): Xy| {
        sim.world_mut().camera.set_position2d(position).map_err(mlua::Error::RuntimeError)
    })?;
    ns.read("getZoom", CAMERA2D, |sim, (): ()| Ok(sim.world().camera.zoom()))?;
    ns.change("setZoom", CAMERA2D, |sim, zoom: f64| sim.world_mut().camera.set_zoom(zoom).map_err(mlua::Error::RuntimeError))?;

    // Canonical camera API.  It deliberately lives beside the old 2D
    // position/zoom calls so existing Luau keeps running while new projects
    // use one Unity-like Camera with an orthographic or perspective
    // projection. `camera3d.*` below remains a compatibility alias.
    ns.read("getProjection", Needs::Nothing, |sim, (): ()| Ok(sim.world().camera.projection_name()))?;
    ns.read("getTransform", Needs::Nothing, |sim, (): ()| Ok(Transform::of(&sim.world().camera)))?;
    ns.change("setProjection", Needs::Nothing, |sim, projection: String| {
        if let Some(system) = projection_system(&projection) {
            sim.require(system)?;
        }
        sim.world_mut().camera.set_projection(&projection).map_err(mlua::Error::RuntimeError)
    })?;
    ns.change("setTransform", Needs::Nothing, set_transform)
}

#[cfg(feature = "camera3d")]
pub(super) fn camera3d(ns: &Namespace<'_, Whole>) -> mlua::Result<()> {
    ns.read("getTransform", |sim, (): ()| {
        let camera = sim.world().camera.perspective().map_err(mlua::Error::RuntimeError)?;
        Ok(Transform3d { position: camera.position, target: camera.target, fov_degrees: camera.fov_degrees })
    })?;
    ns.change("setPosition", |sim, Xyz(position): Xyz| sim.world_mut().camera.set_position3d(position).map_err(mlua::Error::RuntimeError))?;
    ns.change("setTarget", |sim, Xyz(target): Xyz| sim.world_mut().camera.set_target(target).map_err(mlua::Error::RuntimeError))
}

/// The system a projection needs; an unknown name is left for
/// `set_projection` to reject.
fn projection_system(projection: &str) -> Option<&'static str> {
    match projection {
        "orthographic" => Some("camera2d"),
        "perspective" => Some("camera3d"),
        _ => None,
    }
}

/// What `camera.getTransform` returns, built in the order Luau `pairs` sees.
struct Transform {
    projection: &'static str,
    perspective: Option<crate::Camera3DData>,
    position2d: Vec2,
    orthographic_size: Option<f64>,
}

impl Transform {
    fn of(camera: &crate::world::CameraState) -> Self {
        let projection = camera.projection_name();
        Transform {
            projection,
            perspective: camera.perspective().ok(),
            position2d: camera.position2d(),
            orthographic_size: (projection == "orthographic").then(|| camera.orthographic_size()),
        }
    }
}

impl IntoLua for Transform {
    fn into_lua(self, lua: &Lua) -> mlua::Result<Value> {
        let result = lua.create_table()?;
        result.set("projection", self.projection)?;
        let (position, target) = match &self.perspective {
            Some(camera) => {
                let position = Xyz(camera.position).into_lua(lua)?;
                let target = Xyz(camera.target).into_lua(lua)?;
                result.set("fovDegrees", camera.fov_degrees)?;
                result.set("curvature", camera.curvature)?;
                result.set("handedness", if camera.handedness == crate::CameraHandedness::Left { "left" } else { "right" })?;
                result.set("up", Xyz(camera.up).into_lua(lua)?)?;
                if let Some(rect) = camera.rect {
                    let value = lua.create_table()?;
                    value.set("x", rect.x)?;
                    value.set("y", rect.y)?;
                    value.set("width", rect.width)?;
                    value.set("height", rect.height)?;
                    result.set("rect", value)?;
                }
                (position, target)
            }
            None => {
                let at = self.position2d;
                (Xyz(Vec3 { x: at.x, y: at.y, z: 0.0 }).into_lua(lua)?, Xyz(Vec3 { x: at.x, y: at.y, z: -1.0 }).into_lua(lua)?)
            }
        };
        result.set("position", position)?;
        result.set("target", target)?;
        if let Some(size) = self.orthographic_size {
            result.set("orthographicSize", size)?;
        }
        Ok(Value::Table(result))
    }
}

/// What `camera3d.getTransform` returns.
#[cfg(feature = "camera3d")]
struct Transform3d {
    position: Vec3,
    target: Vec3,
    fov_degrees: f64,
}

#[cfg(feature = "camera3d")]
impl IntoLua for Transform3d {
    fn into_lua(self, lua: &Lua) -> mlua::Result<Value> {
        let result = lua.create_table()?;
        result.set("position", Xyz(self.position).into_lua(lua)?)?;
        result.set("target", Xyz(self.target).into_lua(lua)?)?;
        result.set("fovDegrees", self.fov_degrees)?;
        Ok(Value::Table(result))
    }
}

/// The whole transform, resolved against the camera as it is and checked in
/// full before the camera changes in one step: a failed call changes nothing.
fn set_transform(sim: &mut SimMut<'_>, request: TransformRequest) -> mlua::Result<()> {
    let projection = match &request.projection {
        Some(projection) => projection.clone(),
        None => sim.world().camera.projection_name().to_string(),
    };
    if let Some(system) = projection_system(&projection) {
        sim.require(system)?;
    }
    let mut camera = sim.world().camera.clone();
    camera.set_projection(&projection).map_err(mlua::Error::RuntimeError)?;
    if projection == "orthographic" {
        request.orthographic(&mut camera)?;
    } else {
        request.perspective(&mut camera)?;
    }
    sim.world_mut().camera = camera;
    Ok(())
}

/// What `camera.setTransform` takes, read before anything changes: its keys
/// are checked first, then each field is read once, in this order.
struct TransformRequest {
    projection: Option<String>,
    position: Position,
    target: Option<Vec3>,
    orthographic_size: Option<f64>,
    fov_degrees: Option<f64>,
    curvature: Option<f64>,
    handedness: Option<String>,
    rect: Option<serde_json::Value>,
    up: Option<Vec3>,
}

/// `position`: x and y, and z, which only perspective needs.
struct Position {
    x: f64,
    y: f64,
    z: Option<f64>,
}

impl Arg for TransformRequest {
    type Raw = Table;
    fn decode(transform: Table) -> mlua::Result<Self> {
        // Scene JSON spells these orthographic_size/fov_degrees; a copied
        // snake_case key must fail instead of leaving the camera unchanged.
        super::reject_unknown_keys(
            &transform,
            &["projection", "position", "target", "orthographicSize", "fovDegrees", "curvature", "rect", "handedness", "up"],
            "camera.setTransform",
        )?;
        let projection = field(&transform, "projection")?;
        let position: Table = field(&transform, "position")?;
        let target: Option<Table> = field(&transform, "target")?;
        within("position", only_keys(&position, &["x", "y", "z"]))?;
        let position = Position { x: field(&position, "x")?, y: field(&position, "y")?, z: field(&position, "z")? };
        let target = match target {
            Some(target) => Some(within("target", Xyz::decode(target))?.0),
            None => None,
        };
        Ok(TransformRequest {
            projection,
            position,
            target,
            orthographic_size: field(&transform, "orthographicSize")?,
            fov_degrees: field(&transform, "fovDegrees")?,
            curvature: field(&transform, "curvature")?,
            handedness: field(&transform, "handedness")?,
            rect: match field::<Value>(&transform, "rect")? {
                Value::Nil => None,
                value => Some(crate::lua::value::lua_value_to_json(value).map_err(mlua::Error::RuntimeError)?),
            },
            up: match field::<Option<Table>>(&transform, "up")? {
                Some(up) => Some(within("up", Xyz::decode(up))?.0),
                None => None,
            },
        })
    }
}

impl TransformRequest {
    fn orthographic(self, camera: &mut CameraState) -> mlua::Result<()> {
        let position = Vec2 { x: self.position.x, y: self.position.y };
        validate_vec2(position, "Camera position").map_err(|diagnostic| diagnostic_error(&diagnostic))?;
        if let Some(size) = self.orthographic_size
            && (!size.is_finite() || size <= 0.0)
        {
            return Err(mlua::Error::RuntimeError("CAMERA_ORTHOGRAPHIC_SIZE_INVALID: size must be finite and greater than 0".into()));
        }
        if self.target.is_some()
            || self.fov_degrees.is_some()
            || self.curvature.is_some()
            || self.rect.is_some()
            || self.handedness.is_some()
            || self.up.is_some()
        {
            return Err(mlua::Error::RuntimeError(
                "CAMERA_TRANSFORM_INVALID: orthographic cannot declare target, fovDegrees, curvature, rect, handedness or up".into(),
            ));
        }
        camera.set_position2d(position).map_err(mlua::Error::RuntimeError)?;
        if let Some(size) = self.orthographic_size {
            camera.set_orthographic_size(size).map_err(mlua::Error::RuntimeError)?;
        }
        Ok(())
    }

    /// Omitted fovDegrees, curvature, handedness, rect and up keep the
    /// camera's current ones.
    fn perspective(self, camera: &mut CameraState) -> mlua::Result<()> {
        let target =
            self.target.ok_or_else(|| mlua::Error::RuntimeError("CAMERA_TRANSFORM_INVALID: perspective requires target".into()))?;
        let z = self.position.z.ok_or_else(|| missing_field("z", "a number"))?;
        let position = Vec3 { x: self.position.x, y: self.position.y, z };
        validate_vec3(position, "Camera position").map_err(|diagnostic| diagnostic_error(&diagnostic))?;
        validate_vec3(target, "Camera target").map_err(|diagnostic| diagnostic_error(&diagnostic))?;
        if let Some(fov) = self.fov_degrees
            && (!(1.0..179.0).contains(&fov) || !fov.is_finite())
        {
            return Err(mlua::Error::RuntimeError("CAMERA_FOV_INVALID: fovDegrees must be finite and between 1 and 179".into()));
        }
        if self.orthographic_size.is_some() {
            return Err(mlua::Error::RuntimeError(
                "CAMERA_TRANSFORM_INVALID: perspective cannot declare orthographicSize, zoom, or view_height".into(),
            ));
        }
        let mut lens = camera.perspective().map_err(mlua::Error::RuntimeError)?;
        lens.position = position;
        lens.target = target;
        lens.fov_degrees = self.fov_degrees.unwrap_or(lens.fov_degrees);
        lens.curvature = self.curvature.unwrap_or(lens.curvature);
        match self.handedness.as_deref() {
            None => {}
            Some("right") => lens.handedness = crate::CameraHandedness::Right,
            Some("left") => lens.handedness = crate::CameraHandedness::Left,
            Some(_) => return Err(mlua::Error::RuntimeError("CAMERA_HANDEDNESS_INVALID: handedness must be right or left".into())),
        }
        if let Some(json) = self.rect {
            let rect: crate::CameraRect = serde_json::from_value(json)
                .map_err(|_| mlua::Error::RuntimeError("CAMERA_RECT_INVALID: rect must be exactly {x,y,width,height}".into()))?;
            // The whole surface is the default, stored as no rect.
            lens.rect = (rect != crate::CameraRect { x: 0.0, y: 0.0, width: 1.0, height: 1.0 }).then_some(rect);
        }
        lens.up = self.up.unwrap_or(lens.up);
        camera.set_perspective(lens).map_err(mlua::Error::RuntimeError)
    }
}

fn diagnostic_error(diagnostic: &crate::Diagnostic) -> mlua::Error {
    mlua::Error::RuntimeError(format!("{}: {}", diagnostic.code, diagnostic.explanation))
}
