//! Opt-in rigid-body simulation. Gameplay commands and collision responses stay in Lua.
#[cfg(feature = "physics3d")]
use crate::world::EntityState;
use crate::world::Vec3;
#[cfg(feature = "physics3d")]
use rapier3d::{
    na::{Isometry3, Translation3, UnitQuaternion},
    prelude::*,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
#[cfg(feature = "physics3d")]
use std::collections::BTreeSet;

#[cfg(feature = "physics3d")]
const MAX_BODIES: usize = 16384;
#[cfg(all(test, feature = "physics3d"))]
#[path = "rigid3d_tests.rs"]
mod tests;
fn one() -> f64 {
    1.0
}
fn friction() -> f64 {
    0.5
}
fn yes() -> bool {
    true
}
fn all() -> i32 {
    -1
}
fn gravity() -> Vec3 {
    Vec3 {
        x: 0.,
        y: -9.81,
        z: 0.,
    }
}
#[cfg(feature = "physics3d")]
fn v(a: Vec3) -> Vector<f32> {
    Vector::new(a.x as f32, a.y as f32, a.z as f32)
}
#[cfg(feature = "physics3d")]
fn out(a: Vector<f32>) -> Vec3 {
    Vec3 {
        x: a.x as f64,
        y: a.y as f64,
        z: a.z as f64,
    }
}
#[cfg(feature = "physics3d")]
fn check(a: Vec3) -> Result<(), String> {
    if [a.x, a.y, a.z]
        .iter()
        .all(|x| x.is_finite() && x.abs() <= 100000.)
    {
        Ok(())
    } else {
        Err("PHYSICS3D_INVALID: vector must be finite within +/-100000".into())
    }
}
#[cfg(feature = "physics3d")]
fn positive(x: f64) -> bool {
    x.is_finite() && (0.0001..=10000.).contains(&x)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Shape3D {
    Sphere {
        radius: f64,
    },
    Box {
        half_extents: Vec3,
    },
    Capsule {
        half_height: f64,
        radius: f64,
    },
    Convex {
        vertices: Vec<Vec3>,
    },
    Trimesh {
        vertices: Vec<Vec3>,
        indices: Vec<[u32; 3]>,
    },
}
#[cfg(feature = "physics3d")]
impl Shape3D {
    fn build(&self) -> Result<SharedShape, String> {
        let invalid = || {
            "PHYSICS3D_SHAPE_INVALID: dimensions [0.0001,10000]; convex 4..256 vertices; static trimesh <=8192 vertices/16384 triangles, nondegenerate valid indices".to_string()
        };
        Ok(match self {
            Self::Sphere { radius } if positive(*radius) => SharedShape::ball(*radius as f32),
            Self::Box { half_extents: e } if positive(e.x) && positive(e.y) && positive(e.z) => {
                SharedShape::cuboid(e.x as f32, e.y as f32, e.z as f32)
            }
            Self::Capsule {
                half_height: h,
                radius: r,
            } if positive(*h) && positive(*r) => SharedShape::capsule_y(*h as f32, *r as f32),
            Self::Convex { vertices } if (4..=256).contains(&vertices.len()) => {
                for p in vertices {
                    check(*p)?;
                }
                SharedShape::convex_hull(
                    &vertices
                        .iter()
                        .map(|p| Point::from(v(*p)))
                        .collect::<Vec<_>>(),
                )
                .ok_or_else(invalid)?
            }
            Self::Trimesh { vertices, indices }
                if (3..=8192).contains(&vertices.len()) && (1..=16384).contains(&indices.len()) =>
            {
                for p in vertices {
                    check(*p)?;
                }
                for t in indices {
                    if t.iter().any(|i| *i as usize >= vertices.len()) {
                        return Err(invalid());
                    }
                    let [a, b, c] = t.map(|i| v(vertices[i as usize]));
                    if (b - a).cross(&(c - a)).norm_squared() < 1e-12 {
                        return Err(invalid());
                    }
                }
                SharedShape::trimesh(
                    vertices.iter().map(|p| Point::from(v(*p))).collect(),
                    indices.clone(),
                )
                .map_err(|e| e.to_string())?
            }
            _ => return Err(invalid()),
        })
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum BodyKind {
    Dynamic,
    Static,
    Kinematic,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Body3D {
    pub body_type: BodyKind,
    pub shape: Shape3D,
    #[serde(default = "one")]
    pub mass: f64,
    #[serde(default)]
    pub velocity: Vec3,
    #[serde(default)]
    pub angular_velocity: Vec3,
    #[serde(default = "friction")]
    pub friction: f64,
    #[serde(default)]
    pub restitution: f64,
    #[serde(default)]
    pub linear_damping: f64,
    #[serde(default)]
    pub angular_damping: f64,
    #[serde(default = "one")]
    pub gravity_scale: f64,
    #[serde(default)]
    pub sensor: bool,
    #[serde(default)]
    pub ccd: bool,
    #[serde(default)]
    pub lock_rotation: bool,
    #[serde(default = "yes")]
    pub can_sleep: bool,
    #[serde(default = "all")]
    pub membership: i32,
    #[serde(default = "all")]
    pub filter: i32,
}
#[cfg(feature = "physics3d")]
impl Body3D {
    fn validate(&self) -> Result<(), String> {
        check(self.velocity)?;
        check(self.angular_velocity)?;
        if !positive(self.mass)
            || ![self.friction, self.linear_damping, self.angular_damping]
                .iter()
                .all(|x| x.is_finite() && *x >= 0. && *x <= 1000.)
            || !self.restitution.is_finite()
            || !(0. ..=1.).contains(&self.restitution)
            || !self.gravity_scale.is_finite()
            || self.gravity_scale.abs() > 1000.
        {
            return Err("PHYSICS3D_BODY_INVALID: mass [0.0001,10000], friction/damping [0,1000], restitution [0,1], gravity_scale +/-1000".into());
        }
        if matches!(self.shape, Shape3D::Trimesh { .. }) && self.body_type != BodyKind::Static {
            return Err(
                "PHYSICS3D_BODY_INVALID: trimesh requires static; use convex for moving bodies"
                    .into(),
            );
        }
        self.shape.build()?;
        Ok(())
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Physics3DScene {
    #[serde(default = "gravity")]
    pub gravity: Vec3,
    #[serde(default)]
    pub bodies: BTreeMap<String, Body3D>,
}
#[cfg(feature = "physics3d")]
impl Physics3DScene {
    pub fn validate(&self, scene: &crate::world::SceneFile) -> Result<(), String> {
        check(self.gravity)?;
        if self.bodies.len() > MAX_BODIES {
            return Err("PHYSICS3D_BODY_LIMIT: maximum 16384 bodies".into());
        }
        for (id, body) in &self.bodies {
            body.validate()?;
            let transform = scene
                .entities
                .iter()
                .find(|e| e.id == *id)
                .and_then(|e| e.transform3d.as_ref())
                .ok_or_else(|| format!("PHYSICS3D_ENTITY_MISSING: {id} requires Transform3D"))?;
            check(transform.position)?;
            check(transform.rotation)?;
        }
        Ok(())
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Pose3D {
    pub position: Vec3,
    #[serde(default)]
    pub rotation: Vec3,
}
#[cfg(feature = "physics3d")]
fn pose(p: &Pose3D) -> Result<Isometry3<f32>, String> {
    check(p.position)?;
    check(p.rotation)?;
    Ok(Isometry3::from_parts(
        Translation3::from(v(p.position)),
        UnitQuaternion::from_euler_angles(
            p.rotation.x as f32,
            p.rotation.y as f32,
            p.rotation.z as f32,
        ),
    ))
}
#[derive(Debug, Clone, Serialize)]
pub struct BodyState3D {
    pub body_type: BodyKind,
    pub position: Vec3,
    pub rotation: [f32; 4],
    pub velocity: Vec3,
    pub angular_velocity: Vec3,
    pub sleeping: bool,
    pub sensor: bool,
    pub definition_digest: String,
}
#[derive(Debug, Clone, Serialize)]
pub struct Collision3D {
    pub a: String,
    pub b: String,
    pub sensor: bool,
    pub normal: Vec3,
    pub impulse: f32,
    pub phase: &'static str,
}
#[derive(Debug, Clone, Serialize)]
pub struct Snapshot3D {
    pub gravity: Vec3,
    pub bodies: BTreeMap<String, BodyState3D>,
    pub contacts: Vec<Collision3D>,
    pub joints: BTreeMap<String, Joint3D>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum JointKind3D {
    Fixed {},
    Spherical {},
    Revolute {
        axis: Vec3,
        #[serde(default)]
        limits: Option<[f64; 2]>,
    },
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Joint3D {
    pub body_a: String,
    pub body_b: String,
    pub anchor_a: Vec3,
    pub anchor_b: Vec3,
    pub joint: JointKind3D,
    #[serde(default)]
    pub contacts_enabled: bool,
}

#[cfg(feature = "physics3d")]
mod world;
#[cfg(feature = "physics3d")]
pub(crate) use world::PhysicsWorld3D;

#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Query3DFilter {
    #[serde(default = "all")]
    pub membership: i32,
    #[serde(default = "all")]
    pub filter: i32,
    #[serde(default)]
    pub exclude: Option<String>,
    #[serde(default)]
    pub include_sensors: bool,
}
impl Default for Query3DFilter {
    fn default() -> Self {
        Self {
            membership: all(),
            filter: all(),
            exclude: None,
            include_sensors: false,
        }
    }
}
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Ray3D {
    pub from: Vec3,
    pub to: Vec3,
    #[serde(default)]
    pub filter: Query3DFilter,
}
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Cast3D {
    pub pose: Pose3D,
    pub to: Vec3,
    pub shape: Shape3D,
    #[serde(default)]
    pub filter: Query3DFilter,
}
#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Overlap3D {
    pub pose: Pose3D,
    pub shape: Shape3D,
    #[serde(default)]
    pub filter: Query3DFilter,
}
#[derive(Debug, Serialize)]
pub struct QueryHit3D {
    pub id: String,
    pub fraction: f32,
    pub point: Vec3,
    pub normal: Vec3,
}
#[cfg(not(feature = "physics3d"))]
impl Physics3DScene {
    pub fn validate(&self, _: &crate::world::SceneFile) -> Result<(), String> {
        Err("SYSTEM_NOT_COMPILED: scene.physics3d requires a runtime built with physics3d; rebuild for this project or remove the physics scene.".into())
    }
}
