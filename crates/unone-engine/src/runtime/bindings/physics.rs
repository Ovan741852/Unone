//! `api.physics` (2D impulses) and `api.physics3d` (rigid bodies, joints,
//! queries and sphere sweeps).
use super::namespace::{Namespace, Whole};
#[cfg(feature = "physics2d")]
use super::namespace::Xy;
#[cfg(feature = "physics3d")]
use {
    super::namespace::Arg,
    super::value::{ObservationJson, lua_value_to_json},
    super::{Table, Value},
    crate::rigid3d::{Body3D, Cast3D, Joint3D, Overlap3D, PhysicsWorld3D, Pose3D, Ray3D},
    crate::world::{Vec3, World},
};

#[cfg(feature = "physics2d")]
pub(super) fn physics(ns: &Namespace<'_, Whole>) -> mlua::Result<()> {
    ns.change("applyImpulse", |sim, (id, Xy(impulse)): (String, Xy)| {
        sim.world_mut().apply_impulse(&id, impulse).map_err(mlua::Error::RuntimeError)
    })
}

#[cfg(feature = "physics3d")]
pub(super) fn physics3d(ns: &Namespace<'_, Whole>) -> mlua::Result<()> {
    ns.read("sweepSphere", |sim, SweepRequest(request): SweepRequest| {
        let result = crate::physics3d::sweep_sphere(&sim.world(), request).map_err(mlua::Error::RuntimeError)?;
        json(result)
    })?;
    bodies(ns)?;
    commands(ns)?;
    queries(ns)
}

/// The sphere sweep request, read as JSON.
#[cfg(feature = "physics3d")]
struct SweepRequest(crate::physics3d::SphereSweep);

#[cfg(feature = "physics3d")]
impl Arg for SweepRequest {
    type Raw = Table;
    fn decode(request: Table) -> mlua::Result<Self> {
        let mut value = lua_value_to_json(Value::Table(request)).map_err(request_invalid)?;
        if value["targets"].as_object().is_some_and(|v| v.is_empty()) {
            value["targets"] = serde_json::json!([]);
        }
        serde_json::from_value(value).map(SweepRequest).map_err(request_invalid)
    }
}

/// A request table read as JSON into `T`; a table that does not convert, or
/// does not fit `T`, is `PHYSICS3D_REQUEST_INVALID`.
#[cfg(feature = "physics3d")]
struct Decoded<T>(T);

#[cfg(feature = "physics3d")]
impl<T: serde::de::DeserializeOwned + Send + 'static> Arg for Decoded<T> {
    type Raw = Table;
    fn decode(value: Table) -> mlua::Result<Self> {
        serde_json::from_value(lua_value_to_json(Value::Table(value)).map_err(request_invalid)?)
            .map(Decoded)
            .map_err(request_invalid)
    }
}

#[cfg(feature = "physics3d")]
fn request_invalid(error: impl std::fmt::Display) -> mlua::Error {
    mlua::Error::RuntimeError(format!("PHYSICS3D_REQUEST_INVALID: {error}"))
}

/// `value` as JSON for Luau, serialized while the world is borrowed and
/// converted after, its numbers plain Luau numbers (a hit far from the origin
/// is not a save payload, so the save's integer limit does not apply).
#[cfg(feature = "physics3d")]
fn json(value: impl serde::Serialize) -> mlua::Result<ObservationJson> {
    serde_json::to_value(value).map(ObservationJson).map_err(mlua::Error::external)
}

#[cfg(feature = "physics3d")]
fn not_initialized() -> mlua::Error {
    mlua::Error::RuntimeError("PHYSICS3D_NOT_INITIALIZED: declare scene.physics3d or addBody first".into())
}

#[cfg(feature = "physics3d")]
fn physics_mut(world: &mut World) -> mlua::Result<&mut PhysicsWorld3D> {
    world.physics3d.as_mut().ok_or_else(not_initialized)
}

/// As [`physics_mut`], for a function that only looks.
#[cfg(feature = "physics3d")]
fn physics_ref(world: &World) -> mlua::Result<&PhysicsWorld3D> {
    world.physics3d.as_ref().ok_or_else(not_initialized)
}

/// Bodies and joints, added, looked at and removed.
#[cfg(feature = "physics3d")]
fn bodies(ns: &Namespace<'_, Whole>) -> mlua::Result<()> {
    // `definition` only looks; the world was borrowed mutably only because
    // the shared helper takes `&mut World`.
    ns.read("getBody", |sim, id: String| {
        json(physics_ref(&sim.world())?.definition(&id).map_err(mlua::Error::RuntimeError)?)
    })?;
    ns.change("addJoint", |sim, (id, Decoded(joint)): (String, Decoded<Joint3D>)| {
        physics_mut(&mut sim.world_mut())?.add_joint(id, joint).map_err(mlua::Error::RuntimeError)
    })?;
    ns.change("removeJoint", |sim, id: String| {
        physics_mut(&mut sim.world_mut())?.remove_joint(&id).map_err(mlua::Error::RuntimeError)
    })?;
    ns.change("addBody", |sim, (id, Decoded(config)): (String, Decoded<Body3D>)| {
        let mut world = sim.world_mut();
        let transform = world.get_transform3d(&id).map_err(mlua::Error::RuntimeError)?;
        let pose = Pose3D { position: transform.position, rotation: transform.rotation };
        if let Some(p) = &mut world.physics3d {
            p.add(id, config, pose).map_err(mlua::Error::RuntimeError)?;
        } else {
            let mut p = PhysicsWorld3D::default();
            p.add(id, config, pose).map_err(mlua::Error::RuntimeError)?;
            world.physics3d = Some(p);
        }
        Ok(())
    })?;
    for method in ["removeBody", "clearForces"] {
        ns.change(method, move |sim, id: String| {
            let mut world = sim.world_mut();
            let p = physics_mut(&mut world)?;
            if method == "removeBody" { p.remove(&id) } else { p.clear_forces(&id) }.map_err(mlua::Error::RuntimeError)
        })?;
    }
    Ok(())
}

/// Velocities, impulses, forces, poses and gravity.
#[cfg(feature = "physics3d")]
fn commands(ns: &Namespace<'_, Whole>) -> mlua::Result<()> {
    for method in ["setVelocity", "setAngularVelocity", "applyImpulse", "applyTorqueImpulse", "addForce", "addTorque"] {
        ns.change(method, move |sim, (id, Decoded(value)): (String, Decoded<Vec3>)| {
            physics_mut(&mut sim.world_mut())?.vector_command(&id, value, method).map_err(mlua::Error::RuntimeError)
        })?;
    }
    for method in ["teleport", "moveKinematic"] {
        ns.change(method, move |sim, (id, Decoded(pose)): (String, Decoded<Pose3D>)| {
            let mut world = sim.world_mut();
            physics_mut(&mut world)?.move_body(&id, pose, method == "moveKinematic").map_err(mlua::Error::RuntimeError)?;
            if method == "teleport" {
                let world = &mut *world;
                world.physics3d.as_ref().unwrap().sync(&mut world.entities);
            }
            Ok(())
        })?;
    }
    ns.change("setGravity", |sim, Decoded(value): Decoded<Vec3>| {
        physics_mut(&mut sim.world_mut())?.set_gravity(value).map_err(mlua::Error::RuntimeError)
    })
}

/// Snapshots, contacts and queries. Raycasts, casts and overlaps refresh the
/// query structures first, so they change the world.
#[cfg(feature = "physics3d")]
fn queries(ns: &Namespace<'_, Whole>) -> mlua::Result<()> {
    ns.read("snapshot", |sim, (): ()| json(sim.world().physics3d.as_ref().map(|p| p.snapshot())))?;
    ns.read("contacts", |sim, (): ()| {
        json(sim.world().physics3d.as_ref().map(|p| p.contacts.clone()).unwrap_or_default())
    })?;
    ns.change("raycast", |sim, Decoded(request): Decoded<Ray3D>| {
        json(physics_mut(&mut sim.world_mut())?.raycast(request).map_err(mlua::Error::RuntimeError)?)
    })?;
    ns.change("castShape", |sim, Decoded(request): Decoded<Cast3D>| {
        json(physics_mut(&mut sim.world_mut())?.cast(request).map_err(mlua::Error::RuntimeError)?)
    })?;
    ns.change("overlap", |sim, Decoded(request): Decoded<Overlap3D>| {
        json(physics_mut(&mut sim.world_mut())?.overlap(request).map_err(mlua::Error::RuntimeError)?)
    })
}
