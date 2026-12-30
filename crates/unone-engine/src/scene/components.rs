//! What a scene may give an entity: a sprite with its sheet and clips, a mesh,
//! an animation, a 2D body; and the settings of 2D physics.

use serde::{Deserialize, Serialize};

use crate::values::Vec2;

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

fn default_true() -> bool {
    true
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

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum RigidBodyType {
    #[default]
    Dynamic,
    Static,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct RigidBody2DData {
    #[serde(default)]
    pub body_type: RigidBodyType,
    #[serde(default = "default_mass")]
    pub mass: f64,
    #[serde(default = "default_radius")]
    pub radius: f64,
    #[serde(default)]
    pub velocity: Vec2,
    #[serde(default)]
    pub restitution: f64,
}

fn default_mass() -> f64 {
    1.0
}

fn default_radius() -> f64 {
    0.5
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct PhysicsSettings {
    #[serde(default = "default_gravity")]
    pub gravity: Vec2,
    #[serde(default)]
    pub ground_y: Option<f64>,
    /// Velocity lost per second by every dynamic body, as a fraction.
    ///
    /// Defaults to none, which is what this engine simulated before the field
    /// existed: a body keeps its velocity forever unless something takes it.
    #[serde(default)]
    pub linear_damping: f64,
    /// Horizontal velocity lost per second while a body rests on the ground.
    ///
    /// Without it a landed body slides the length of the level, which silently
    /// turns a miss into a hit.
    #[serde(default)]
    pub ground_friction: f64,
}

fn default_gravity() -> Vec2 {
    Vec2 { x: 0.0, y: -9.8 }
}

impl Default for PhysicsSettings {
    fn default() -> Self {
        Self { gravity: default_gravity(), ground_y: None, linear_damping: 0.0, ground_friction: 0.0 }
    }
}
