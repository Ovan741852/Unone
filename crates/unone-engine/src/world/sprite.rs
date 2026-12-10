//! Sprites: the image an entity draws, its sheet cells, and the clips that
//! step through them.

use serde::{Deserialize, Serialize};

use super::{Vec2, World, entity::default_true};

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
        [column as f32 / columns as f32, row as f32 / rows as f32, 1. / columns as f32, 1. / rows as f32]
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

impl World {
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
        let entity = self.entities.get_mut(id).ok_or_else(|| format!("Entity '{id}' does not exist."))?;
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

    /// Show or hide an entity's sprite without removing the entity.
    pub(crate) fn set_sprite_visible(&mut self, id: &str, visible: bool) -> Result<(), String> {
        let Some(entity) = self.entities.get_mut(id) else {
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
}
