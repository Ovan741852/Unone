//! What an observation shows of an entity.
use std::collections::BTreeMap;

use serde::Serialize;

use super::EntityState;
use crate::{
    scene::{Mesh3DData, RigidBodyType, SpriteData},
    values::{Transform3DData, Vec2, quantize_observation, quantize_vec2, quantize_vec3},
};

#[derive(Debug, Clone, Serialize)]
pub struct EntitySnapshot {
    pub id: String,
    pub name: String,
    pub transform: Vec2,
    pub rotation: f64,
    pub scale: Vec2,
    pub transform3d: Option<Transform3DData>,
    pub sprite: Option<SpriteData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shader_material: Option<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub sprite_uniforms: BTreeMap<String, crate::ShaderUniform>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sprite_appearance: Option<crate::SpriteAppearanceMetadata>,
    pub mesh3d: Option<Mesh3DData>,
    pub rigidbody: Option<RigidBodySnapshot>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub animation: Option<AnimationSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AnimationSnapshot {
    pub asset: String,
    pub animation: String,
    #[serde(rename = "loop")]
    pub looping: bool,
    pub speed: f64,
    pub started_frame: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct RigidBodySnapshot {
    pub body_type: RigidBodyType,
    pub mass: f64,
    pub radius: f64,
    pub velocity: Vec2,
    pub restitution: f64,
}

impl EntityState {
    /// What an observation shows of this entity at `frame`: transforms and
    /// body numbers quantized, a sprite as it is with its playing frame.
    pub(in crate::world) fn observed(&self, frame: u64) -> EntitySnapshot {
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
