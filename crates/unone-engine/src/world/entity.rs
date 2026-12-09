//! Entities: what one holds (sprite, animation, transforms) and the World
//! operations that spawn, change and remove them.

use serde::{Deserialize, Serialize};

use std::collections::BTreeMap;

use super::{
    AnimationSnapshot, EntitySnapshot, SpriteAnimationState, SpriteData, RigidBodySnapshot, RigidBodyState, SceneEntity, Transform2DData, Transform3DData, Vec2, World, math::default_scale2d,
    math::{quantize_observation, quantize_vec2, quantize_vec3}, validate_scale3d, validate_transform2d,
    validate_vec2, validate_vec3,
};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Mesh3DData {
    pub asset: String,
    #[serde(default = "default_true")]
    pub visible: bool,
    /// A material the scene declares or api.material.set added (docs/materials.md).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material: Option<String>,
}

/// Skeletal animation state an entity publishes for a host to play.
///
/// The engine stores which clip is selected and since which frame; it does not
/// evaluate bones, meshes or blending. The only declared asset kind for this
/// today is Spine, and the host owns that runtime.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AnimationData {
    pub asset: String,
    pub animation: String,
    #[serde(default = "default_true", rename = "loop")]
    pub looping: bool,
    #[serde(default = "default_speed")]
    pub speed: f64,
}

fn default_speed() -> f64 {
    1.0
}

pub(super) fn default_true() -> bool {
    true
}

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

impl World {
    pub(super) fn entity_state(entity: SceneEntity, frame: u64, clip_start: u64) -> EntityState {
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
                started_frame: frame,
            }),
            sprite_animation: entity.sprite_animation.map(|clip| SpriteAnimationState {
                clip,
                started_frame: clip_start,
            }),
        }
    }

    fn unique_entity_id(&self, name: &str) -> String {
        let base = if name.is_empty() { "entity" } else { name };
        let mut id = base.to_string();
        let mut index = 2;
        while self.entities.contains_key(&id) {
            id = format!("{base}_{index}");
            index += 1;
        }
        id
    }

    /// Create an entity from the same component fields a scene entity declares
    /// (sprite, mesh3d, transform, transform3d, rigidbody, animation, ...).
    /// spawn assigns `id` and `name`; unknown fields and invalid values fail
    /// exactly as they would in scene JSON, and nothing is created on failure.
    pub(crate) fn spawn_with(&mut self, name: &str, components: serde_json::Value) -> Result<String, String> {
        let mut fields = match components {
            serde_json::Value::Object(fields) => fields,
            serde_json::Value::Array(values) if values.is_empty() => serde_json::Map::new(),
            _ => return Err("ENTITY_COMPONENTS_INVALID: components must be a table of scene entity fields".into()),
        };
        for reserved in ["id", "name"] {
            if fields.contains_key(reserved) {
                return Err(format!("ENTITY_COMPONENTS_INVALID: '{reserved}' is assigned by entity.spawn; pass the name as its first argument"));
            }
        }
        let id = self.unique_entity_id(name);
        fields.insert("id".into(), serde_json::Value::String(id.clone()));
        fields.insert("name".into(), serde_json::Value::String(name.to_string()));
        let entity: SceneEntity = serde_json::from_value(serde_json::Value::Object(fields))
            .map_err(|error| format!("ENTITY_COMPONENTS_INVALID: {error}"))?;
        crate::scene::validate_runtime_entity(&entity)
            .map_err(|diagnostic| format!("{}: {}", diagnostic.code, diagnostic.explanation))?;
        if let Some(material) = entity.mesh3d.as_ref().and_then(|mesh| mesh.material.as_ref())
            && !self.materials.contains_key(material)
        {
            return Err(format!("MATERIAL_UNKNOWN: Entity '{id}' mesh3d names material '{material}', which no scene declaration or api.material.set added"));
        }
        if let Some(material) = &entity.shader_material
            && (entity.sprite.is_none() || !self.shader_materials.contains_key(material))
        {
            return Err(format!("SHADER_MATERIAL_REFERENCE_INVALID: Entity '{id}' needs a sprite and a declared shader material '{material}'"));
        }
        let state = Self::entity_state(entity, self.frame, self.clip_start());
        self.entities.insert(id.clone(), state);
        Ok(id)
    }

    pub(crate) fn spawn(&mut self, name: &str) -> String {
        let id = self.unique_entity_id(name);
        self.entities.insert(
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

    /// Remove an entity and everything attached to it.
    ///
    /// `entity.spawn` existed with no counterpart, so "defeated" had to mean
    /// "moved somewhere off screen", which leaves a body still colliding and
    /// still costing a physics step.
    pub(crate) fn despawn(&mut self, id: &str) -> Result<(), String> {
        if self.entities.remove(id).is_none() {
            return Err(format!("Entity '{id}' does not exist; cannot remove it."));
        }
        self.physics2d.forget(id);
        #[cfg(feature = "physics3d")]
        if let Some(p) = &mut self.physics3d
            && p.contains(id) {
                p.remove(id)?;
        }
        Ok(())
    }

    /// Select the animation clip an entity publishes to the host.
    pub(crate) fn play_animation(
        &mut self,
        id: &str,
        animation: &str,
        asset: Option<String>,
        looping: Option<bool>,
        speed: Option<f64>,
    ) -> Result<(), String> {
        let frame = self.frame;
        let Some(entity) = self.entities.get_mut(id) else {
            return Err(format!(
                "Entity '{id}' does not exist; cannot play animation."
            ));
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
                return Err(format!(
                    "Entity '{id}' has no animation asset declared by the scene; play must provide an asset."
                ));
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
        entity.animation = Some(AnimationState {
            asset,
            animation: animation.to_string(),
            looping,
            speed,
            started_frame: frame,
        });
        Ok(())
    }

    pub(crate) fn stop_animation(&mut self, id: &str) -> Result<(), String> {
        let Some(entity) = self.entities.get_mut(id) else {
            return Err(format!(
                "Entity '{id}' does not exist; cannot stop animation."
            ));
        };
        entity.animation = None;
        Ok(())
    }

    pub(crate) fn get_transform3d(&self, id: &str) -> Result<Transform3DData, String> {
        let entity = self
            .entities
            .get(id)
            .ok_or_else(|| format!("Entity '{id}' does not exist."))?;
        entity
            .transform3d
            .clone()
            .ok_or_else(|| format!("Entity '{id}' has no Transform3D."))
    }

    pub(crate) fn get_transform2d(&self, id: &str) -> Result<Transform2DData, String> {
        let entity = self
            .entities
            .get(id)
            .ok_or_else(|| format!("Entity '{id}' does not exist."))?;
        if entity.transform3d.is_some() {
            return Err(format!("ENTITY_DIMENSION_MISMATCH: '{id}' has Transform3D; use getTransform3D"));
        }
        Ok(Transform2DData {
            position: entity.transform,
            rotation: entity.rotation,
            scale: entity.scale,
        })
    }

    pub(crate) fn set_position(&mut self, id: &str, position: Vec2) -> Result<(), String> {
        validate_vec2(position, "Entity position")
            .map_err(|diagnostic| format!("{}: {}", diagnostic.code, diagnostic.explanation))?;
        let entity = self
            .entities
            .get_mut(id)
            .ok_or_else(|| format!("Entity '{id}' does not exist."))?;
        if entity.transform3d.is_some() {
            return Err(format!("ENTITY_DIMENSION_MISMATCH: '{id}' has Transform3D; use setTransform3D or physics3d movement APIs"));
        }
        entity.transform = position;
        Ok(())
    }

    pub(crate) fn set_transform2d(
        &mut self,
        id: &str,
        transform: Transform2DData,
    ) -> Result<(), String> {
        validate_transform2d(
            transform.position,
            transform.rotation,
            transform.scale,
            "Transform2D",
        )
        .map_err(|diagnostic| diagnostic.explanation.clone())?;
        let entity = self
            .entities
            .get_mut(id)
            .ok_or_else(|| format!("Entity '{id}' does not exist."))?;
        if entity.transform3d.is_some() {
            return Err(format!("ENTITY_DIMENSION_MISMATCH: '{id}' has Transform3D; use setTransform3D or physics3d movement APIs"));
        }
        entity.transform = transform.position;
        entity.rotation = transform.rotation;
        entity.scale = transform.scale;
        Ok(())
    }

    pub(crate) fn set_transform3d(
        &mut self,
        id: &str,
        transform: Transform3DData,
    ) -> Result<(), String> {
        #[cfg(feature = "physics3d")]
        if self.physics3d.as_ref().is_some_and(|p| p.contains(id)) {
            return Err("PHYSICS3D_OWNERSHIP: use physics3d.teleport or moveKinematic for a physics-owned Transform3D".into());
        }
        validate_vec3(transform.position, "Transform3D position")
            .map_err(|diagnostic| diagnostic.explanation.clone())?;
        validate_vec3(transform.rotation, "Transform3D rotation")
            .map_err(|diagnostic| diagnostic.explanation.clone())?;
        validate_scale3d(transform.scale).map_err(|diagnostic| diagnostic.explanation.clone())?;
        let entity = self
            .entities
            .get_mut(id)
            .ok_or_else(|| format!("Entity '{id}' does not exist."))?;
        if entity.transform3d.is_none() {
            return Err(format!("Entity '{id}' has no Transform3D."));
        }
        entity.transform3d = Some(transform);
        Ok(())
    }
}

impl EntityState {
    /// What an observation shows of this entity at `frame`: transforms and
    /// body numbers quantized, a sprite as it is with its playing frame.
    pub(super) fn observed(&self, frame: u64) -> EntitySnapshot {
        EntitySnapshot {
            id: self.id.clone(),
            name: self.name.clone(),
            transform: Vec2 {
                x: quantize_observation(self.transform.x),
                y: quantize_observation(self.transform.y),
            },
            rotation: quantize_observation(self.rotation),
            scale: quantize_vec2(self.scale),
            transform3d: self.transform3d.as_ref().map(|transform| {
                Transform3DData {
                    position: quantize_vec3(transform.position),
                    rotation: quantize_vec3(transform.rotation),
                    scale: quantize_vec3(transform.scale),
                }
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
                velocity: Vec2 {
                    x: quantize_observation(body.velocity.x),
                    y: quantize_observation(body.velocity.y),
                },
                restitution: quantize_observation(body.restitution),
            }),
            animation: self.animation.as_ref().map(|animation| {
                AnimationSnapshot {
                    asset: animation.asset.clone(),
                    animation: animation.animation.clone(),
                    looping: animation.looping,
                    speed: quantize_observation(animation.speed),
                    started_frame: animation.started_frame,
                }
            }),
        }
    }
}
