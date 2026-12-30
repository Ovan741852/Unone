//! Sprites of entities: which cell of a sheet is drawn, and the clips that step
//! through them.

use super::Entities;
use crate::scene::{SpriteAnimationData, SpriteData};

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

impl Entities {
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
        let entity = self.known_mut(id)?;
        if sprite.is_none() && entity.shader_material.is_some() {
            return Err(format!("SHADER_MATERIAL_REFERENCE_INVALID: Entity '{id}' has a shader material, which needs a sprite"));
        }
        let has_sheet = sprite.as_ref().is_some_and(|sprite| sprite.sheet.is_some());
        if let (true, Some(playing)) = (has_sheet, &entity.sprite_animation)
            && let Some(problem) = crate::scene::sprite_animation_problem(sprite.as_ref(), &playing.clip)
        {
            return Err(format!(
                "SPRITE_ANIMATION_INVALID: Entity '{id}' is playing a sprite animation the new sheet cannot show: {problem} Call setSpriteFrame or play another animation first."
            ));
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
        let entity = self.known_mut(id)?;
        let Some(sprite) = &mut entity.sprite else {
            return Err(format!("SPRITE_FRAME_INVALID: Entity '{id}' has no Sprite; give it one with a sheet first."));
        };
        let Some(sheet) = sprite.sheet else {
            return Err(format!(
                "SPRITE_FRAME_INVALID: Entity '{id}' Sprite has no sheet; set sprite.sheet = {{columns=..., rows=...}} first."
            ));
        };
        if u64::from(frame) >= sheet.cells() {
            return Err(format!(
                "SPRITE_FRAME_INVALID: Entity '{id}' frame {frame} is outside its {}x{} sheet (cells 0..{}).",
                sheet.columns,
                sheet.rows,
                sheet.cells() - 1
            ));
        }
        sprite.frame = frame;
        entity.sprite_animation = None;
        entity.sprite_appearance = None;
        Ok(())
    }

    /// Start a fixed-tick sprite animation. Playing the clip that is already
    /// playing (even one that finished) changes nothing, so a game may call
    /// this every update for the state it is in.
    pub(crate) fn play_sprite_animation(&mut self, id: &str, clip: SpriteAnimationData, first_shown: u64) -> Result<(), String> {
        let started_frame = first_shown;
        let entity = self.known_mut(id)?;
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
    pub(crate) fn sprite_frame(&self, id: &str, frame: u64) -> Result<(u32, bool), String> {
        let entity = self.known(id)?;
        let Some(sprite) = &entity.sprite else {
            return Err(format!("Entity '{id}' has no Sprite."));
        };
        Ok(match &entity.sprite_animation {
            Some(playing) => playing.at(frame),
            None => (sprite.frame, false),
        })
    }

    /// Show or hide an entity's sprite without removing the entity.
    pub(crate) fn set_sprite_visible(&mut self, id: &str, visible: bool) -> Result<(), String> {
        let Some(entity) = self.get_mut(id) else {
            return Err(format!("Entity '{id}' does not exist; cannot set sprite visibility."));
        };
        let Some(sprite) = &mut entity.sprite else {
            return Err(format!("Entity '{id}' has no Sprite to show or hide."));
        };
        if sprite.visible != visible || !visible {
            entity.sprite_appearance = None;
        }
        sprite.visible = visible;
        Ok(())
    }

    /// Draws a sprite with a shader material, which must suit sprites.
    pub(in crate::world) fn set_shader_material(&mut self, id: &str, material: &str) -> Result<(), String> {
        let target = self.get_mut(id).ok_or_else(|| format!("ENTITY_UNKNOWN: '{id}'"))?;
        if target.sprite.is_none() {
            return Err(format!("SHADER_TARGET_UNSUPPORTED: '{id}' must have a 2D sprite"));
        }
        target.shader_material = Some(material.into());
        target.sprite_uniforms.clear();
        target.sprite_appearance = None;
        Ok(())
    }

    pub(crate) fn clear_shader_material(&mut self, id: &str) -> Result<(), String> {
        let target = self.get_mut(id).ok_or_else(|| format!("ENTITY_UNKNOWN: '{id}'"))?;
        target.shader_material = None;
        target.sprite_uniforms.clear();
        target.sprite_appearance = None;
        Ok(())
    }
}
