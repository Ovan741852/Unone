//! Seeded, fixed-frame 3D particles. Definitions are data; no host clock or script eval.
use crate::values::{Vec3, quantize_observation};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    num::NonZeroU32,
};

mod sample;
mod validate;
mod world;

use sample::{Play, listed, live_count, sample, vector_length};
use validate::validate_particle_vector;
pub(crate) use world::ParticleWorld;

/// How much the particles of one world may use at once. How many effects a
/// game shows together is the game's choice, so it is declared as `particles`
/// in project.unone.json; the engine only holds the defaults, here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct ParticleLimits {
    /// Plays alive at once: each `particle.play` or `particle.play_batch` has
    /// one handle until its `duration_frames` and longest particle lifetime
    /// have passed, or it is stopped. Undeclared means 64.
    pub max_handles: NonZeroU32,
    /// Particles all plays alive may reserve together: while it has its handle
    /// a play reserves every birth it can make, a looping one the most it
    /// keeps alive. This is the most there can be to sample and draw, which is
    /// what effects cost. Undeclared means 4096.
    pub max_particles: NonZeroU32,
}

impl Default for ParticleLimits {
    fn default() -> Self {
        Self { max_handles: const { NonZeroU32::new(64).unwrap() }, max_particles: const { NonZeroU32::new(4096).unwrap() } }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ParticleSpriteShape {
    #[default]
    SoftCircle,
    Diamond,
    Ring,
    Streak,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ParticleEmissionShape {
    Point,
    #[default]
    Box,
    Sphere,
    /// A circle of `emission_radius` in the 3D ground plane (XZ), `spread.y` thick.
    Ring,
    /// A filled disc of `emission_radius` in the XY plane (the screen of a 2D scene), even over its area.
    Circle,
    /// The edge of a circle of `emission_radius` in the XY plane.
    CircleEdge,
}

/// What an effect is drawn into, and with it what its units are.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ParticleLayer {
    /// The world, seen by the scene's camera, under post-processing and the UI.
    #[default]
    World,
    /// Above the whole UI. 1 unit is 1 % of the stage's height on both axes, from the stage's bottom left corner,
    /// x to the right and y up; z is ignored. Cameras, post-processing and world visibility do not touch it.
    Overlay,
}

/// Where an emitter's particles live once born.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ParticleSpace {
    /// Each particle stays where it was born, so a moved effect leaves a trail behind it.
    #[default]
    World,
    /// Every live particle moves with the origin `particle.move` sets: a glow that clings to a running character.
    Local,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ParticleVelocityMode {
    #[default]
    Vector,
    Cone,
    Radial,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ParticleEasing {
    #[default]
    Linear,
    EaseIn,
    EaseOut,
    SmoothStep,
}

/// One point of a size curve over a particle's life (`t` 0 at birth, 1 at death).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ParticleSizeKey {
    pub t: f64,
    pub size: f64,
}

/// One point of an RGBA curve over a particle's life (`t` 0 at birth, 1 at death).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ParticleColorKey {
    pub t: f64,
    pub color: [f64; 4],
}

/// One point of an erosion curve over a particle's life: the alpha below `threshold` (0..1) is eaten away.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ParticleErosionKey {
    pub t: f64,
    pub threshold: f64,
}

/// A sprite sheet for image particles: `columns` x `rows` equal cells read left to right, top to bottom.
/// `fps` 0 plays the frames once over each particle's life; otherwise they loop at that rate. `hold` shows one.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ParticleTextureFrames {
    pub columns: u32,
    pub rows: u32,
    /// The first cell used (0 is the top left one), so that one sheet holds the pictures of many effects.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub first: u32,
    /// Frames used, from the cell `first`; defaults to every cell from there on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u32>,
    #[serde(default)]
    pub fps: f64,
    /// Each particle starts on a random frame.
    #[serde(default)]
    pub random_start: bool,
    /// Cross-fade each cell into the next instead of stepping, so a few cells play smoothly.
    #[serde(default, skip_serializing_if = "is_false")]
    pub blend: bool,
    /// Each particle keeps the cell it starts on for its whole life: the cell `first`, or with `random_start` a
    /// random one of the frames. Nothing then plays, so `fps` and `blend` cannot be combined with it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub hold: bool,
}

impl ParticleTextureFrames {
    /// How many cells the frames use, from `first` on.
    fn used(&self) -> u32 {
        self.count.unwrap_or((self.columns * self.rows).saturating_sub(self.first)).max(1)
    }
}

/// How one play differs from its definition.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParticlePlay {
    /// Uniform size of the play: offsets, motion, turbulence and particle sizes scale together.
    pub scale: f64,
    /// Turn of the play about +Z (radians, anticlockwise in the screen plane): birth offsets, launch velocities, the
    /// orbit axis and particle rotation turn together; gravity stays in world space.
    pub rotation: f64,
    /// Multiplies the red, green and blue of every particle (0..1 each); alpha stays authored.
    pub tint: [f64; 3],
}

impl Default for ParticlePlay {
    fn default() -> Self {
        Self { scale: 1.0, rotation: 0.0, tint: [1.0; 3] }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ParticleDefinition {
    pub version: u32,
    pub duration_frames: u32,
    pub emitters: Vec<ParticleEmitter>,
    /// Keep emitting until `particle.finish` or `particle.stop` instead of for `duration_frames`: persistent
    /// auras, smoke and fields. The budget is then what can be alive at once (count x lifetime / interval).
    #[serde(default, rename = "loop", skip_serializing_if = "is_false")]
    pub looping: bool,
    /// `overlay` draws the effect above the whole UI, in units of 1 % of the stage's height from its bottom left
    /// corner; `world` (the default) draws it in the scene.
    #[serde(default, skip_serializing_if = "is_world_layer")]
    pub layer: ParticleLayer,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ParticleEmitter {
    pub id: String,
    pub count: u32,
    #[serde(default)]
    pub start_delay_frames: u32,
    pub interval_frames: u32,
    pub lifetime_frames: u32,
    #[serde(default)]
    pub spread: Vec3,
    #[serde(default)]
    pub emission_shape: ParticleEmissionShape,
    #[serde(default)]
    pub emission_radius: f64,
    #[serde(default)]
    pub velocity_min: Vec3,
    #[serde(default)]
    pub velocity_max: Vec3,
    #[serde(default)]
    pub velocity_mode: ParticleVelocityMode,
    #[serde(default)]
    pub direction: Vec3,
    #[serde(default)]
    pub cone_angle_degrees: f64,
    #[serde(default)]
    pub speed_min: f64,
    #[serde(default)]
    pub speed_max: f64,
    #[serde(default)]
    pub gravity: Vec3,
    pub size_start: f64,
    pub size_end: f64,
    #[serde(default)]
    pub size_easing: ParticleEasing,
    pub color_start: [f64; 4],
    pub color_end: [f64; 4],
    #[serde(default)]
    pub color_easing: ParticleEasing,
    #[serde(default)]
    pub rotation_start: f64,
    #[serde(default)]
    pub rotation_end: f64,
    #[serde(default)]
    pub angular_velocity: f64,
    #[serde(default)]
    pub sprite_shape: ParticleSpriteShape,
    /// Optional painted image for every particle of this emitter: an asset id from the project's
    /// asset manifest (a `texture2d`). The particle colour tints it (white keeps the painted colours),
    /// its alpha fades it, and size (the image height) and rotation apply as for shapes. A renderer
    /// without image particles draws `sprite_shape` instead, so keep a fitting silhouette there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub texture: Option<String>,
    /// Flipbook cells of `texture`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub texture_frames: Option<ParticleTextureFrames>,
    #[serde(default)]
    pub additive: bool,
    /// Linear drag per second: velocity decays by e^(-drag*t), so fast launches settle (confetti, dust, sparks).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub drag: f64,
    /// Angular speed (radians per second) at which each particle's path turns around the emitter origin.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub orbit_velocity: f64,
    /// Axis of `orbit_velocity`; zero means +Z (the screen plane of a 2D scene).
    #[serde(default, skip_serializing_if = "is_zero_vector")]
    pub orbit_axis: Vec3,
    /// Size over life as 2-8 keys; replaces size_start/size_end/size_easing when present.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub size_keys: Vec<ParticleSizeKey>,
    /// RGBA over life as 2-8 keys (for example fade in, hold, fade out); replaces color_start/color_end/color_easing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub color_keys: Vec<ParticleColorKey>,
    /// Each particle's size is multiplied by 1 +/- up to this fraction (0..1).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub size_random: f64,
    /// Each particle's rotation is offset by +/- up to this many radians.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rotation_random: f64,
    /// Each particle's angular velocity is offset by +/- up to this many radians per second.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub angular_velocity_random: f64,
    /// Each particle lives up to this many frames less than lifetime_frames.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub lifetime_random_frames: u32,
    /// Rotation follows the direction of travel in the XY plane; rotation fields add to it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub align_to_velocity: bool,
    /// Multiplies each birth offset per axis, after the shape: an ellipse from a circle, a flat disc from a sphere.
    #[serde(default = "unit_scale", skip_serializing_if = "is_unit_scale")]
    pub emission_scale: Vec3,
    /// Turbulence: each particle drifts up to about this far per axis through a smooth noise field that changes
    /// over time, so nearby particles swirl together. Zero (the default) turns it off.
    #[serde(default, skip_serializing_if = "is_zero_vector")]
    pub noise_strength: Vec3,
    /// Noise cells per world unit; larger is finer turbulence.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub noise_frequency: f64,
    /// How fast the noise field changes, in cells per second.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub noise_speed: f64,
    /// Dissolve: the alpha threshold over life as 2-8 keys. Image and shape alpha below it is eaten away, so smoke
    /// tears apart from its thin parts instead of fading evenly.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub erosion_keys: Vec<ParticleErosionKey>,
    /// Width of the dissolving edge above the threshold, 0.001..1.
    #[serde(default = "default_erosion_softness", skip_serializing_if = "is_default_erosion_softness")]
    pub erosion_softness: f64,
    /// `local` carries live particles with the moving origin instead of leaving them where they were born.
    #[serde(default, skip_serializing_if = "is_world_space")]
    pub space: ParticleSpace,
}

#[derive(Debug, Clone, Serialize)]
pub struct ParticleSnapshot {
    pub id: String,
    pub instance: String,
    pub emitter: String,
    pub position: Vec3,
    pub size: f64,
    pub color: [f64; 4],
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rotation: f64,
    #[serde(default, skip_serializing_if = "is_soft_circle")]
    pub sprite_shape: ParticleSpriteShape,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub texture: Option<String>,
    /// The flipbook cell to draw, as u, v, width, height in texture space (origin top left).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uv: Option<[f64; 4]>,
    /// With `texture_frames.blend`: the next cell, cross-faded in by `frame_blend` (0..1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uv_next: Option<[f64; 4]>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub frame_blend: f64,
    /// With `erosion_keys`: the alpha threshold now and the softness of its edge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub erosion: Option<[f64; 2]>,
    pub additive: bool,
    /// Where it is drawn; overlay positions and sizes are in stage units (see `ParticleLayer`).
    #[serde(default, skip_serializing_if = "is_world_layer")]
    pub layer: ParticleLayer,
}

fn is_zero(value: &f64) -> bool {
    *value == 0.0
}
fn is_zero_u32(value: &u32) -> bool {
    *value == 0
}
fn is_false(value: &bool) -> bool {
    !*value
}
fn is_zero_vector(value: &Vec3) -> bool {
    value.x == 0.0 && value.y == 0.0 && value.z == 0.0
}

fn is_soft_circle(value: &ParticleSpriteShape) -> bool {
    *value == ParticleSpriteShape::SoftCircle
}
fn unit_scale() -> Vec3 {
    Vec3 { x: 1.0, y: 1.0, z: 1.0 }
}
fn is_unit_scale(value: &Vec3) -> bool {
    value.x == 1.0 && value.y == 1.0 && value.z == 1.0
}
fn one() -> f64 {
    1.0
}
fn is_one(value: &f64) -> bool {
    *value == 1.0
}
fn default_erosion_softness() -> f64 {
    0.15
}
fn is_default_erosion_softness(value: &f64) -> bool {
    *value == 0.15
}
fn is_world_layer(value: &ParticleLayer) -> bool {
    *value == ParticleLayer::World
}
fn is_world_space(value: &ParticleSpace) -> bool {
    *value == ParticleSpace::World
}

impl ParticleDefinition {
    fn capacity_for(&self, duration_frames: u64) -> u64 {
        self.emitters
            .iter()
            .map(|e| {
                u64::from(e.count)
                    * duration_frames.saturating_sub(u64::from(e.start_delay_frames)).div_ceil(u64::from(e.interval_frames.max(1)))
            })
            .sum()
    }
    /// The most particles a looping effect has alive at once.
    fn window_capacity(&self) -> u64 {
        self.emitters.iter().map(|e| u64::from(e.count) * u64::from(e.lifetime_frames).div_ceil(u64::from(e.interval_frames.max(1)))).sum()
    }
    fn capacity(&self) -> u64 {
        if self.looping { self.window_capacity() } else { self.capacity_for(u64::from(self.duration_frames)) }
    }
    /// Pure sampling supports deterministic frame scrubbing without advancing a game.
    pub fn sample(&self, seed: u64, age: u64, position: Vec3) -> Result<Vec<ParticleSnapshot>, String> {
        self.validate()?;
        validate_particle_vector(position)?;
        let emission = if self.looping { u64::MAX } else { u64::from(self.duration_frames) };
        let play = Play::new(self, seed, &ParticlePlay::default(), "preview", false);
        Ok(sample(&listed(self), &play, age, emission, |_| position))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn turned(rotation: f64) -> ParticlePlay {
        ParticlePlay { rotation, ..ParticlePlay::default() }
    }
    fn frames(columns: u32, rows: u32) -> ParticleTextureFrames {
        serde_json::from_value(serde_json::json!({"columns": columns, "rows": rows})).unwrap()
    }
    fn definition() -> ParticleDefinition {
        serde_json::from_str(include_str!("../../../tests/fixtures/spark.particle.json")).unwrap()
    }
    #[test]
    fn batch_origins_are_bounded_atomic_and_share_a_handle() {
        let mut world = ParticleWorld::default();
        crate::Shared::make_mut(&mut world.definitions).insert("spark".into(), definition());
        let h = world.play_batch("spark", vec![Vec3::default(), Vec3 { x: 10., y: 0., z: 0. }], 42, 0, ParticlePlay::default()).unwrap();
        let a = world.snapshot(1, false);
        let b = world.snapshot(1, false);
        assert_eq!(serde_json::to_value(&a).unwrap(), serde_json::to_value(&b).unwrap());
        assert!(a.iter().all(|p| p.instance == h));
        let ids: BTreeSet<_> = a.iter().map(|p| &p.id).collect();
        assert_eq!(ids.len(), a.len());
        assert!(world.play_batch("spark", vec![Vec3 { x: f64::NAN, y: 0., z: 0. }], 0, 0, ParticlePlay::default()).is_err());
        assert!(world.play_batch("spark", vec![Vec3::default(); 4096], 0, 0, ParticlePlay::default()).is_err());
        assert_eq!(world.stats(1)["active_handles"], 1);
        assert!(world.stop(&h));
        assert_eq!(world.stats(1)["reserved_particles"], 0);
    }
    #[test]
    fn sampling_is_seeded_seekable_and_backward_compatible() {
        let d = definition();
        let a = d.sample(7, 15, Vec3::default()).unwrap();
        assert_eq!(serde_json::to_value(&a).unwrap(), serde_json::to_value(d.sample(7, 15, Vec3::default()).unwrap()).unwrap());
        assert_ne!(serde_json::to_value(&a).unwrap(), serde_json::to_value(d.sample(8, 15, Vec3::default()).unwrap()).unwrap());
        let first = serde_json::to_value(&a[0]).unwrap();
        assert!(first.get("rotation").is_none());
        assert!(first.get("sprite_shape").is_none());
        assert!(d.sample(7, 9999, Vec3::default()).unwrap().is_empty());
        assert_eq!(a.len(), 24);
    }
    #[test]
    fn cone_shapes_curves_rotation_and_sprite_shapes_are_sampled() {
        let mut d = definition();
        d.duration_frames = 1;
        let e = &mut d.emitters[0];
        e.count = 12;
        e.interval_frames = 1;
        e.lifetime_frames = 100;
        e.emission_shape = ParticleEmissionShape::Point;
        e.velocity_mode = ParticleVelocityMode::Cone;
        e.direction = Vec3 { x: 1., y: 0., z: 0. };
        e.cone_angle_degrees = 0.;
        e.speed_min = 2.;
        e.speed_max = 2.;
        e.gravity = Vec3::default();
        e.size_start = 0.;
        e.size_end = 10.;
        e.size_easing = ParticleEasing::EaseOut;
        e.color_start = [0., 0., 0., 1.];
        e.color_end = [1., 1., 1., 0.];
        e.color_easing = ParticleEasing::SmoothStep;
        e.rotation_start = 0.2;
        e.rotation_end = 1.;
        e.angular_velocity = 0.5;
        e.sprite_shape = ParticleSpriteShape::Diamond;
        let p = d.sample(42, 30, Vec3::default()).unwrap();
        assert_eq!(p.len(), 12);
        for v in &p {
            assert!((v.position.x - 1.0).abs() < 0.00001);
            assert!(v.position.y.abs() < 0.00001 && v.position.z.abs() < 0.00001);
            assert!((v.size - 5.1).abs() < 0.00001);
            assert!((v.color[0] - 0.216).abs() < 0.001);
            assert!((v.rotation - (0.2 + 0.8 * 0.51 + 0.5 * 0.5)).abs() < 0.00001);
            assert_eq!(v.sprite_shape, ParticleSpriteShape::Diamond);
        }
    }
    #[test]
    fn image_particles_carry_their_texture_and_reject_a_blank_id() {
        let mut d = definition();
        let plain = d.sample(7, 15, Vec3::default()).unwrap();
        assert!(serde_json::to_value(&plain[0]).unwrap().get("texture").is_none());
        assert!(serde_json::to_value(&d).unwrap()["emitters"][0].get("texture").is_none());
        d.emitters[0].texture = Some("asset://fx/heart".into());
        let painted = d.sample(7, 15, Vec3::default()).unwrap();
        assert_eq!(painted.len(), plain.len(), "an image changes what is drawn, not the emission");
        assert!(painted.iter().all(|v| v.texture.as_deref() == Some("asset://fx/heart")));
        assert_eq!(serde_json::to_value(&painted[0]).unwrap()["texture"], "asset://fx/heart");
        let round: ParticleDefinition = serde_json::from_value(serde_json::to_value(&d).unwrap()).unwrap();
        assert_eq!(round.emitters[0].texture.as_deref(), Some("asset://fx/heart"));
        for bad in ["", "   ", "asset://a\nb"] {
            d.emitters[0].texture = Some(bad.into());
            assert!(d.validate().unwrap_err().starts_with("PARTICLE_TEXTURE_INVALID"));
        }
        d.emitters[0].texture = Some("x".repeat(513));
        assert!(d.validate().is_err());
    }
    fn one(e: impl FnOnce(&mut ParticleEmitter)) -> ParticleDefinition {
        let mut d = definition();
        d.duration_frames = 1;
        let x = &mut d.emitters[0];
        x.count = 1;
        x.interval_frames = 1;
        x.lifetime_frames = 600;
        x.emission_shape = ParticleEmissionShape::Point;
        x.velocity_mode = ParticleVelocityMode::Vector;
        x.velocity_min = Vec3 { x: 100.0, y: 0.0, z: 0.0 };
        x.velocity_max = x.velocity_min;
        x.gravity = Vec3::default();
        x.rotation_start = 0.0;
        x.rotation_end = 0.0;
        x.angular_velocity = 0.0;
        x.size_easing = ParticleEasing::Linear;
        x.color_easing = ParticleEasing::Linear;
        e(x);
        d.validate().unwrap();
        d
    }
    #[test]
    fn drag_is_the_closed_form_of_a_damped_launch() {
        let d = one(|e| {
            e.drag = 2.0;
            e.gravity = Vec3 { x: 0.0, y: -50.0, z: 0.0 };
        });
        // integrate the same motion in tiny steps
        let (mut x, mut y, mut vx, mut vy, dt) = (0.0f64, 0.0f64, 100.0f64, 0.0f64, 1.0 / 60000.0);
        for _ in 0..60000 {
            vx += (-2.0 * vx) * dt;
            vy += (-50.0 - 2.0 * vy) * dt;
            x += vx * dt;
            y += vy * dt;
        }
        let p = &d.sample(1, 60, Vec3::default()).unwrap()[0];
        assert!((p.position.x - x).abs() < 0.05, "{} vs {x}", p.position.x);
        assert!((p.position.y - y).abs() < 0.05, "{} vs {y}", p.position.y);
        let plain = one(|_| {});
        assert!(
            d.sample(1, 60, Vec3::default()).unwrap()[0].position.x < plain.sample(1, 60, Vec3::default()).unwrap()[0].position.x,
            "drag slows the launch"
        );
    }
    #[test]
    fn orbit_turns_the_path_around_the_origin_and_keeps_its_radius() {
        let d = one(|e| {
            e.velocity_min = Vec3::default();
            e.velocity_max = Vec3::default();
            e.emission_shape = ParticleEmissionShape::Box;
            e.spread = Vec3 { x: 30.0, y: 30.0, z: 0.0 };
            e.orbit_velocity = std::f64::consts::PI; // half a turn per second
        });
        let start = &d.sample(5, 0, Vec3::default()).unwrap()[0];
        let half = &d.sample(5, 60, Vec3::default()).unwrap()[0];
        let r0 = (start.position.x.powi(2) + start.position.y.powi(2)).sqrt();
        let r1 = (half.position.x.powi(2) + half.position.y.powi(2)).sqrt();
        assert!((r0 - r1).abs() < 1e-4, "orbit keeps the distance from the origin");
        assert!(
            (start.position.x + half.position.x).abs() < 1e-4 && (start.position.y + half.position.y).abs() < 1e-4,
            "half a turn mirrors the point"
        );
    }
    #[test]
    fn keys_shape_size_and_colour_over_life() {
        let d = one(|e| {
            e.lifetime_frames = 100;
            e.size_keys =
                vec![ParticleSizeKey { t: 0.0, size: 0.0 }, ParticleSizeKey { t: 0.2, size: 20.0 }, ParticleSizeKey { t: 1.0, size: 10.0 }];
            e.color_keys = vec![
                ParticleColorKey { t: 0.0, color: [1.0, 1.0, 1.0, 0.0] },
                ParticleColorKey { t: 0.1, color: [1.0, 1.0, 1.0, 1.0] },
                ParticleColorKey { t: 1.0, color: [1.0, 0.0, 0.0, 0.0] },
            ];
        });
        let at = |frame| d.sample(1, frame, Vec3::default()).unwrap()[0].clone();
        assert_eq!(at(0).size, 0.0);
        assert!((at(10).size - 10.0).abs() < 1e-6 && (at(20).size - 20.0).abs() < 1e-6 && (at(60).size - 15.0).abs() < 1e-6);
        assert_eq!(at(0).color[3], 0.0, "fade in from transparent");
        assert!((at(10).color[3] - 1.0).abs() < 1e-6, "opaque at the peak key");
        assert!((at(55).color[1] - 0.5).abs() < 1e-6 && (at(55).color[3] - 0.5).abs() < 1e-6, "then fade to red and away");
    }
    #[test]
    fn per_particle_randomness_stays_in_range_and_is_seeded() {
        let mut d = one(|e| {
            e.count = 64;
            e.lifetime_frames = 60;
            e.size_start = 10.0;
            e.size_end = 10.0;
            e.size_random = 0.5;
            e.rotation_random = 1.0;
            e.angular_velocity_random = 2.0;
            e.lifetime_random_frames = 30;
        });
        let a = d.sample(9, 0, Vec3::default()).unwrap();
        assert!(a.iter().all(|p| (5.0..=15.0).contains(&p.size) && p.rotation.abs() <= 1.0));
        assert!(a.iter().any(|p| p.size < 9.0) && a.iter().any(|p| p.size > 11.0), "sizes vary");
        assert_eq!(serde_json::to_value(&a).unwrap(), serde_json::to_value(d.sample(9, 0, Vec3::default()).unwrap()).unwrap());
        let alive = |frame| d.sample(9, frame, Vec3::default()).unwrap().len();
        assert!(alive(40) < 64 && alive(40) > 0 && alive(59) < alive(40), "random lifetimes thin the burst out");
        assert_eq!(alive(60), 0);
        d.emitters[0].lifetime_random_frames = 60;
        assert!(d.validate().unwrap_err().starts_with("PARTICLE_RANDOM_INVALID"));
    }
    #[test]
    fn aligned_particles_point_along_their_travel() {
        let d = one(|e| {
            e.velocity_min = Vec3 { x: 0.0, y: 100.0, z: 0.0 };
            e.velocity_max = e.velocity_min;
            e.align_to_velocity = true;
        });
        assert!((d.sample(1, 10, Vec3::default()).unwrap()[0].rotation - std::f64::consts::FRAC_PI_2).abs() < 1e-5);
        let falling = one(|e| {
            e.align_to_velocity = true;
            e.gravity = Vec3 { x: 0.0, y: -100.0, z: 0.0 };
        });
        let r = falling.sample(1, 60, Vec3::default()).unwrap()[0].rotation;
        assert!((r - (-std::f64::consts::FRAC_PI_4)).abs() < 1e-5, "after a second the fall equals the launch: -45 degrees");
    }
    #[test]
    fn flipbook_frames_play_over_life_or_at_a_rate() {
        let mut d = one(|e| {
            e.lifetime_frames = 40;
            e.texture = Some("asset://fx/sheet".into());
            e.texture_frames = Some(frames(2, 2));
        });
        let uv = |d: &ParticleDefinition, frame| d.sample(1, frame, Vec3::default()).unwrap()[0].uv.unwrap();
        assert_eq!(uv(&d, 0), [0.0, 0.0, 0.5, 0.5]);
        assert_eq!(uv(&d, 10), [0.5, 0.0, 0.5, 0.5]);
        assert_eq!(uv(&d, 20), [0.0, 0.5, 0.5, 0.5]);
        assert_eq!(uv(&d, 39), [0.5, 0.5, 0.5, 0.5]);
        d.emitters[0].texture_frames = Some(ParticleTextureFrames { count: Some(3), fps: 6.0, ..frames(4, 1) });
        assert_eq!(uv(&d, 25), [0.5, 0.0, 0.25, 1.0], "6 fps after 25 frames is the third cell");
        assert_eq!(uv(&d, 35), [0.0, 0.0, 0.25, 1.0], "three frames loop back to the first");
        d.emitters[0].texture = None;
        assert!(d.validate().unwrap_err().starts_with("PARTICLE_FRAMES_INVALID"));
    }
    #[test]
    fn a_sheet_serves_many_effects_from_its_first_cell_on() {
        let sheet = |change: &dyn Fn(&mut ParticleTextureFrames)| {
            let mut d = one(|e| {
                e.count = 40;
                e.lifetime_frames = 40;
                e.texture = Some("asset://fx/sheet".into());
            });
            let mut cells = ParticleTextureFrames { first: 5, count: Some(3), ..frames(4, 4) };
            change(&mut cells);
            d.emitters[0].texture_frames = Some(cells);
            d
        };
        // The cells of every particle at a frame, numbered as in the sheet.
        let number = |uv: [f64; 4]| (uv[1] * 16.0 + uv[0] * 4.0) as u32;
        let cells = |d: &ParticleDefinition, frame| {
            d.validate().unwrap();
            d.sample(1, frame, Vec3::default()).unwrap().iter().map(|p| number(p.uv.unwrap())).collect::<Vec<_>>()
        };
        let once = sheet(&|_| {});
        assert_eq!([0, 14, 39].map(|frame| cells(&once, frame)[0]), [5, 6, 7], "fps 0 plays the three cells over the life");
        let rate = sheet(&|f| f.fps = 6.0);
        assert_eq!([0, 10, 20, 30].map(|frame| cells(&rate, frame)[0]), [5, 6, 7, 5], "a rate loops within them");
        for fps in [0.0, 6.0] {
            let random = sheet(&|f| (f.random_start, f.fps) = (true, fps));
            let used = |frame| cells(&random, frame).into_iter().collect::<BTreeSet<_>>();
            assert_eq!(used(0), BTreeSet::from([5, 6, 7]), "random starts stay within the cells used");
            assert_ne!(cells(&random, 0), cells(&random, 20), "and still play on, as before hold");
        }
        let blend = sheet(&|f| f.blend = true);
        let mid = &blend.sample(1, 7, Vec3::default()).unwrap()[0];
        assert_eq!((number(mid.uv.unwrap()), number(mid.uv_next.unwrap())), (5, 6));
        let end = &blend.sample(1, 39, Vec3::default()).unwrap()[0];
        assert_eq!((number(end.uv.unwrap()), number(end.uv_next.unwrap())), (7, 7), "the last cell used holds");
        let rest = sheet(&|f| (f.first, f.count, f.random_start) = (13, None, true));
        assert_eq!(cells(&rest, 0).into_iter().collect::<BTreeSet<_>>(), BTreeSet::from([13, 14, 15]), "undeclared count: to the end");
    }
    #[test]
    fn hold_keeps_the_first_or_one_random_cell_for_the_whole_life() {
        let held = |random_start| {
            let mut d = one(|e| {
                e.count = 40;
                e.lifetime_frames = 40;
                e.texture = Some("asset://fx/sheet".into());
            });
            d.emitters[0].texture_frames =
                Some(ParticleTextureFrames { first: 1, count: Some(3), random_start, hold: true, ..frames(4, 1) });
            d
        };
        let cells = |d: &ParticleDefinition, frame| {
            let particles = d.sample(3, frame, Vec3::default()).unwrap();
            assert!(particles.iter().all(|p| p.uv_next.is_none() && p.frame_blend == 0.0));
            particles.iter().map(|p| (p.uv.unwrap()[0] * 4.0) as u32).collect::<Vec<_>>()
        };
        let (first, random) = (held(false), held(true));
        assert_eq!(cells(&first, 0), vec![1; 40]);
        assert_eq!(cells(&random, 0).into_iter().collect::<BTreeSet<_>>(), BTreeSet::from([1, 2, 3]));
        for frame in [1, 20, 39] {
            assert_eq!(cells(&first, frame), cells(&first, 0));
            assert_eq!(cells(&random, frame), cells(&random, 0));
        }
    }
    #[test]
    fn frames_outside_the_sheet_and_a_playing_hold_are_refused() {
        let with = |cells: ParticleTextureFrames| {
            let mut d = one(|e| e.texture = Some("asset://fx/sheet".into()));
            d.emitters[0].texture_frames = Some(cells);
            d.validate()
        };
        let sheet = |first, count| ParticleTextureFrames { first, count, ..frames(4, 2) };
        for fits in [sheet(7, None), sheet(7, Some(1)), sheet(0, Some(8)), sheet(5, Some(3))] {
            with(fits).unwrap();
        }
        let held = ParticleTextureFrames { hold: true, ..frames(4, 2) };
        for refused in [
            sheet(8, None),
            sheet(5, Some(4)),
            sheet(u32::MAX, Some(1)),
            sheet(1, Some(u32::MAX)),
            sheet(1, Some(0)),
            ParticleTextureFrames { fps: 6.0, ..held },
            ParticleTextureFrames { blend: true, ..held },
        ] {
            assert!(with(refused).unwrap_err().starts_with("PARTICLE_FRAMES_INVALID"), "{refused:?}");
        }
        let json = serde_json::to_value(frames(4, 2)).unwrap();
        assert!(json.get("first").is_none() && json.get("hold").is_none(), "absent until used");
        let round: ParticleTextureFrames =
            serde_json::from_value(serde_json::to_value(ParticleTextureFrames { first: 3, ..held }).unwrap()).unwrap();
        assert_eq!((round.first, round.hold), (3, true));
    }
    #[test]
    fn a_tint_multiplies_the_colour_of_one_play_and_keeps_its_alpha() {
        let mut world = ParticleWorld::default();
        let colored = one(|e| {
            still(e);
            e.color_start = [1.0, 0.8, 0.5, 0.6];
            e.color_end = e.color_start;
        });
        crate::Shared::make_mut(&mut world.definitions).insert("gem".into(), colored);
        let tint = |tint| ParticlePlay { tint, ..ParticlePlay::default() };
        let plain = world.play("gem", Vec3::default(), 1, 0, 1.0).unwrap();
        let red = world.play_with("gem", Vec3::default(), 1, 0, tint([1.0, 0.25, 0.0])).unwrap();
        let batch = world.play_batch("gem", vec![Vec3::default(); 2], 1, 0, tint([0.5, 0.5, 1.0])).unwrap();
        let samples = world.snapshot(10, false);
        let of = |h: &str| samples.iter().filter(|p| p.instance == h).map(|p| p.color).collect::<Vec<_>>();
        assert_eq!(of(&plain), [[1.0, 0.8, 0.5, 0.6]]);
        assert_eq!(of(&red), [[1.0, 0.2, 0.0, 0.6]]);
        assert_eq!(of(&batch), [[0.5, 0.4, 0.5, 0.6]; 2]);
        for bad in [[1.5, 0.0, 0.0], [0.0, -0.1, 0.0], [0.0, 0.0, f64::NAN]] {
            assert!(world.play_with("gem", Vec3::default(), 1, 0, tint(bad)).unwrap_err().starts_with("PARTICLE_TINT_INVALID"));
            assert!(world.play_batch("gem", vec![Vec3::default()], 1, 0, tint(bad)).unwrap_err().starts_with("PARTICLE_TINT_INVALID"));
        }
        assert_eq!(world.stats(10)["active_handles"], 3, "a refused play leaves the world as it was");
    }
    #[test]
    fn overlays_are_listed_after_the_world_in_play_then_authored_then_birth_order() {
        let mut d = one(|e| {
            still(e);
            e.id = "sparks".into();
            e.count = 2;
        });
        let glow = ParticleEmitter { id: "glow".into(), count: 1, ..d.emitters[0].clone() };
        d.emitters.push(glow);
        let mut world = ParticleWorld::default();
        let defs = crate::Shared::make_mut(&mut world.definitions);
        defs.insert("world".into(), d.clone());
        d.layer = ParticleLayer::Overlay;
        assert_eq!(serde_json::to_value(&d).unwrap()["layer"], "overlay");
        defs.insert("over".into(), d);
        let origins = vec![Vec3::default(), Vec3 { x: 5.0, y: 0.0, z: 0.0 }];
        world.play_batch("over", origins, 1, 0, ParticlePlay::default()).unwrap();
        for _ in 0..9 {
            world.play("over", Vec3::default(), 1, 0, 1.0).unwrap();
        }
        world.play("world", Vec3::default(), 1, 0, 1.0).unwrap();
        let listed = world.snapshot(3, false);
        let ids: Vec<&str> = listed.iter().map(|p| p.id.as_str()).collect();
        // The world keeps its id order (glow before sparks); an overlay draws sparks first, as authored.
        assert_eq!(ids[..3], ["particle-11/glow/0", "particle-11/sparks/0", "particle-11/sparks/1"]);
        assert_eq!(
            ids[3..9],
            [
                "particle-1:0/sparks/0", "particle-1:0/sparks/1", "particle-1:1/sparks/0", "particle-1:1/sparks/1", "particle-1:0/glow/0",
                "particle-1:1/glow/0"
            ]
        );
        assert_eq!(ids[9..12], ["particle-2/sparks/0", "particle-2/sparks/1", "particle-2/glow/0"]);
        assert_eq!(ids[ids.len() - 1], "particle-10/glow/0", "the tenth play comes after the second, not before it");
        assert!(listed[..3].iter().all(|p| p.layer == ParticleLayer::World));
        assert!(listed[3..].iter().all(|p| p.layer == ParticleLayer::Overlay && p.instance != "particle-11"));
        assert_eq!(serde_json::to_value(&listed[3]).unwrap()["layer"], "overlay");
        assert_eq!(world.stats(3)["live_particles"], listed.len());
    }
    #[test]
    fn extensions_are_absent_from_json_until_used() {
        let d = definition();
        let json = serde_json::to_value(&d).unwrap();
        for key in [
            "drag",
            "orbit_velocity",
            "orbit_axis",
            "size_keys",
            "color_keys",
            "size_random",
            "rotation_random",
            "angular_velocity_random",
            "lifetime_random_frames",
            "align_to_velocity",
            "texture_frames",
            "emission_scale",
            "noise_strength",
            "noise_frequency",
            "noise_speed",
            "erosion_keys",
            "erosion_softness",
        ] {
            assert!(json["emitters"][0].get(key).is_none(), "{key} is not serialized when off");
        }
        assert!(json.get("loop").is_none(), "loop is not serialized when off");
        assert!(json.get("layer").is_none(), "the world layer is the omitted default");
        let sample = serde_json::to_value(&d.sample(7, 15, Vec3::default()).unwrap()[0]).unwrap();
        for key in ["uv", "uv_next", "frame_blend", "erosion", "layer"] {
            assert!(sample.get(key).is_none(), "{key} is not in a plain snapshot");
        }
    }
    #[test]
    fn sphere_and_ring_emitters_stay_inside_authored_shapes() {
        let mut d = definition();
        d.duration_frames = 1;
        {
            let e = &mut d.emitters[0];
            e.count = 96;
            e.interval_frames = 1;
            e.lifetime_frames = 60;
            e.velocity_min = Vec3::default();
            e.velocity_max = Vec3::default();
            e.gravity = Vec3::default();
            e.emission_shape = ParticleEmissionShape::Sphere;
            e.emission_radius = 2.;
        }
        let sphere = d.sample(42, 0, Vec3::default()).unwrap();
        assert!(sphere.iter().all(|p| vector_length(p.position) <= 2.00001));
        {
            let e = &mut d.emitters[0];
            e.emission_shape = ParticleEmissionShape::Ring;
            e.emission_radius = 3.;
        }
        let ring = d.sample(42, 0, Vec3::default()).unwrap();
        assert!(ring.iter().all(|p| { (p.position.x * p.position.x + p.position.z * p.position.z - 9.0).abs() < 0.00001 }));
    }
    #[test]
    fn emitter_delay_stages_authored_effect_phases() {
        let mut d = definition();
        d.duration_frames = 40;
        let emitter = &mut d.emitters[0];
        emitter.count = 1;
        emitter.interval_frames = 12;
        emitter.start_delay_frames = 12;
        emitter.lifetime_frames = 60;
        emitter.spread = Vec3::default();
        emitter.velocity_min = Vec3::default();
        emitter.velocity_max = Vec3::default();
        emitter.gravity = Vec3::default();

        assert!(d.sample(7, 11, Vec3::default()).unwrap().is_empty());
        assert_eq!(d.sample(7, 12, Vec3::default()).unwrap().len(), 1);
        assert_eq!(d.sample(7, 24, Vec3::default()).unwrap().len(), 2);
    }
    #[test]
    fn followed_emitter_leaves_particles_behind_and_finish_keeps_the_fade() {
        let mut d = definition();
        d.duration_frames = 10;
        let e = &mut d.emitters[0];
        e.count = 1;
        e.interval_frames = 1;
        e.lifetime_frames = 20;
        e.spread = Vec3::default();
        e.velocity_min = Vec3::default();
        e.velocity_max = Vec3::default();
        e.gravity = Vec3::default();
        let mut world = ParticleWorld::default();
        crate::Shared::make_mut(&mut world.definitions).insert("trail".into(), d);
        let h = world.play("trail", Vec3::default(), 42, 0, 1.0).unwrap();
        assert!(world.move_to(&h, Vec3 { x: 5., y: 0., z: 0. }, 1).unwrap());
        let samples = world.snapshot(1, false);
        assert_eq!(samples.len(), 2);
        assert_eq!(samples[0].position.x, 0.);
        assert_eq!(samples[1].position.x, 5.);
        assert!(world.finish(&h, 1));
        assert_eq!(world.stats(1)["reserved_particles"], 2);
        let samples = world.snapshot(5, false);
        assert_eq!(samples.len(), 2);
        assert!(samples.iter().all(|p| p.id.ends_with("/0") || p.id.ends_with("/1")));
        world.advance(22);
        assert_eq!(world.stats(22)["active_handles"], 0);
        assert_eq!(world.stats(22)["reserved_particles"], 0);
    }
    #[test]
    fn local_space_carries_live_particles_with_the_origin() {
        let mut d = definition();
        d.duration_frames = 10;
        let e = &mut d.emitters[0];
        e.count = 1;
        e.interval_frames = 1;
        e.lifetime_frames = 20;
        e.spread = Vec3::default();
        e.velocity_min = Vec3::default();
        e.velocity_max = Vec3::default();
        e.gravity = Vec3::default();
        assert!(serde_json::to_value(&*e).unwrap().get("space").is_none(), "world space is the omitted default");
        e.space = ParticleSpace::Local;
        assert_eq!(serde_json::to_value(&*e).unwrap()["space"], "local");
        let mut world = ParticleWorld::default();
        crate::Shared::make_mut(&mut world.definitions).insert("glow".into(), d);
        let h = world.play("glow", Vec3::default(), 42, 0, 1.0).unwrap();
        assert!(world.move_to(&h, Vec3 { x: 5., y: 0., z: 0. }, 1).unwrap());
        let samples = world.snapshot(1, false);
        assert_eq!(samples.len(), 2);
        assert!(samples.iter().all(|p| p.position.x == 5.), "the frame-0 birth follows the origin too");
        assert!(world.move_to(&h, Vec3 { x: -3., y: 2., z: 0. }, 4).unwrap());
        let samples = world.snapshot(4, false);
        assert_eq!(samples.len(), 5);
        assert!(samples.iter().all(|p| p.position.x == -3. && p.position.y == 2.));
    }
    #[test]
    fn a_turned_play_aims_offsets_and_velocity_but_gravity_stays_world() {
        let d = one(|e| {
            still(e);
            e.count = 1;
            e.lifetime_frames = 30;
            e.velocity_min = Vec3 { x: 4.0, y: 0.0, z: 0.0 };
            e.velocity_max = Vec3 { x: 4.0, y: 0.0, z: 0.0 };
        });
        let mut dropping = d.clone();
        dropping.emitters[0].gravity = Vec3 { x: 0.0, y: -8.0, z: 0.0 };
        let mut aligned = d.clone();
        aligned.emitters[0].align_to_velocity = true;
        let mut world = ParticleWorld::default();
        let defs = crate::Shared::make_mut(&mut world.definitions);
        defs.insert("dart".into(), d);
        defs.insert("drop".into(), dropping);
        defs.insert("aligned".into(), aligned);
        let quarter = std::f64::consts::FRAC_PI_2;
        let straight = world.play("dart", Vec3::default(), 3, 0, 1.0).unwrap();
        let up = world.play_with("dart", Vec3::default(), 3, 0, turned(quarter)).unwrap();
        let fall = world.play_with("drop", Vec3::default(), 3, 0, turned(quarter)).unwrap();
        let along = world.play_with("aligned", Vec3::default(), 3, 0, turned(quarter)).unwrap();
        let samples = world.snapshot(15, false);
        let of = |h: &str| samples.iter().find(|p| p.instance == h).unwrap().clone();
        let (a, b, c, d) = (of(&straight), of(&up), of(&fall), of(&along));
        assert!((a.position.x - 1.0).abs() < 1e-3 && a.position.y.abs() < 1e-3, "unturned flies along +x");
        assert!(b.position.x.abs() < 1e-3 && (b.position.y - 1.0).abs() < 1e-3, "a quarter turn flies along +y");
        assert!((b.rotation - quarter).abs() < 1e-3, "the particle turns with the play");
        assert!(c.position.x.abs() < 1e-3 && c.position.y < b.position.y - 0.1, "gravity still pulls down, not sideways");
        assert!((d.rotation - quarter).abs() < 1e-3, "an aligned particle follows its turned flight, not twice");
        assert!(world.play_with("dart", Vec3::default(), 3, 0, turned(f64::NAN)).unwrap_err().starts_with("PARTICLE_ROTATION_INVALID"));
    }
    #[test]
    fn capacity_and_unknown_fields_fail_closed() {
        let mut d = definition();
        d.emitters[0].count = 1025;
        assert!(d.validate().is_err());
        let mut value = serde_json::to_value(definition()).unwrap();
        value["emitters"][0]["lifetme"] = serde_json::json!(30);
        assert!(serde_json::from_value::<ParticleDefinition>(value).is_err());
        let mut invalid = definition();
        invalid.emitters[0].velocity_mode = ParticleVelocityMode::Cone;
        assert!(invalid.validate().unwrap_err().contains("direction"));
    }
    #[test]
    fn stop_and_expiry_release_world_budget() {
        let mut world = ParticleWorld::default();
        crate::Shared::make_mut(&mut world.definitions).insert("spark".into(), definition());
        let id = world.play("spark", Vec3::default(), 1, 0, 1.0).unwrap();
        assert!(!world.snapshot(0, false).is_empty());
        assert!(world.stop(&id));
        assert!(world.snapshot(0, false).is_empty());
        world.play("spark", Vec3::default(), 1, 0, 1.0).unwrap();
        world.advance(999);
        assert!(world.live.is_empty());
    }
    fn limits(max_handles: u32, max_particles: u32) -> ParticleLimits {
        ParticleLimits { max_handles: NonZeroU32::new(max_handles).unwrap(), max_particles: NonZeroU32::new(max_particles).unwrap() }
    }
    #[test]
    fn the_declared_limits_bound_plays_and_batches_and_name_the_one_that_is_full() {
        let spark = definition();
        let size = spark.capacity() as u32;
        let mut world = ParticleWorld::default();
        world.limits = limits(2, size * 8);
        crate::Shared::make_mut(&mut world.definitions).insert("spark".into(), spark);
        let origins = |count: u32| vec![Vec3::default(); count as usize];
        let error = world.play_batch("spark", origins(9), 1, 0, ParticlePlay::default()).unwrap_err();
        assert!(error.contains("PARTICLE_CAPACITY") && error.contains("particles.max_particles"), "{error}");
        let error = world.play_batch("spark", origins(size * 8 + 1), 1, 0, ParticlePlay::default()).unwrap_err();
        assert!(error.contains("PARTICLE_CAPACITY") && error.contains("particles.max_particles"), "{error}");
        assert!(world.play_batch("spark", origins(0), 1, 0, ParticlePlay::default()).unwrap_err().contains("PARTICLE_BATCH_INVALID"));
        world.play_batch("spark", origins(7), 1, 0, ParticlePlay::default()).unwrap();
        let last = world.play("spark", Vec3::default(), 1, 0, 1.0).unwrap();
        for full in [world.play("spark", Vec3::default(), 1, 0, 1.0), world.play_batch("spark", origins(1), 1, 0, ParticlePlay::default())]
        {
            let error = full.unwrap_err();
            assert!(error.contains("PARTICLE_CAPACITY") && error.contains("particles.max_handles"), "{error}");
        }
        let stats = world.stats(0);
        assert_eq!((&stats["active_handles"], &stats["max_handles"]), (&2.into(), &2.into()));
        assert_eq!((&stats["reserved_particles"], &stats["max_particles"]), (&(size * 8).into(), &(size * 8).into()));
        assert!(world.stop(&last), "a refused play leaves the world as it was");
        world.play("spark", Vec3::default(), 1, 0, 1.0).unwrap();
    }
    #[test]
    fn live_count_is_the_number_of_particles_sampled() {
        let mut uneven = definition();
        let mut second = uneven.emitters[0].clone();
        second.id = "late".into();
        (second.count, second.interval_frames, second.start_delay_frames) = (3, 4, 5);
        (second.lifetime_frames, second.lifetime_random_frames) = (40, 33);
        uneven.emitters.push(second);
        let mut looping = ParticleDefinition { looping: true, ..uneven.clone() };
        looping.emitters[0].count = 2;
        let mut world = ParticleWorld::default();
        crate::Shared::make_mut(&mut world.definitions).extend([("uneven".to_string(), uneven), ("looping".to_string(), looping)]);
        let finished = world.play("uneven", Vec3::default(), 7, 0, 1.0).unwrap();
        let aura = world.play("looping", Vec3::default(), 11, 3, 1.0).unwrap();
        world.play_batch("uneven", vec![Vec3::default(); 5], u64::MAX - 1, 2, turned(0.5)).unwrap();
        let mut most = 0;
        for frame in 3..200 {
            match frame {
                9 => assert!(world.finish(&finished, frame)),
                90 => assert!(world.finish(&aura, frame)),
                _ => {}
            }
            let drawn = world.snapshot(frame, false).len();
            assert_eq!(world.stats(frame)["live_particles"], drawn, "frame {frame}");
            most = most.max(drawn);
            world.advance(frame);
        }
        assert!(most > 100 && world.live.is_empty(), "the plays were seen alive ({most}) and to their end");
    }
    fn still(e: &mut ParticleEmitter) {
        e.velocity_min = Vec3::default();
        e.velocity_max = Vec3::default();
        e.gravity = Vec3::default();
    }
    #[test]
    fn circles_lie_in_the_screen_plane_and_emission_scale_flattens_them() {
        let disc = one(|e| {
            still(e);
            e.count = 200;
            e.emission_shape = ParticleEmissionShape::Circle;
            e.emission_radius = 4.0;
            e.emission_scale = Vec3 { x: 1.0, y: 0.5, z: 1.0 };
        });
        let p = disc.sample(3, 0, Vec3::default()).unwrap();
        assert!(p.iter().all(|v| v.position.z == 0.0), "a 2D circle has no depth");
        assert!(p.iter().all(|v| (v.position.x / 4.0).powi(2) + (v.position.y / 2.0).powi(2) <= 1.00001), "inside the ellipse");
        let inner = p.iter().filter(|v| (v.position.x / 4.0).powi(2) + (v.position.y / 2.0).powi(2) < 0.25).count();
        assert!((25..=75).contains(&inner), "even over the area: about a quarter inside half the radius, got {inner}");
        assert!(p.iter().any(|v| v.position.y.abs() > 1.5), "the flattened axis still reaches its edge");
        let edge = one(|e| {
            still(e);
            e.count = 40;
            e.emission_shape = ParticleEmissionShape::CircleEdge;
            e.emission_radius = 3.0;
        });
        assert!(edge.sample(3, 0, Vec3::default()).unwrap().iter().all(|v| (v.position.x.hypot(v.position.y) - 3.0).abs() < 1e-5));
        let mut bad = one(still);
        bad.emitters[0].emission_scale = Vec3 { x: -1.0, y: 1.0, z: 1.0 };
        assert!(bad.validate().unwrap_err().starts_with("PARTICLE_SCALE_INVALID"));
    }
    #[test]
    fn a_play_scales_offsets_motion_and_size_together() {
        let d = one(|e| {
            e.emission_shape = ParticleEmissionShape::Circle;
            e.emission_radius = 2.0;
            e.size_start = 3.0;
            e.size_end = 3.0;
        });
        let mut world = ParticleWorld::default();
        crate::Shared::make_mut(&mut world.definitions).insert("puff".into(), d);
        let origin = Vec3 { x: 10.0, y: 0.0, z: 0.0 };
        let a = world.play("puff", origin, 4, 0, 1.0).unwrap();
        let b = world.play("puff", origin, 4, 0, 2.5).unwrap();
        let samples = world.snapshot(30, false);
        let of = |h: &str| samples.iter().find(|p| p.instance == h).unwrap().clone();
        let (one_x, big) = (of(&a), of(&b));
        assert!(((big.position.x - 10.0) - 2.5 * (one_x.position.x - 10.0)).abs() < 1e-4, "the path scales about the origin");
        assert!((big.size - 7.5).abs() < 1e-9);
        assert!(world.play("puff", origin, 4, 0, 0.0).unwrap_err().starts_with("PARTICLE_SCALE_INVALID"));
        assert!(world.play("puff", origin, 4, 0, f64::NAN).is_err());
    }
    #[test]
    fn turbulence_starts_at_birth_stays_bounded_and_is_seeded() {
        let calm = one(|e| {
            still(e);
            e.count = 32;
            e.emission_shape = ParticleEmissionShape::Circle;
            e.emission_radius = 5.0;
        });
        let mut windy = calm.clone();
        windy.emitters[0].noise_strength = Vec3 { x: 0.8, y: 0.8, z: 0.0 };
        windy.emitters[0].noise_frequency = 0.7;
        windy.emitters[0].noise_speed = 1.5;
        windy.validate().unwrap();
        let at = |d: &ParticleDefinition, frame| d.sample(11, frame, Vec3::default()).unwrap();
        let (c0, w0) = (at(&calm, 0), at(&windy, 0));
        for (c, w) in c0.iter().zip(&w0) {
            assert!((c.position.x - w.position.x).abs() < 1e-9 && (c.position.y - w.position.y).abs() < 1e-9, "no drift at birth");
        }
        let (c, w) = (at(&calm, 120), at(&windy, 120));
        let drift: Vec<f64> = c.iter().zip(&w).map(|(c, w)| (w.position.x - c.position.x).hypot(w.position.y - c.position.y)).collect();
        assert!(drift.iter().all(|d| *d <= 0.8 * 2.0 * std::f64::consts::SQRT_2 + 1e-9), "bounded by the strength");
        assert!(drift.iter().any(|d| *d > 0.05), "but the particles do wander");
        assert!(w.iter().all(|p| p.position.z == 0.0), "a zero axis stays still");
        assert_eq!(serde_json::to_value(&w).unwrap(), serde_json::to_value(at(&windy, 120)).unwrap());
        let (a, b) = (at(&windy, 60), at(&windy, 61));
        assert!(
            a.iter().zip(&b).all(|(a, b)| (a.position.x - b.position.x).hypot(a.position.y - b.position.y) < 0.1),
            "the drift is smooth frame to frame"
        );
        windy.emitters[0].noise_frequency = 0.0;
        assert!(windy.validate().unwrap_err().starts_with("PARTICLE_NOISE_INVALID"));
    }
    #[test]
    fn a_looping_effect_emits_until_finished_within_its_live_budget() {
        let mut d = one(|e| {
            still(e);
            e.count = 2;
            e.interval_frames = 5;
            e.lifetime_frames = 50;
        });
        d.duration_frames = 10;
        d.looping = true;
        d.validate().unwrap();
        assert_eq!(d.capacity(), 20, "two every five frames for fifty frames");
        assert_eq!(serde_json::to_value(&d).unwrap()["loop"], true);
        let mut world = ParticleWorld::default();
        crate::Shared::make_mut(&mut world.definitions).insert("aura".into(), d.clone());
        let h = world.play("aura", Vec3::default(), 1, 0, 1.0).unwrap();
        assert_eq!(world.stats(0)["reserved_particles"], 20);
        world.advance(5000);
        assert_eq!(world.snapshot(5000, false).len(), 20, "still emitting long after duration_frames");
        assert!(world.finish(&h, 5000));
        world.advance(5030);
        assert!(!world.snapshot(5030, false).is_empty() && world.snapshot(5030, false).len() < 20, "finish lets the last ones fade");
        world.advance(5051);
        assert_eq!(world.stats(5051)["active_handles"], 0);
        let mut busy = d.clone();
        busy.emitters[0].count = 103;
        assert!(busy.validate().unwrap_err().contains("alive"), "1030 alive at once is over budget");
        d.looping = false;
        let plain = d.sample(1, 5000, Vec3::default()).unwrap();
        assert!(plain.is_empty(), "without loop the same emitter stops after its duration");
    }
    #[test]
    fn erosion_rises_over_life_and_flipbooks_can_blend() {
        let d = one(|e| {
            still(e);
            e.lifetime_frames = 100;
            e.texture = Some("asset://fx/puff".into());
            e.texture_frames = Some(ParticleTextureFrames { blend: true, ..frames(4, 1) });
            e.erosion_keys = vec![ParticleErosionKey { t: 0.0, threshold: 0.0 }, ParticleErosionKey { t: 1.0, threshold: 0.8 }];
            e.erosion_softness = 0.25;
        });
        let at = |frame| d.sample(1, frame, Vec3::default()).unwrap()[0].clone();
        assert_eq!(at(0).erosion, Some([0.0, 0.25]));
        assert!((at(50).erosion.unwrap()[0] - 0.4).abs() < 1e-6);
        let mid = at(30);
        assert_eq!(mid.uv, Some([0.25, 0.0, 0.25, 1.0]));
        assert_eq!(mid.uv_next, Some([0.5, 0.0, 0.25, 1.0]));
        assert!((mid.frame_blend - 0.2).abs() < 1e-6, "30% of life is a fifth of the way from cell 1 to 2");
        let last = at(90);
        assert_eq!(last.uv, last.uv_next, "the last cell holds");
        let json = serde_json::to_value(&mid).unwrap();
        assert_eq!(json["erosion"][1], 0.25);
        let mut bad = d.clone();
        bad.emitters[0].erosion_keys[1].threshold = 1.5;
        assert!(bad.validate().unwrap_err().starts_with("PARTICLE_EROSION_INVALID"));
    }
}
