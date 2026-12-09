//! `api.camera` (one camera, orthographic or perspective) and the older
//! `api.camera3d` alias.
use super::namespace::{Namespace, Needs, PerFunction, RawKind, SimMut, Wording, Xy, Xyz};
#[cfg(feature = "camera3d")]
use super::namespace::Whole;
use super::{Lua, Table, Value};
use crate::world::{Vec2, Vec3, validate_vec2, validate_vec3};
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
    // Camera changes have never refused inside a UI view.
    ns.change_allowed_in_view("setPosition", CAMERA2D, |sim, Xy(position): Xy| {
        sim.world_mut().camera.set_position2d(position).map_err(mlua::Error::RuntimeError)
    })?;
    ns.read("getZoom", CAMERA2D, |sim, (): ()| Ok(sim.world().camera.zoom()))?;
    ns.change_allowed_in_view("setZoom", CAMERA2D, |sim, zoom: f64| {
        sim.world_mut().camera.set_zoom(zoom).map_err(mlua::Error::RuntimeError)
    })?;

    // Canonical camera API.  It deliberately lives beside the old 2D
    // position/zoom calls so existing Luau keeps running while new projects
    // use one Unity-like Camera with an orthographic or perspective
    // projection. `camera3d.*` below remains a compatibility alias.
    ns.read("getProjection", Needs::Nothing, |sim, (): ()| Ok(sim.world().camera.projection_name()))?;
    ns.read("getTransform", Needs::Nothing, |sim, (): ()| Ok(Transform::of(&sim.world().camera)))?;
    ns.change_allowed_in_view("setProjection", Needs::Nothing, |sim, projection: String| {
        if let Some(system) = projection_system(&projection) {
            sim.require(system)?;
        }
        sim.world_mut().camera.set_projection(&projection).map_err(mlua::Error::RuntimeError)
    })?;
    // Raw: it reads the transform table while it decides and changes, and a
    // failed check after `set_projection` leaves the projection switched.
    // Both are kept as they are until the binding fix decides them.
    ns.raw("setTransform", RawKind::ChangeAllowedInView, Needs::Nothing, set_transform)
}

#[cfg(feature = "camera3d")]
pub(super) fn camera3d(ns: &Namespace<'_, Whole>) -> mlua::Result<()> {
    ns.read("getTransform", |sim, (): ()| {
        let camera = sim.world().camera.perspective().map_err(mlua::Error::RuntimeError)?;
        Ok(Transform3d { position: camera.position, target: camera.target, fov_degrees: camera.fov_degrees })
    })?;
    ns.change_allowed_in_view("setPosition", |sim, Xyz(position): Xyz| {
        sim.world_mut().camera.set_position3d(position).map_err(mlua::Error::RuntimeError)
    })?;
    ns.change_allowed_in_view("setTarget", |sim, Xyz(target): Xyz| {
        sim.world_mut().camera.set_target(target).map_err(mlua::Error::RuntimeError)
    })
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
                if let Some(rect) = camera.rect {
                    let value = lua.create_table()?;
                    value.set("x", rect.x)?;value.set("y", rect.y)?;value.set("width", rect.width)?;value.set("height", rect.height)?;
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

fn set_transform(_: &Lua, sim: &mut SimMut<'_>, transform: Table) -> mlua::Result<()> {
    // Scene JSON spells these orthographic_size/fov_degrees; a copied
    // snake_case key must fail instead of leaving the camera unchanged.
    super::reject_unknown_keys(&transform, &["projection", "position", "target", "orthographicSize", "fovDegrees", "curvature", "rect", "handedness"], "camera.setTransform")?;
    let projection = match transform.get::<Option<String>>("projection")? {
        Some(projection) => projection,
        None => sim.world().camera.projection_name().to_string(),
    };
    if let Some(system) = projection_system(&projection) {
        sim.require(system)?;
    }
    let position: Table = transform.get("position")?;
    let target: Option<Table> = transform.get("target")?;
    match projection.as_str() {
        "orthographic" => set_orthographic(sim, &transform, &projection, &position, target.is_some()),
        "perspective" => set_perspective(sim, &transform, &projection, &position, target),
        _ => unreachable!("set_camera_projection validates the value"),
    }
}

fn set_orthographic(sim: &mut SimMut<'_>, transform: &Table, projection: &str, position: &Table, has_target: bool) -> mlua::Result<()> {
    let position = Vec2 {
        x: position.get("x")?,
        y: position.get("y")?,
    };
    validate_vec2(position, "Camera position").map_err(diagnostic_error)?;
    let size = transform.get::<Option<f64>>("orthographicSize")?;
    if let Some(size) = size
        && (!size.is_finite() || size <= 0.0) {
            return Err(mlua::Error::RuntimeError(
                "CAMERA_ORTHOGRAPHIC_SIZE_INVALID: size must be finite and greater than 0".into(),
            ));
    }
    if has_target
        || transform.get::<Option<f64>>("fovDegrees")?.is_some()
        || transform.get::<Value>("curvature")? != Value::Nil
        || transform.get::<Value>("rect")? != Value::Nil
        || transform.get::<Value>("handedness")? != Value::Nil
    {
        return Err(mlua::Error::RuntimeError(
            "CAMERA_TRANSFORM_INVALID: orthographic cannot declare target, fovDegrees, curvature, rect or handedness".into(),
        ));
    }
    let mut world = sim.world_mut();
    world.camera.set_projection(projection).map_err(mlua::Error::RuntimeError)?;
    world.camera.set_position2d(position).map_err(mlua::Error::RuntimeError)?;
    if let Some(size) = size {
        world.camera.set_orthographic_size(size).map_err(mlua::Error::RuntimeError)?;
    }
    Ok(())
}

fn set_perspective(sim: &mut SimMut<'_>, transform: &Table, projection: &str, position: &Table, target: Option<Table>) -> mlua::Result<()> {
    let target = target.ok_or_else(|| {
        mlua::Error::RuntimeError("CAMERA_TRANSFORM_INVALID: perspective requires target".into())
    })?;
    let position = Vec3 {
        x: position.get("x")?,
        y: position.get("y")?,
        z: position.get("z")?,
    };
    let target = Vec3 {
        x: target.get("x")?,
        y: target.get("y")?,
        z: target.get("z")?,
    };
    validate_vec3(position, "Camera position").map_err(diagnostic_error)?;
    validate_vec3(target, "Camera target").map_err(diagnostic_error)?;
    let fov = transform.get::<Option<f64>>("fovDegrees")?;
    if let Some(fov) = fov
        && (!(1.0..179.0).contains(&fov) || !fov.is_finite()) {
            return Err(mlua::Error::RuntimeError(
                "CAMERA_FOV_INVALID: fovDegrees must be finite and between 1 and 179".into(),
            ));
    }
    if transform.get::<Option<f64>>("orthographicSize")?.is_some()
        || transform.get::<Option<f64>>("zoom")?.is_some()
        || transform.get::<Option<f64>>("view_height")?.is_some()
    {
        return Err(mlua::Error::RuntimeError(
            "CAMERA_TRANSFORM_INVALID: perspective cannot declare orthographicSize, zoom, or view_height".into(),
        ));
    }
    let mut world = sim.world_mut();
    world.camera.set_projection(projection).map_err(mlua::Error::RuntimeError)?;
    let mut camera = world.camera.perspective().map_err(mlua::Error::RuntimeError)?;
    camera.position = position;
    camera.target = target;
    if let Some(fov) = fov {
        camera.fov_degrees = fov;
    }
    read_lens(transform, &mut camera)?;
    world.camera.set_perspective(camera).map_err(mlua::Error::RuntimeError)
}

/// Curvature, handedness and rect, read in that order (with the world
/// borrowed and the projection already switched, as before). Omitted values
/// keep the camera's current ones, like fovDegrees.
fn read_lens(transform: &Table, camera: &mut crate::Camera3DData) -> mlua::Result<()> {
    if let Some(curvature) = transform.get::<Option<f64>>("curvature")? {
        camera.curvature = curvature;
    }
    match transform.get::<Option<String>>("handedness")?.as_deref() {
        None => {}
        Some("right") => camera.handedness = crate::CameraHandedness::Right,
        Some("left") => camera.handedness = crate::CameraHandedness::Left,
        Some(_) => return Err(mlua::Error::RuntimeError("CAMERA_HANDEDNESS_INVALID: handedness must be right or left".into())),
    }
    match transform.get::<Value>("rect")? {
        Value::Nil => {}
        value => {
            let json = super::value::lua_value_to_json(value).map_err(mlua::Error::RuntimeError)?;
            let rect: crate::CameraRect = serde_json::from_value(json).map_err(|_| mlua::Error::RuntimeError(
                "CAMERA_RECT_INVALID: rect must be exactly {x,y,width,height}".into()))?;
            // The whole surface is the default, stored as no rect.
            camera.rect = (rect != crate::CameraRect { x: 0.0, y: 0.0, width: 1.0, height: 1.0 }).then_some(rect);
        }
    }
    Ok(())
}

fn diagnostic_error(diagnostic: Box<crate::Diagnostic>) -> mlua::Error {
    mlua::Error::RuntimeError(format!("{}: {}", diagnostic.code, diagnostic.explanation))
}
