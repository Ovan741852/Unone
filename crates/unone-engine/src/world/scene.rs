//! The scene file: what it declares, how it is read and written, and how its
//! camera definition is decoded.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize, de::Error as DeError, ser::Error as SerError};

use super::{
    AnimationData, Camera2DData, Camera3DData, CameraHandedness, Mesh3DData, PhysicsSettings, RigidBody2DData,
    SpriteAnimationData, SpriteData, Transform3DData, Vec2, Vec3,
    camera::{default_camera3d_fov, default_camera3d_position, default_view_height},
    math::default_scale2d,
};

#[derive(Debug, Clone, Default)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "dev-tools", schemars(deny_unknown_fields))]
pub struct SceneFile {
    #[cfg_attr(feature = "dev-tools", schemars(default))]
    pub physics3d: Option<crate::rigid3d::Physics3DScene>,
    #[cfg_attr(feature = "dev-tools", schemars(default))]
    pub particle_effects: BTreeMap<String, crate::ParticleDefinition>,
    #[cfg_attr(feature = "dev-tools", schemars(default))]
    pub shader_materials: BTreeMap<String, crate::ShaderMaterialDefinition>,
    #[cfg_attr(feature = "dev-tools", schemars(default))]
    pub entities: Vec<SceneEntity>,
    #[cfg_attr(feature = "dev-tools", schemars(default))]
    pub physics: PhysicsSettings,
    /// The one authoring entry point for the active camera. Legacy 2D and
    /// split `camera3d` input is still accepted by the custom deserializer,
    /// but the generated schema advertises the unified forms first.
    #[cfg_attr(feature = "dev-tools", schemars(default))]
    #[cfg_attr(feature = "dev-tools", schemars(schema_with = "camera_scene_schema"))]
    pub camera: Camera2DData,
    /// Legacy split perspective storage. New source files should put the
    /// projection in `camera`; this field is accepted only for compatibility
    /// and is intentionally omitted by canonical serialization.
    #[cfg_attr(feature = "dev-tools", schemars(default))]
    pub camera3d: Option<Camera3DData>,
    /// Ambient, sun and point lights for 3D content (docs/lighting.md).
    /// Absent: 3D content stays unlit.
    #[cfg_attr(feature = "dev-tools", schemars(default))]
    pub lighting: Option<crate::Lighting>,
    /// Named surface materials mesh3d components refer to (docs/materials.md).
    #[cfg_attr(feature = "dev-tools", schemars(default))]
    pub materials: BTreeMap<String, crate::Material>,
}

impl Serialize for SceneFile {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        // Keep source and job payloads on the same single-camera contract.
        // The in-memory split is an adapter for old hosts, not an authoring
        // shape that should leak back into new files.
        let camera = if let Some(camera) = &self.camera3d {
            serde_json::json!({
                "projection": "perspective",
                "position": camera.position,
                "target": camera.target,
                "fovDegrees": camera.fov_degrees,
            })
        } else {
            serde_json::json!({
                "projection": "orthographic",
                "position": {"x": self.camera.position.x, "y": self.camera.position.y, "z": 0.0},
                "orthographicSize": self.camera.view_height / self.camera.zoom,
            })
        };
        let mut object = serde_json::Map::new();
        if let Some(physics3d) = &self.physics3d {
            object.insert("physics3d".into(), serde_json::to_value(physics3d).map_err(S::Error::custom)?);
        }
        if !self.particle_effects.is_empty() {
            object.insert("particle_effects".into(), serde_json::to_value(&self.particle_effects).map_err(S::Error::custom)?);
        }
        if !self.shader_materials.is_empty() {
            object.insert("shader_materials".into(), serde_json::to_value(&self.shader_materials).map_err(S::Error::custom)?);
        }
        object.insert("entities".into(), serde_json::to_value(&self.entities).map_err(S::Error::custom)?);
        object.insert("physics".into(), serde_json::to_value(&self.physics).map_err(S::Error::custom)?);
        object.insert("camera".into(), camera);
        if let Some(lighting) = &self.lighting {
            object.insert("lighting".into(), serde_json::to_value(lighting).map_err(S::Error::custom)?);
        }
        if !self.materials.is_empty() {
            object.insert("materials".into(), serde_json::to_value(&self.materials).map_err(S::Error::custom)?);
        }
        serde_json::Value::Object(object).serialize(serializer)
    }
}

/// Schema for the scene authoring boundary. `SceneFile` stores the two
/// projection backings internally so existing hosts and snapshots stay
/// stable, but a scene author should only have to reason about one Camera.
#[cfg(feature = "dev-tools")]
fn camera_scene_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
    let legacy = generator.subschema_for::<Camera2DData>();
    let vec2 = generator.subschema_for::<Vec2>();
    let vec3 = generator.subschema_for::<Vec3>();
    let number = serde_json::json!({"type": "number", "format": "double"});
    let mut schema = serde_json::json!({
        "description": "Unified Camera authoring. Use projection=orthographic for 2D framing or projection=perspective for 3D. The legacy {position, zoom, view_height} shape remains accepted.",
        "oneOf": [legacy],
    });
    let one_of = schema
        .get_mut("oneOf")
        .and_then(serde_json::Value::as_array_mut)
        .expect("camera schema oneOf");
    one_of.push(serde_json::json!({
        "type": "object",
        "additionalProperties": false,
        "description": "Orthographic projection. `orthographicSize` is the visible world height; `position` may be Vec2 or Vec3 (z is ignored).",
        "properties": {
            "projection": {"const": "orthographic", "type": "string"},
            "position": {"anyOf": [vec2.clone(), vec3.clone()]},
            "orthographicSize": number.clone(),
            "orthographic_size": number.clone(),
            "zoom": number.clone(),
            "view_height": number.clone(),
        }
    }));
    one_of.push(serde_json::json!({
        "type": "object",
        "additionalProperties": false,
        "description": "Perspective projection for 3D scenes.",
        "properties": {
            "projection": {"const": "perspective", "type": "string"},
            "position": vec3,
            "target": vec3,
            "fovDegrees": number.clone(),
            "fov_degrees": number,
        },
        "required": ["target"]
    }));
    schemars::Schema::try_from(schema).expect("valid camera schema")
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SceneFileWire {
    #[serde(default)]
    physics3d: Option<crate::rigid3d::Physics3DScene>,
    #[serde(default)]
    particle_effects: BTreeMap<String, crate::ParticleDefinition>,
    #[serde(default)]
    shader_materials: BTreeMap<String, crate::ShaderMaterialDefinition>,
    #[serde(default)]
    entities: Vec<SceneEntity>,
    #[serde(default)]
    physics: PhysicsSettings,
    #[serde(default)]
    camera: Option<serde_json::Value>,
    #[serde(default)]
    camera3d: Option<Camera3DData>,
    #[serde(default)]
    lighting: Option<crate::Lighting>,
    #[serde(default)]
    materials: BTreeMap<String, crate::Material>,
}

impl<'de> Deserialize<'de> for SceneFile {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let wire = SceneFileWire::deserialize(deserializer)?;
        let (camera, camera3d) = decode_camera_definition(wire.camera, wire.camera3d)
            .map_err(D::Error::custom)?;
        Ok(Self {
            physics3d: wire.physics3d,
            particle_effects: wire.particle_effects,
            shader_materials: wire.shader_materials,
            entities: wire.entities,
            physics: wire.physics,
            camera,
            camera3d,
            lighting: wire.lighting,
            materials: wire.materials,
        })
    }
}

/// Accept the old split scene fields while making a single `camera` object the
/// authoring contract. This conversion happens once at the scene boundary;
/// the runtime and all hosts continue with one deterministic active mode.
fn decode_camera_definition(
    value: Option<serde_json::Value>,
    legacy_perspective: Option<Camera3DData>,
) -> Result<(Camera2DData, Option<Camera3DData>), String> {
    let Some(value) = value else {
        return Ok((Camera2DData::default(), legacy_perspective));
    };
    let object = value
        .as_object()
        .ok_or("camera must be an object")?;
    const CAMERA_FIELDS: &[&str] = &[
        "projection",
        "position",
        "target",
        "fovDegrees",
        "fov_degrees",
        "orthographicSize",
        "orthographic_size",
        "zoom",
        "view_height",
    ];
    if let Some(field) = object.keys().find(|field| !CAMERA_FIELDS.contains(&field.as_str())) {
        return Err(format!("camera has unknown field '{field}'"));
    }
    let projection_value = object.get("projection");
    let projection = projection_value.and_then(serde_json::Value::as_str);
    if projection_value.is_some() && projection.is_none() {
        return Err("camera.projection must be a string".into());
    }
    let position = object.get("position").cloned().unwrap_or_else(|| {
        serde_json::json!({"x": 0.0, "y": 0.0})
    });
    let position_object = position
        .as_object()
        .ok_or("camera.position must be an object")?;
    let x = number(position_object.get("x"), "camera.position.x")?;
    let y = number(position_object.get("y"), "camera.position.y")?;
    let z = position_object
        .get("z")
        .map(|value| number(Some(value), "camera.position.z"))
        .transpose()?;
    let has_target = object.contains_key("target");
    let has_fov = object.contains_key("fovDegrees") || object.contains_key("fov_degrees");
    let has_orthographic_size =
        object.contains_key("orthographicSize") || object.contains_key("orthographic_size");
    let has_orthographic_legacy =
        object.contains_key("zoom") || object.contains_key("view_height");
    let unified = projection.is_some()
        || has_target
        || has_fov
        || has_orthographic_size
        || z.is_some();
    if !unified {
        let camera: Camera2DData = serde_json::from_value(value)
            .map_err(|error| format!("legacy camera is invalid: {error}"))?;
        return Ok((camera, legacy_perspective));
    }
    // A target/FOV or a 3D position means perspective when the author omits
    // the discriminator. Orthographic remains the safe default for a 2D
    // position and the old zoom/view-height fields.
    let projection = projection.unwrap_or(if has_target
        || has_fov
        || (z.is_some() && !has_orthographic_size && !has_orthographic_legacy)
    {
        "perspective"
    } else {
        "orthographic"
    });
    match projection {
        "orthographic" => {
            if has_target || has_fov {
                return Err(
                    "orthographic camera cannot declare target or fovDegrees; use projection=perspective"
                        .into(),
                );
            }
            let view_height = object
                .get("view_height")
                .map(|value| number(Some(value), "camera.view_height"))
                .transpose()?
                .unwrap_or(default_view_height());
            let size = object
                .get("orthographicSize")
                .or_else(|| object.get("orthographic_size"))
                .map(|value| number(Some(value), "camera.orthographicSize"))
                .transpose()?
                .unwrap_or(view_height);
            if !size.is_finite() || size <= 0.0 {
                return Err("camera.orthographicSize must be finite and greater than 0".into());
            }
            Ok((
                Camera2DData {
                    position: Vec2 { x, y },
                    zoom: view_height / size,
                    view_height,
                },
                None,
            ))
        }
        "perspective" => {
            if has_orthographic_size || has_orthographic_legacy {
                return Err(
                    "perspective camera cannot declare orthographicSize, zoom, or view_height"
                        .into(),
                );
            }
            let target = object
                .get("target")
                .ok_or("perspective camera requires target")?;
            let target = target
                .as_object()
                .ok_or("camera.target must be an object")?;
            let target = Vec3 {
                x: number(target.get("x"), "camera.target.x")?,
                y: number(target.get("y"), "camera.target.y")?,
                z: number(target.get("z"), "camera.target.z")?,
            };
            let fov_degrees = object
                .get("fovDegrees")
                .or_else(|| object.get("fov_degrees"))
                .map(|value| number(Some(value), "camera.fovDegrees"))
                .transpose()?
                .unwrap_or(default_camera3d_fov());
            Ok((
                Camera2DData {
                    position: Vec2 { x, y },
                    ..Camera2DData::default()
                },
                Some(Camera3DData {
                    position: Vec3 {
                        x,
                        y,
                        z: z.unwrap_or(default_camera3d_position().z),
                    },
                    target,
                    fov_degrees,
                    curvature: 0.0,
                    rect: None,
                    handedness: CameraHandedness::Right,
                }),
            ))
        }
        other => Err(format!(
            "camera.projection must be 'orthographic' or 'perspective', got '{other}'"
        )),
    }
}

fn number(value: Option<&serde_json::Value>, field: &str) -> Result<f64, String> {
    let value = value
        .and_then(serde_json::Value::as_f64)
        .ok_or_else(|| format!("{field} must be a number"))?;
    if !value.is_finite() {
        return Err(format!("{field} must be finite"));
    }
    Ok(value)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SceneEntity {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub transform: Vec2,
    /// Visual-only 2D rotation in radians around the sprite centre.
    #[serde(default)]
    pub rotation: f64,
    /// Visual-only 2D scale applied to the sprite's declared size.
    #[serde(default = "default_scale2d")]
    pub scale: Vec2,
    #[serde(default)]
    pub transform3d: Option<Transform3DData>,
    #[serde(default)]
    pub sprite: Option<SpriteData>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shader_material: Option<String>,
    #[serde(default)]
    pub mesh3d: Option<Mesh3DData>,
    #[serde(default)]
    pub rigidbody: Option<RigidBody2DData>,
    #[serde(default)]
    pub animation: Option<AnimationData>,
    /// Fixed-tick frame animation over the sprite's sheet cells.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sprite_animation: Option<SpriteAnimationData>,
}
