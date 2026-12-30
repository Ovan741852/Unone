//! The 2D body of an entity as a game moves it; the simulation itself is in `physics2d`.
use super::Entities;
use crate::{
    scene::RigidBodyType,
    values::{Vec2, validate_vec2},
};

impl Entities {
    pub(crate) fn velocity(&self, id: &str) -> Result<Vec2, String> {
        let entity = self.known(id)?;
        entity.rigidbody.as_ref().map(|body| body.velocity).ok_or_else(|| format!("Entity '{id}' has no RigidBody2D."))
    }

    pub(crate) fn set_velocity(&mut self, id: &str, velocity: Vec2) -> Result<(), String> {
        validate_vec2(velocity, "RigidBody2D velocity").map_err(|diagnostic| format!("{}: {}", diagnostic.code, diagnostic.explanation))?;
        let entity = self.known_mut(id)?;
        let body = entity.rigidbody.as_mut().ok_or_else(|| format!("Entity '{id}' has no RigidBody2D."))?;
        body.velocity = velocity;
        Ok(())
    }

    pub(crate) fn apply_impulse(&mut self, id: &str, impulse: Vec2) -> Result<(), String> {
        validate_vec2(impulse, "RigidBody2D impulse").map_err(|diagnostic| format!("{}: {}", diagnostic.code, diagnostic.explanation))?;
        let entity = self.known_mut(id)?;
        let body = entity.rigidbody.as_mut().ok_or_else(|| format!("Entity '{id}' has no RigidBody2D."))?;
        if body.body_type == RigidBodyType::Static {
            return Err(format!("Entity '{id}' is static and cannot receive an impulse."));
        }
        body.velocity.x += impulse.x / body.mass;
        body.velocity.y += impulse.y / body.mass;
        Ok(())
    }
}
