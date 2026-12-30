//! Entities: what one holds (sprite, animation, transforms), and the store that
//! spawns, changes and removes them. What it does to a sprite is in `sprite` and
//! `sprite_appearance`, to a 2D body in `body`.

use std::collections::BTreeMap;

use super::{AnimationSnapshot, Clock, EntitySnapshot, RigidBodySnapshot, RigidBodyState};
use crate::{
    scene::{Mesh3DData, SceneEntity, SpriteData},
    values::{
        Transform2DData, Transform3DData, Vec2, default_scale2d, quantize_observation, quantize_vec2, quantize_vec3, validate_scale3d,
        validate_transform2d, validate_vec2, validate_vec3,
    },
};

mod body;
mod sprite;
mod sprite_appearance;

pub(crate) use sprite::SpriteAnimationState;
pub(crate) use sprite_appearance::Look;

#[derive(Debug, Clone)]
pub(crate) struct EntityState {
    pub id: String,
    pub name: String,
    pub transform: Vec2,
    pub rotation: f64,
    pub scale: Vec2,
    pub transform3d: Option<Transform3DData>,
    pub sprite: Option<SpriteData>,
    pub shader_material: Option<String>,
    pub sprite_uniforms: BTreeMap<String, crate::ShaderUniform>,
    pub sprite_appearance: Option<crate::SpriteAppearanceMetadata>,
    pub mesh3d: Option<Mesh3DData>,
    pub rigidbody: Option<RigidBodyState>,
    pub animation: Option<AnimationState>,
    pub sprite_animation: Option<SpriteAnimationState>,
}

#[derive(Debug, Clone)]
pub(crate) struct AnimationState {
    pub asset: String,
    pub animation: String,
    pub looping: bool,
    pub speed: f64,
    pub started_frame: u64,
}

/// Every entity by id. The rest of the engine asks here; only the world's own
/// parts (physics, tweens) reach into one to move it.
#[derive(Debug, Clone, Default)]
pub(crate) struct Entities(BTreeMap<String, EntityState>);

impl Entities {
    pub(crate) fn get(&self, id: &str) -> Option<&EntityState> {
        self.0.get(id)
    }

    pub(crate) fn contains(&self, id: &str) -> bool {
        self.0.contains_key(id)
    }

    pub(super) fn get_mut(&mut self, id: &str) -> Option<&mut EntityState> {
        self.0.get_mut(id)
    }

    pub(super) fn known(&self, id: &str) -> Result<&EntityState, String> {
        self.0.get(id).ok_or_else(|| format!("Entity '{id}' does not exist."))
    }

    pub(super) fn known_mut(&mut self, id: &str) -> Result<&mut EntityState, String> {
        self.0.get_mut(id).ok_or_else(|| format!("Entity '{id}' does not exist."))
    }

    #[cfg(test)]
    pub(super) fn of(entities: BTreeMap<String, EntityState>) -> Self {
        Self(entities)
    }

    /// Changes one in a way no caller can, to test what then follows.
    #[cfg(test)]
    pub(crate) fn alter(&mut self, id: &str, change: impl FnOnce(&mut EntityState)) {
        change(self.0.get_mut(id).unwrap());
    }

    pub(super) fn all(&self) -> &BTreeMap<String, EntityState> {
        &self.0
    }

    pub(super) fn all_mut(&mut self) -> &mut BTreeMap<String, EntityState> {
        &mut self.0
    }

    /// Adds a checked scene entity, or replaces the one with its id.
    pub(super) fn add(&mut self, entity: SceneEntity, clock: &Clock) {
        self.0.insert(entity.id.clone(), EntityState::of_scene(entity, clock));
    }

    /// Whether there was such an entity.
    pub(super) fn remove(&mut self, id: &str) -> bool {
        self.0.remove(id).is_some()
    }

    /// `name`, numbered from 2 when an entity has it.
    pub(super) fn free_id(&self, name: &str) -> String {
        let base = if name.is_empty() { "entity" } else { name };
        let mut id = base.to_string();
        let mut index = 2;
        while self.0.contains_key(&id) {
            id = format!("{base}_{index}");
            index += 1;
        }
        id
    }

    /// An entity with a 2D place and nothing else; its id.
    pub(crate) fn spawn(&mut self, name: &str) -> String {
        let id = self.free_id(name);
        self.0.insert(
            id.clone(),
            EntityState {
                id: id.clone(),
                name: name.to_string(),
                transform: Vec2::default(),
                rotation: 0.0,
                scale: default_scale2d(),
                transform3d: None,
                sprite: None,
                shader_material: None,
                sprite_uniforms: BTreeMap::new(),
                sprite_appearance: None,
                mesh3d: None,
                rigidbody: None,
                animation: None,
                sprite_animation: None,
            },
        );
        id
    }

    /// Where a Transform3D entity stands.
    pub(crate) fn standing(&self, id: &str) -> Option<crate::values::Vec3> {
        Some(self.get(id)?.transform3d.as_ref()?.position)
    }

    /// Select the animation clip an entity publishes to the host.
    pub(crate) fn play_animation(
        &mut self,
        id: &str,
        animation: &str,
        asset: Option<String>,
        looping: Option<bool>,
        speed: Option<f64>,
        frame: u64,
    ) -> Result<(), String> {
        let Some(entity) = self.0.get_mut(id) else {
            return Err(format!("Entity '{id}' does not exist; cannot play animation."));
        };
        if animation.trim().is_empty() {
            return Err("Animation name must not be empty.".to_string());
        }
        let speed = speed.unwrap_or(1.0);
        if !speed.is_finite() || speed <= 0.0 {
            return Err("Animation speed must be a finite number greater than 0.".to_string());
        }
        let asset = match (asset, entity.animation.as_ref()) {
            (Some(asset), _) => asset,
            (None, Some(existing)) => existing.asset.clone(),
            (None, None) => {
                return Err(format!("Entity '{id}' has no animation asset declared by the scene; play must provide an asset."));
            }
        };
        if asset.trim().is_empty() {
            return Err("Animation asset must not be empty.".to_string());
        }
        let looping = looping.unwrap_or(true);
        let unchanged = entity.animation.as_ref().is_some_and(|current| {
            current.asset == asset
                && current.animation == animation
                && current.looping == looping
                && (current.speed - speed).abs() < f64::EPSILON
        });
        if unchanged {
            return Ok(());
        }
        entity.animation = Some(AnimationState { asset, animation: animation.to_string(), looping, speed, started_frame: frame });
        Ok(())
    }

    pub(crate) fn stop_animation(&mut self, id: &str) -> Result<(), String> {
        let Some(entity) = self.0.get_mut(id) else {
            return Err(format!("Entity '{id}' does not exist; cannot stop animation."));
        };
        entity.animation = None;
        Ok(())
    }

    pub(crate) fn transform3d(&self, id: &str) -> Result<Transform3DData, String> {
        let entity = self.known(id)?;
        entity.transform3d.clone().ok_or_else(|| format!("Entity '{id}' has no Transform3D."))
    }

    pub(crate) fn transform2d(&self, id: &str) -> Result<Transform2DData, String> {
        let entity = self.known(id)?;
        if entity.transform3d.is_some() {
            return Err(format!("ENTITY_DIMENSION_MISMATCH: '{id}' has Transform3D; use getTransform3D"));
        }
        Ok(Transform2DData { position: entity.transform, rotation: entity.rotation, scale: entity.scale })
    }

    pub(crate) fn set_position(&mut self, id: &str, position: Vec2) -> Result<(), String> {
        validate_vec2(position, "Entity position").map_err(|diagnostic| format!("{}: {}", diagnostic.code, diagnostic.explanation))?;
        let entity = self.known_mut(id)?;
        if entity.transform3d.is_some() {
            return Err(format!("ENTITY_DIMENSION_MISMATCH: '{id}' has Transform3D; use setTransform3D or physics3d movement APIs"));
        }
        entity.transform = position;
        Ok(())
    }

    pub(crate) fn set_transform2d(&mut self, id: &str, transform: Transform2DData) -> Result<(), String> {
        validate_transform2d(transform.position, transform.rotation, transform.scale, "Transform2D")
            .map_err(|diagnostic| diagnostic.explanation.clone())?;
        let entity = self.known_mut(id)?;
        if entity.transform3d.is_some() {
            return Err(format!("ENTITY_DIMENSION_MISMATCH: '{id}' has Transform3D; use setTransform3D or physics3d movement APIs"));
        }
        entity.transform = transform.position;
        entity.rotation = transform.rotation;
        entity.scale = transform.scale;
        Ok(())
    }

    /// `World::set_transform3d` first makes sure that physics does not own it.
    pub(super) fn set_transform3d(&mut self, id: &str, transform: Transform3DData) -> Result<(), String> {
        validate_vec3(transform.position, "Transform3D position").map_err(|diagnostic| diagnostic.explanation.clone())?;
        validate_vec3(transform.rotation, "Transform3D rotation").map_err(|diagnostic| diagnostic.explanation.clone())?;
        validate_scale3d(transform.scale).map_err(|diagnostic| diagnostic.explanation.clone())?;
        let entity = self.known_mut(id)?;
        if entity.transform3d.is_none() {
            return Err(format!("Entity '{id}' has no Transform3D."));
        }
        entity.transform3d = Some(transform);
        Ok(())
    }
}

impl EntityState {
    /// What a checked scene entity starts as. A Spine clip starts on the present frame, a sprite's on the first
    /// that can show it.
    fn of_scene(entity: SceneEntity, clock: &Clock) -> Self {
        EntityState {
            rigidbody: entity.rigidbody.map(|body| RigidBodyState {
                body_type: body.body_type,
                mass: body.mass,
                radius: body.radius,
                velocity: body.velocity,
                restitution: body.restitution,
            }),
            id: entity.id,
            name: entity.name,
            transform: entity.transform,
            rotation: entity.rotation,
            scale: entity.scale,
            transform3d: entity.transform3d,
            sprite: entity.sprite,
            shader_material: entity.shader_material,
            sprite_uniforms: BTreeMap::new(),
            sprite_appearance: None,
            mesh3d: entity.mesh3d,
            animation: entity.animation.map(|animation| AnimationState {
                asset: animation.asset,
                animation: animation.animation,
                looping: animation.looping,
                speed: animation.speed,
                started_frame: clock.frame(),
            }),
            sprite_animation: entity.sprite_animation.map(|clip| SpriteAnimationState { clip, started_frame: clock.first_shown() }),
        }
    }

    /// What an observation shows of this entity at `frame`: transforms and
    /// body numbers quantized, a sprite as it is with its playing frame.
    pub(super) fn observed(&self, frame: u64) -> EntitySnapshot {
        EntitySnapshot {
            id: self.id.clone(),
            name: self.name.clone(),
            transform: quantize_vec2(self.transform),
            rotation: quantize_observation(self.rotation),
            scale: quantize_vec2(self.scale),
            transform3d: self.transform3d.as_ref().map(|transform| Transform3DData {
                position: quantize_vec3(transform.position),
                rotation: quantize_vec3(transform.rotation),
                scale: quantize_vec3(transform.scale),
            }),
            sprite: self.sprite.as_ref().map(|sprite| {
                let mut sprite = sprite.clone();
                if let Some(playing) = &self.sprite_animation {
                    sprite.frame = playing.at(frame).0;
                }
                sprite
            }),
            shader_material: self.shader_material.clone(),
            sprite_uniforms: self.sprite_uniforms.clone(),
            sprite_appearance: self.sprite_appearance.clone(),
            mesh3d: self.mesh3d.clone(),
            rigidbody: self.rigidbody.as_ref().map(|body| RigidBodySnapshot {
                body_type: body.body_type,
                mass: quantize_observation(body.mass),
                radius: quantize_observation(body.radius),
                velocity: quantize_vec2(body.velocity),
                restitution: quantize_observation(body.restitution),
            }),
            animation: self.animation.as_ref().map(|animation| AnimationSnapshot {
                asset: animation.asset.clone(),
                animation: animation.animation.clone(),
                looping: animation.looping,
                speed: quantize_observation(animation.speed),
                started_frame: animation.started_frame,
            }),
        }
    }
}
