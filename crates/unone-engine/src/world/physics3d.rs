//! 3D bodies: what a scene declares, and entities standing where their bodies are.

use super::Entities;
use crate::{
    rigid3d::{PhysicsWorld3D, Pose3D},
    values::Vec3,
};

/// The bodies of a checked scene, each where its entity stands.
pub(super) fn of_scene(scene: crate::rigid3d::Physics3DScene, entities: &Entities) -> PhysicsWorld3D {
    let mut physics = PhysicsWorld3D::default();
    physics.set_gravity(scene.gravity).expect("validated gravity");
    for (id, body) in scene.bodies {
        let transform = entities.get(&id).and_then(|entity| entity.transform3d.as_ref()).expect("validated Transform3D");
        physics.add(id, body, Pose3D { position: transform.position, rotation: transform.rotation }).expect("validated body");
    }
    physics
}

/// Puts each entity where the solver says its body is.
pub(super) fn stand(entities: &mut Entities) -> impl FnMut(&str, Vec3, Vec3) {
    |id, position, rotation| {
        if let Some(transform) = entities.get_mut(id).and_then(|entity| entity.transform3d.as_mut()) {
            transform.position = position;
            transform.rotation = rotation;
        }
    }
}
