//! Entities: what one holds (sprite, animation, transforms) and the World
//! operations that spawn, change and remove them.

use serde::{Deserialize, Serialize};

use std::collections::BTreeMap;

use super::{
    RigidBodyState, SceneEntity, Transform2DData, Transform3DData, Vec2, World, math::default_scale2d,
    validate_scale3d, validate_transform2d, validate_vec2, validate_vec3,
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

/// A clip of sprite sheet cells the engine steps on the fixed tick.
///
/// The engine resolves the current cell into `sprite.frame` every observation,
/// so hosts only map a cell to texture coordinates and replays stay exact.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SpriteAnimationData {
    /// Sheet cells in play order, numbered from 0 left to right, then top to
    /// bottom. A cell may repeat to hold it longer.
    pub frames: Vec<u32>,
    /// Cells per second of fixed-tick time.
    pub fps: f64,
    #[serde(default = "default_true", rename = "loop")]
    pub looping: bool,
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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SpriteData {
    pub asset: String,
    #[serde(default = "default_sprite_size")]
    pub size: Vec2,
    #[serde(default = "default_true")]
    pub visible: bool,
    /// Painter layer. Lower layers are drawn first; inside a layer `order`
    /// decides, then the ascending entity id, the portable tie-break of hosts.
    #[serde(default)]
    pub layer: i32,
    /// Splits the texture into equal cells so the sprite draws one of them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sheet: Option<SpriteSheet>,
    /// Sheet cell to draw, numbered from 0 left to right, then top to bottom.
    /// While a sprite animation plays, observations carry its current cell.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub frame: u32,
    /// Multiplies the picture's alpha, from 0 (invisible) to 1 (the default).
    #[serde(default = "default_opacity", skip_serializing_if = "is_one")]
    pub opacity: f64,
    /// Draws the picture mirrored left to right; size and scale stay positive.
    #[serde(default, skip_serializing_if = "is_false")]
    pub flip_x: bool,
    /// Painter order inside the layer: lower first, then the ascending entity
    /// id for equal orders. A finite number, such as an isometric depth.
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub order: f64,
}

/// A grid of equally sized cells covering the whole texture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SpriteSheet {
    pub columns: u32,
    pub rows: u32,
}

impl SpriteSheet {
    pub fn cells(self) -> u64 {
        u64::from(self.columns) * u64::from(self.rows)
    }
}

impl SpriteData {
    /// The drawn cell in image space (origin top-left, v down) as
    /// `[u, v, du, dv]`; the whole texture without a sheet. Native hosts sample
    /// this rectangle; the Web twin is `spriteCellRect`, and
    /// `docs/fixtures/sprite-cells.json` keeps the two in step.
    pub fn cell_rect(&self) -> [f32; 4] {
        let Some(sheet) = self.sheet else {
            return [0., 0., 1., 1.];
        };
        let (columns, rows) = (sheet.columns.max(1), sheet.rows.max(1));
        let (column, row) = (self.frame % columns, self.frame / columns);
        [
            column as f32 / columns as f32,
            row as f32 / rows as f32,
            1. / columns as f32,
            1. / rows as f32,
        ]
    }
}

fn is_zero_u32(value: &u32) -> bool {
    *value == 0
}

fn default_opacity() -> f64 {
    1.0
}

fn is_one(value: &f64) -> bool {
    *value == 1.0
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn is_zero_f64(value: &f64) -> bool {
    *value == 0.0
}

fn default_sprite_size() -> Vec2 {
    Vec2 { x: 1.0, y: 1.0 }
}

fn default_true() -> bool {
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
pub(crate) struct SpriteAnimationState {
    pub clip: SpriteAnimationData,
    /// First frame whose observation shows the clip's first cell.
    pub started_frame: u64,
}

impl SpriteAnimationState {
    /// The cell shown at `frame` and whether a non-looping clip has completed.
    ///
    /// Integer ticks times fps is exact in f64 for any realistic run length, so
    /// every host and replay steps the same cell on the same tick.
    pub fn at(&self, frame: u64) -> (u32, bool) {
        let elapsed = frame.saturating_sub(self.started_frame) as f64;
        let step = (elapsed * self.clip.fps / TICKS_PER_SECOND).floor() as u64;
        let frames = &self.clip.frames;
        let count = frames.len() as u64;
        if self.clip.looping {
            (frames[(step % count) as usize], false)
        } else if step >= count {
            (frames[frames.len() - 1], true)
        } else {
            (frames[step as usize], false)
        }
    }
}

/// The fixed simulation rate; `World::frame` advances once per tick.
const TICKS_PER_SECOND: f64 = 60.0;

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

    /// Replace (or with None remove) an entity's sprite, e.g. to swap its asset.
    ///
    /// A playing sprite animation keeps its timing across the swap when its
    /// cells exist in the new sheet; a sprite without a sheet, or none, stops
    /// it. A new sheet that lacks the clip's cells fails instead of guessing.
    pub(crate) fn set_sprite(&mut self, id: &str, sprite: Option<SpriteData>) -> Result<(), String> {
        if let Some(sprite) = &sprite {
            if !crate::scene::sprite_size_valid(sprite) {
                return Err(format!("SCENE_SPRITE_INVALID: Entity '{id}' Sprite size must have finite x and y values greater than 0."));
            }
            if let Some(problem) = crate::scene::sprite_frame_problem(sprite) {
                return Err(format!("SCENE_SPRITE_INVALID: Entity '{id}' {problem}"));
            }
        }
        let entity = self.entities.get_mut(id).ok_or_else(|| format!("Entity '{id}' does not exist."))?;
        if sprite.is_none() && entity.shader_material.is_some() {
            return Err(format!("SHADER_MATERIAL_REFERENCE_INVALID: Entity '{id}' has a shader material, which needs a sprite"));
        }
        let has_sheet = sprite.as_ref().is_some_and(|sprite| sprite.sheet.is_some());
        if let (true, Some(playing)) = (has_sheet, &entity.sprite_animation)
            && let Some(problem) = crate::scene::sprite_animation_problem(sprite.as_ref(), &playing.clip)
        {
            return Err(format!("SPRITE_ANIMATION_INVALID: Entity '{id}' is playing a sprite animation the new sheet cannot show: {problem} Call setSpriteFrame or play another animation first."));
        }
        if !has_sheet {
            entity.sprite_animation = None;
        }
        entity.sprite = sprite;
        entity.sprite_uniforms.clear();
        entity.sprite_appearance = None;
        Ok(())
    }

    /// Draw one sheet cell and stop any sprite animation.
    pub(crate) fn set_sprite_frame(&mut self, id: &str, frame: u32) -> Result<(), String> {
        let entity = self.entities.get_mut(id).ok_or_else(|| format!("Entity '{id}' does not exist."))?;
        let Some(sprite) = &mut entity.sprite else {
            return Err(format!("SPRITE_FRAME_INVALID: Entity '{id}' has no Sprite; give it one with a sheet first."));
        };
        let Some(sheet) = sprite.sheet else {
            return Err(format!("SPRITE_FRAME_INVALID: Entity '{id}' Sprite has no sheet; set sprite.sheet = {{columns=..., rows=...}} first."));
        };
        if u64::from(frame) >= sheet.cells() {
            return Err(format!("SPRITE_FRAME_INVALID: Entity '{id}' frame {frame} is outside its {}x{} sheet (cells 0..{}).", sheet.columns, sheet.rows, sheet.cells() - 1));
        }
        sprite.frame = frame;
        entity.sprite_animation = None;
        entity.sprite_appearance = None;
        Ok(())
    }

    /// Start a fixed-tick sprite animation. Playing the clip that is already
    /// playing (even one that finished) changes nothing, so a game may call
    /// this every update for the state it is in.
    pub(crate) fn play_sprite_animation(&mut self, id: &str, clip: SpriteAnimationData) -> Result<(), String> {
        let started_frame = self.clip_start();
        let entity = self.entities.get_mut(id).ok_or_else(|| format!("Entity '{id}' does not exist."))?;
        if let Some(problem) = crate::scene::sprite_animation_problem(entity.sprite.as_ref(), &clip) {
            return Err(format!("SPRITE_ANIMATION_INVALID: Entity '{id}' {problem}"));
        }
        if entity.sprite_animation.as_ref().is_some_and(|playing| playing.clip == clip) {
            return Ok(());
        }
        entity.sprite_animation = Some(SpriteAnimationState { clip, started_frame });
        entity.sprite_appearance = None;
        Ok(())
    }

    /// The cell currently drawn and whether a non-looping clip has completed.
    pub(crate) fn sprite_frame(&self, id: &str) -> Result<(u32, bool), String> {
        let entity = self.entities.get(id).ok_or_else(|| format!("Entity '{id}' does not exist."))?;
        let Some(sprite) = &entity.sprite else {
            return Err(format!("Entity '{id}' has no Sprite."));
        };
        Ok(match &entity.sprite_animation {
            Some(playing) => playing.at(self.frame),
            None => (sprite.frame, false),
        })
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
        self.contacts
            .retain(|contact| contact.a != id && contact.b != id);
        self.ground_contacts.retain(|entity| entity != id);
        #[cfg(feature = "physics3d")]
        if let Some(p) = &mut self.physics3d
            && p.contains(id) {
                p.remove(id)?;
        }
        Ok(())
    }

    /// Show or hide an entity's sprite without removing the entity.
    pub(crate) fn set_sprite_visible(&mut self, id: &str, visible: bool) -> Result<(), String> {
        let Some(entity) = self.entities.get_mut(id) else {
            return Err(format!(
                "Entity '{id}' does not exist; cannot set sprite visibility."
            ));
        };
        let Some(sprite) = &mut entity.sprite else {
            return Err(format!("Entity '{id}' has no Sprite to show or hide."));
        };
        if sprite.visible != visible || !visible { entity.sprite_appearance = None; }
        sprite.visible = visible;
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
