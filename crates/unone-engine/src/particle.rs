//! Seeded, fixed-frame 3D particles. Definitions are data; no host clock or script eval.
use crate::{Vec3, world::quantize_observation};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

fn validate_particle_vector(value: Vec3) -> Result<(), String> {
    if [value.x, value.y, value.z]
        .iter()
        .all(|n| n.is_finite() && n.abs() <= 1.0e9)
    {
        Ok(())
    } else {
        Err("PARTICLE_VECTOR_INVALID: finite coordinates within +/- 1e9 required".into())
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
/// `fps` 0 plays the frames once over each particle's life; otherwise they loop at that rate.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ParticleTextureFrames {
    pub columns: u32,
    pub rows: u32,
    /// Frames used, from the first cell; defaults to every cell.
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
fn is_world_space(value: &ParticleSpace) -> bool {
    *value == ParticleSpace::World
}

#[derive(Debug, Clone)]
struct Instance {
    definition: ParticleDefinition,
    position: Vec3,
    origins: Option<Vec<Vec3>>,
    /// Position samples are game-authored by `api.particle.move`; each birth of a world-space emitter
    /// keeps the position at its emission frame, leaving older particles behind; a local-space emitter's
    /// particles all stand about the latest position.
    path: Vec<(u64, Vec3)>,
    /// `finish` truncates future births but lets all already-born particles fade.
    emission_frames: Option<u64>,
    seed: u64,
    started: u64,
    /// Uniform size of this play: offsets, motion, turbulence and particle sizes scale together.
    scale: f64,
    /// Turn of this play about +Z (radians, anticlockwise in the screen plane): birth offsets, launch
    /// velocities, the orbit axis and particle rotation turn together; gravity stays in world space.
    rotation: f64,
}
impl Instance {
    fn emission_frames(&self) -> u64 {
        if self.definition.looping {
            return self.emission_frames.unwrap_or(u64::MAX);
        }
        let duration = u64::from(self.definition.duration_frames);
        self.emission_frames.unwrap_or(duration).min(duration)
    }
    fn reserved_particles(&self) -> u64 {
        let emitted = if self.definition.looping {
            self.definition.window_capacity()
        } else {
            self.definition.capacity_for(self.emission_frames())
        };
        emitted * self.origins.as_ref().map_or(1, |v| v.len() as u64)
    }
    fn max_lifetime(&self) -> u64 {
        self.definition
            .emitters
            .iter()
            .map(|e| u64::from(e.lifetime_frames))
            .max()
            .unwrap_or(0)
    }
    fn position_at(&self, frame: u64) -> Vec3 {
        self.path
            .iter()
            .rev()
            .find(|(at, _)| *at <= frame)
            .map_or(self.position, |(_, position)| *position)
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ParticleWorld {
    /// Shared with every WorldSnapshot rather than copied into it: it changes only when a scene loads or a developer
    /// patch edits it (through Arc::make_mut), so a publisher can tell an unchanged registry by the Arc alone.
    pub definitions: std::sync::Arc<BTreeMap<String, ParticleDefinition>>,
    live: BTreeMap<String, Instance>,
    next: u64,
}

impl ParticleDefinition {
    pub fn validate(&self) -> Result<(), String> {
        if self.version != 1
            || self.duration_frames == 0
            || self.duration_frames > 3600
            || self.emitters.is_empty()
            || self.emitters.len() > 16
        {
            return Err(
                "PARTICLE_DEFINITION_INVALID: version=1, duration 1..3600, emitters 1..16 required"
                    .into(),
            );
        }
        let mut ids = BTreeSet::new();
        for e in &self.emitters {
            if e.id.trim().is_empty()
                || !ids.insert(&e.id)
                || e.count == 0
                || e.start_delay_frames > 3600
                || e.interval_frames == 0
                || e.lifetime_frames == 0
                || e.lifetime_frames > 3600
            {
                return Err("PARTICLE_DEFINITION_INVALID: unique emitter IDs and positive count/interval/lifetime required".into());
            }
            for v in [
                e.spread,
                e.velocity_min,
                e.velocity_max,
                e.gravity,
                e.direction,
            ] {
                validate_particle_vector(v)?;
            }
            let scalar_values = [
                e.emission_radius,
                e.cone_angle_degrees,
                e.speed_min,
                e.speed_max,
                e.size_start,
                e.size_end,
                e.rotation_start,
                e.rotation_end,
                e.angular_velocity,
            ];
            if scalar_values
                .iter()
                .any(|v| !v.is_finite() || v.abs() > 1.0e9)
                || e.emission_radius < 0.0
                || e.cone_angle_degrees < 0.0
                || e.cone_angle_degrees > 180.0
                || e.speed_min < 0.0
                || e.speed_max < e.speed_min
                || e.size_start < 0.0
                || e.size_end < 0.0
                || e.size_start > 1000.0
                || e.size_end > 1000.0
                || e.spread.x < 0.0
                || e.spread.y < 0.0
                || e.spread.z < 0.0
                || e.velocity_min.x > e.velocity_max.x
                || e.velocity_min.y > e.velocity_max.y
                || e.velocity_min.z > e.velocity_max.z
                || (e.velocity_mode == ParticleVelocityMode::Cone
                    && vector_length(e.direction) <= f64::EPSILON)
                || !e
                    .color_start
                    .iter()
                    .chain(&e.color_end)
                    .all(|n| n.is_finite() && (0.0..=1.0).contains(n))
            {
                return Err("PARTICLE_DEFINITION_INVALID: invalid shape, direction, velocity, curve endpoints or RGBA".into());
            }
            if let Some(texture) = &e.texture
                && (texture.trim().is_empty()
                    || texture.len() > 512
                    || texture.chars().any(char::is_control))
            {
                return Err("PARTICLE_TEXTURE_INVALID: texture must be a non-empty asset id of at most 512 characters".into());
            }
            validate_emitter_extensions(e)?;
        }
        if self.capacity() > 1024 {
            return Err(if self.looping {
                "PARTICLE_CAPACITY: a looping effect may keep at most 1024 particles alive (count x lifetime / interval)".into()
            } else {
                "PARTICLE_CAPACITY: an effect may emit at most 1024 particles per play".into()
            });
        }
        Ok(())
    }
    fn capacity_for(&self, duration_frames: u64) -> u64 {
        self.emitters
            .iter()
            .map(|e| {
                u64::from(e.count)
                    * duration_frames
                        .saturating_sub(u64::from(e.start_delay_frames))
                        .div_ceil(u64::from(e.interval_frames.max(1)))
            })
            .sum()
    }
    /// The most particles a looping effect has alive at once.
    fn window_capacity(&self) -> u64 {
        self.emitters
            .iter()
            .map(|e| u64::from(e.count) * u64::from(e.lifetime_frames).div_ceil(u64::from(e.interval_frames.max(1))))
            .sum()
    }
    fn capacity(&self) -> u64 {
        if self.looping {
            self.window_capacity()
        } else {
            self.capacity_for(u64::from(self.duration_frames))
        }
    }
    /// Pure sampling supports deterministic frame scrubbing without advancing a game.
    pub fn sample(
        &self,
        seed: u64,
        age: u64,
        position: Vec3,
    ) -> Result<Vec<ParticleSnapshot>, String> {
        self.validate()?;
        validate_particle_vector(position)?;
        let emission = if self.looping { u64::MAX } else { u64::from(self.duration_frames) };
        Ok(sample(self, seed, age, emission, 1.0, 0.0, |_| position, "preview"))
    }
}

impl ParticleWorld {
    fn reserved_particles(&self) -> u64 {
        self.live.values().map(Instance::reserved_particles).sum()
    }
    fn insert(
        &mut self,
        definition: ParticleDefinition,
        seed: u64,
        frame: u64,
        position: Vec3,
        origins: Option<Vec<Vec3>>,
        scale: f64,
        rotation: f64,
    ) -> String {
        self.next += 1;
        let handle = format!("particle-{}", self.next);
        let path = if origins.is_none() {
            vec![(frame, position)]
        } else {
            Vec::new()
        };
        self.live.insert(
            handle.clone(),
            Instance {
                definition,
                position,
                origins,
                path,
                emission_frames: None,
                seed,
                started: frame,
                scale,
                rotation,
            },
        );
        handle
    }
    pub fn play(
        &mut self,
        effect: &str,
        position: Vec3,
        seed: u64,
        frame: u64,
        scale: f64,
    ) -> Result<String, String> {
        self.play_turned(effect, position, seed, frame, scale, 0.0)
    }
    /// `play` turned by `rotation` radians about +Z: one cone or line definition aimed any way.
    pub fn play_turned(
        &mut self,
        effect: &str,
        position: Vec3,
        seed: u64,
        frame: u64,
        scale: f64,
        rotation: f64,
    ) -> Result<String, String> {
        validate_particle_vector(position)?;
        validate_scale(scale)?;
        validate_rotation(rotation)?;
        let definition = self
            .definitions
            .get(effect)
            .ok_or_else(|| format!("PARTICLE_NOT_FOUND: {effect}"))?
            .clone();
        definition.validate()?;
        if self.live.len() >= 64 || self.reserved_particles() + definition.capacity() > 4096 {
            return Err("PARTICLE_CAPACITY: world budget exceeded; stop existing effects".into());
        }
        Ok(self.insert(definition, seed, frame, position, None, scale, rotation))
    }
    pub fn play_batch(
        &mut self,
        effect: &str,
        origins: Vec<Vec3>,
        seed: u64,
        frame: u64,
        scale: f64,
        rotation: f64,
    ) -> Result<String, String> {
        validate_scale(scale)?;
        validate_rotation(rotation)?;
        if origins.is_empty() || origins.len() > 4096 {
            return Err("PARTICLE_BATCH_INVALID: 1..4096 positions required".into());
        }
        for &position in &origins {
            validate_particle_vector(position)?;
        }
        let definition = self
            .definitions
            .get(effect)
            .ok_or_else(|| format!("PARTICLE_NOT_FOUND: {effect}"))?
            .clone();
        definition.validate()?;
        if self.live.len() >= 64
            || self.reserved_particles() + definition.capacity() * origins.len() as u64 > 4096
        {
            return Err("PARTICLE_CAPACITY: world budget exceeded; stop existing effects".into());
        }
        Ok(self.insert(definition, seed, frame, Vec3::default(), Some(origins), scale, rotation))
    }
    /// Move the emission origin. Existing particles keep their birth positions, except those of
    /// `"space": "local"` emitters, which move with it.
    pub fn move_to(&mut self, handle: &str, position: Vec3, frame: u64) -> Result<bool, String> {
        validate_particle_vector(position)?;
        let Some(instance) = self.live.get_mut(handle) else {
            return Ok(false);
        };
        if instance.origins.is_some() {
            return Ok(false);
        }
        if frame < instance.started {
            return Err("PARTICLE_FRAME_INVALID: move precedes play".into());
        }
        if let Some((last_frame, _)) = instance.path.last() {
            if frame < *last_frame {
                return Err("PARTICLE_FRAME_INVALID: move frames must be monotonic".into());
            }
            if frame == *last_frame {
                if let Some(last) = instance.path.last_mut() {
                    last.1 = position;
                }
                return Ok(true);
            }
        }
        instance.path.push((frame, position));
        Ok(true)
    }
    /// Stop future births while existing samples complete their authored lifetime.
    pub fn finish(&mut self, handle: &str, frame: u64) -> bool {
        let Some(instance) = self.live.get_mut(handle) else {
            return false;
        };
        let age = frame.saturating_sub(instance.started).saturating_add(1);
        let until = if instance.definition.looping {
            age
        } else {
            age.min(u64::from(instance.definition.duration_frames))
        };
        instance.emission_frames = Some(instance.emission_frames().min(until));
        true
    }
    pub fn stats(&self, frame: u64) -> serde_json::Value {
        serde_json::json!({"active_handles":self.live.len(),"max_handles":64,"reserved_particles":self.reserved_particles(),"max_particles":4096,"live_particles":self.snapshot(frame).len()})
    }
    pub fn stop(&mut self, handle: &str) -> bool {
        self.live.remove(handle).is_some()
    }
    pub fn advance(&mut self, frame: u64) {
        self.live.retain(|_, instance| {
            let emission = instance.emission_frames();
            frame.saturating_sub(instance.started) < emission.saturating_add(instance.max_lifetime())
        });
    }
    pub fn snapshot(&self, frame: u64) -> Vec<ParticleSnapshot> {
        self.live
            .iter()
            .flat_map(|(handle, instance)| {
                let age = frame.saturating_sub(instance.started);
                if let Some(origins) = &instance.origins {
                    origins
                        .iter()
                        .enumerate()
                        .flat_map(|(index, &origin)| {
                            let mut particles = sample(
                                &instance.definition,
                                instance.seed.wrapping_add(index as u64),
                                age,
                                instance.emission_frames(),
                                instance.scale,
                                instance.rotation,
                                |_| origin,
                                &format!("{handle}:{index}"),
                            );
                            for particle in &mut particles {
                                particle.instance = handle.clone();
                            }
                            particles
                        })
                        .collect::<Vec<_>>()
                } else {
                    sample(
                        &instance.definition,
                        instance.seed,
                        age,
                        instance.emission_frames(),
                        instance.scale,
                        instance.rotation,
                        |born| instance.position_at(instance.started + born),
                        handle,
                    )
                }
            })
            .collect()
    }
}

fn validate_rotation(rotation: f64) -> Result<(), String> {
    if rotation.is_finite() && rotation.abs() <= 1000.0 {
        Ok(())
    } else {
        Err("PARTICLE_ROTATION_INVALID: rotation must be finite radians within -1000..1000".into())
    }
}
fn turn_z(v: Vec3, cos: f64, sin: f64) -> Vec3 {
    Vec3 { x: v.x * cos - v.y * sin, y: v.x * sin + v.y * cos, z: v.z }
}
fn validate_scale(scale: f64) -> Result<(), String> {
    if scale.is_finite() && (0.001..=1000.0).contains(&scale) {
        Ok(())
    } else {
        Err("PARTICLE_SCALE_INVALID: scale must be finite within 0.001..1000".into())
    }
}
fn validate_emitter_extensions(e: &ParticleEmitter) -> Result<(), String> {
    let finite = |v: f64, max: f64| v.is_finite() && v.abs() <= max;
    let s = e.emission_scale;
    if ![s.x, s.y, s.z].iter().all(|v| finite(*v, 1.0e6) && *v >= 0.0) {
        return Err("PARTICLE_SCALE_INVALID: emission_scale needs finite, non-negative axes".into());
    }
    let n = e.noise_strength;
    if ![n.x, n.y, n.z].iter().all(|v| finite(*v, 1.0e6) && *v >= 0.0)
        || !finite(e.noise_frequency, 1.0e4)
        || e.noise_frequency <= 0.0
        || !finite(e.noise_speed, 1.0e4)
        || e.noise_speed < 0.0
    {
        return Err("PARTICLE_NOISE_INVALID: noise_strength axes 0..1e6, noise_frequency above 0 and noise_speed 0..1e4 required".into());
    }
    if !(e.erosion_softness.is_finite() && (0.001..=1.0).contains(&e.erosion_softness)) {
        return Err("PARTICLE_EROSION_INVALID: erosion_softness must be 0.001..1".into());
    }
    if !finite(e.drag, 1000.0) || e.drag < 0.0 {
        return Err("PARTICLE_DRAG_INVALID: drag must be finite and 0..1000 per second".into());
    }
    if !finite(e.orbit_velocity, 1.0e4) {
        return Err("PARTICLE_ORBIT_INVALID: orbit_velocity must be finite within +/- 10000 rad/s".into());
    }
    validate_particle_vector(e.orbit_axis)?;
    if !finite(e.size_random, 1.0)
        || e.size_random < 0.0
        || !finite(e.rotation_random, 1.0e9)
        || e.rotation_random < 0.0
        || !finite(e.angular_velocity_random, 1.0e9)
        || e.angular_velocity_random < 0.0
        || e.lifetime_random_frames >= e.lifetime_frames
    {
        return Err("PARTICLE_RANDOM_INVALID: size_random 0..1, non-negative rotation/angular randomness and lifetime_random_frames below lifetime_frames required".into());
    }
    let keys = |ts: &mut dyn Iterator<Item = f64>, n: usize| {
        let ts: Vec<f64> = ts.collect();
        n == 0
            || ((2..=8).contains(&n)
                && ts.iter().all(|t| t.is_finite() && (0.0..=1.0).contains(t))
                && ts.windows(2).all(|w| w[0] < w[1]))
    };
    if !keys(&mut e.size_keys.iter().map(|k| k.t), e.size_keys.len())
        || e.size_keys.iter().any(|k| !k.size.is_finite() || !(0.0..=1000.0).contains(&k.size))
    {
        return Err("PARTICLE_CURVE_INVALID: size_keys need 2-8 keys with increasing t in 0..1 and sizes 0..1000".into());
    }
    if !keys(&mut e.color_keys.iter().map(|k| k.t), e.color_keys.len())
        || e.color_keys.iter().any(|k| !k.color.iter().all(|n| n.is_finite() && (0.0..=1.0).contains(n)))
    {
        return Err("PARTICLE_CURVE_INVALID: color_keys need 2-8 keys with increasing t in 0..1 and RGBA in 0..1".into());
    }
    if !keys(&mut e.erosion_keys.iter().map(|k| k.t), e.erosion_keys.len())
        || e.erosion_keys.iter().any(|k| !k.threshold.is_finite() || !(0.0..=1.0).contains(&k.threshold))
    {
        return Err("PARTICLE_EROSION_INVALID: erosion_keys need 2-8 keys with increasing t in 0..1 and thresholds 0..1".into());
    }
    if let Some(frames) = &e.texture_frames {
        let cells = frames.columns.saturating_mul(frames.rows);
        if e.texture.is_none()
            || !(1..=64).contains(&frames.columns)
            || !(1..=64).contains(&frames.rows)
            || frames.count.is_some_and(|n| n == 0 || n > cells)
            || !finite(frames.fps, 240.0)
            || frames.fps < 0.0
        {
            return Err("PARTICLE_FRAMES_INVALID: texture_frames needs a texture, 1-64 columns and rows, a count within the cells and fps 0..240".into());
        }
    }
    Ok(())
}
/// Value of a key curve at t (linear between keys, held beyond the ends).
fn curve<const N: usize>(keys: &[(f64, [f64; N])], t: f64) -> [f64; N] {
    let first = keys[0];
    if t <= first.0 {
        return first.1;
    }
    for pair in keys.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if t <= b.0 {
            let f = (t - a.0) / (b.0 - a.0);
            return std::array::from_fn(|i| a.1[i] + (b.1[i] - a.1[i]) * f);
        }
    }
    keys[keys.len() - 1].1
}
/// Displacement and velocity after t seconds from v0 under constant gravity g and linear drag k (closed form).
fn motion(v0: f64, g: f64, k: f64, t: f64) -> (f64, f64) {
    if k <= 1.0e-9 {
        return (v0 * t + 0.5 * g * t * t, v0 + g * t);
    }
    let decay = (-k * t).exp();
    let terminal = g / k;
    ((v0 - terminal) * (1.0 - decay) / k + terminal * t, (v0 - terminal) * decay + terminal)
}
/// Rotate v around the unit axis by angle (Rodrigues).
fn rotate_around(v: Vec3, axis: Vec3, angle: f64) -> Vec3 {
    let (s, c) = angle.sin_cos();
    let k = axis;
    let kxv = cross(k, v);
    let kdv = k.x * v.x + k.y * v.y + k.z * v.z;
    Vec3 {
        x: v.x * c + kxv.x * s + k.x * kdv * (1.0 - c),
        y: v.y * c + kxv.y * s + k.y * kdv * (1.0 - c),
        z: v.z * c + kxv.z * s + k.z * kdv * (1.0 - c),
    }
}
fn unit(seed: u64, emitter: &str, index: u64, channel: u64) -> f64 {
    let mut n =
        seed ^ index.wrapping_mul(0x9e3779b97f4a7c15) ^ channel.wrapping_mul(0xd6e8feb86659fd93);
    for b in emitter.bytes() {
        n = (n ^ u64::from(b)).wrapping_mul(1099511628211);
    }
    n = (n ^ (n >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    n = (n ^ (n >> 27)).wrapping_mul(0x94d049bb133111eb);
    n ^= n >> 31;
    (n >> 11) as f64 / 9007199254740992.0
}
fn vector_length(v: Vec3) -> f64 {
    (v.x * v.x + v.y * v.y + v.z * v.z).sqrt()
}
fn normalize(v: Vec3) -> Vec3 {
    let length = vector_length(v);
    if length <= f64::EPSILON {
        Vec3::default()
    } else {
        Vec3 {
            x: v.x / length,
            y: v.y / length,
            z: v.z / length,
        }
    }
}
fn cross(a: Vec3, b: Vec3) -> Vec3 {
    Vec3 {
        x: a.y * b.z - a.z * b.y,
        y: a.z * b.x - a.x * b.z,
        z: a.x * b.y - a.y * b.x,
    }
}
fn eased(easing: ParticleEasing, t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    match easing {
        ParticleEasing::Linear => t,
        ParticleEasing::EaseIn => t * t,
        ParticleEasing::EaseOut => 1.0 - (1.0 - t) * (1.0 - t),
        ParticleEasing::SmoothStep => t * t * (3.0 - 2.0 * t),
    }
}
fn sphere_direction(seed: u64, emitter: &str, index: u64, channel: u64) -> Vec3 {
    let y = unit(seed, emitter, index, channel) * 2.0 - 1.0;
    let angle = unit(seed, emitter, index, channel + 1) * std::f64::consts::TAU;
    let radius = (1.0 - y * y).max(0.0).sqrt();
    Vec3 {
        x: radius * angle.cos(),
        y,
        z: radius * angle.sin(),
    }
}
fn offset(e: &ParticleEmitter, seed: u64, index: u64) -> Vec3 {
    let random = |channel| unit(seed, &e.id, index, channel) * 2.0 - 1.0;
    match e.emission_shape {
        ParticleEmissionShape::Point => Vec3::default(),
        ParticleEmissionShape::Box => Vec3 {
            x: random(0) * e.spread.x,
            y: random(1) * e.spread.y,
            z: random(2) * e.spread.z,
        },
        ParticleEmissionShape::Sphere => {
            let direction = sphere_direction(seed, &e.id, index, 0);
            let radius = unit(seed, &e.id, index, 2).cbrt() * e.emission_radius;
            Vec3 {
                x: direction.x * radius,
                y: direction.y * radius,
                z: direction.z * radius,
            }
        }
        ParticleEmissionShape::Ring => {
            let angle = unit(seed, &e.id, index, 0) * std::f64::consts::TAU;
            Vec3 {
                x: angle.cos() * e.emission_radius,
                y: random(1) * e.spread.y,
                z: angle.sin() * e.emission_radius,
            }
        }
        ParticleEmissionShape::Circle | ParticleEmissionShape::CircleEdge => {
            let angle = unit(seed, &e.id, index, 0) * std::f64::consts::TAU;
            let radius = if e.emission_shape == ParticleEmissionShape::Circle {
                unit(seed, &e.id, index, 2).sqrt() * e.emission_radius
            } else {
                e.emission_radius
            };
            Vec3 {
                x: angle.cos() * radius,
                y: angle.sin() * radius,
                z: 0.0,
            }
        }
    }
}
/// The birth offset of a particle: its shape, then `emission_scale` per axis.
fn birth(e: &ParticleEmitter, seed: u64, index: u64) -> Vec3 {
    let o = offset(e, seed, index);
    let s = e.emission_scale;
    Vec3 { x: o.x * s.x, y: o.y * s.y, z: o.z * s.z }
}
fn lattice(x: i64, y: i64, z: i64) -> f64 {
    let mut n = (x as u64).wrapping_mul(0x9e3779b97f4a7c15)
        ^ (y as u64).wrapping_mul(0xc2b2ae3d27d4eb4f)
        ^ (z as u64).wrapping_mul(0x165667b19e3779f9);
    n = (n ^ (n >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    n = (n ^ (n >> 27)).wrapping_mul(0x94d049bb133111eb);
    n ^= n >> 31;
    (n >> 11) as f64 / 9007199254740992.0
}
/// Smooth 3D value noise in 0..1 (quintic interpolation, so motion through it has no kinks).
fn value_noise(x: f64, y: f64, z: f64) -> f64 {
    let (fx, fy, fz) = (x.floor(), y.floor(), z.floor());
    let (ix, iy, iz) = (fx as i64, fy as i64, fz as i64);
    let fade = |t: f64| t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
    let (u, v, w) = (fade(x - fx), fade(y - fy), fade(z - fz));
    let lerp = |a: f64, b: f64, t: f64| a + (b - a) * t;
    let corner = |dx: i64, dy: i64, dz: i64| lattice(ix + dx, iy + dy, iz + dz);
    lerp(
        lerp(lerp(corner(0, 0, 0), corner(1, 0, 0), u), lerp(corner(0, 1, 0), corner(1, 1, 0), u), v),
        lerp(lerp(corner(0, 0, 1), corner(1, 0, 1), u), lerp(corner(0, 1, 1), corner(1, 1, 1), u), v),
        w,
    )
}
/// Turbulent drift after t seconds: zero at birth, then the change of a noise field sampled where the particle was
/// born, so neighbours move together and the path stays smooth and seekable.
fn turbulence(e: &ParticleEmitter, seed: u64, index: u64, born_at: Vec3, t: f64) -> Vec3 {
    let f = e.noise_frequency;
    let phase = unit(seed, &e.id, index, 17) * 61.0;
    let time = t * e.noise_speed;
    let axis = |k: f64, strength: f64| {
        if strength == 0.0 {
            return 0.0;
        }
        let (x, y, z) = (born_at.x * f + phase + k * 31.7, born_at.y * f + k * 17.3, born_at.z * f + k * 11.1);
        strength * 2.0 * (value_noise(x, y, z + time) - value_noise(x, y, z))
    };
    Vec3 { x: axis(0.0, e.noise_strength.x), y: axis(1.0, e.noise_strength.y), z: axis(2.0, e.noise_strength.z) }
}
fn velocity(e: &ParticleEmitter, seed: u64, index: u64, offset: Vec3) -> Vec3 {
    match e.velocity_mode {
        ParticleVelocityMode::Vector => {
            let axis = |n, min, max| min + (max - min) * unit(seed, &e.id, index, n);
            Vec3 {
                x: axis(3, e.velocity_min.x, e.velocity_max.x),
                y: axis(4, e.velocity_min.y, e.velocity_max.y),
                z: axis(5, e.velocity_min.z, e.velocity_max.z),
            }
        }
        ParticleVelocityMode::Radial => {
            let direction = if vector_length(offset) > f64::EPSILON {
                normalize(offset)
            } else {
                sphere_direction(seed, &e.id, index, 6)
            };
            let speed = e.speed_min + (e.speed_max - e.speed_min) * unit(seed, &e.id, index, 9);
            Vec3 {
                x: direction.x * speed,
                y: direction.y * speed,
                z: direction.z * speed,
            }
        }
        ParticleVelocityMode::Cone => {
            let axis = normalize(e.direction);
            let reference = if axis.y.abs() < 0.999 {
                Vec3 {
                    x: 0.0,
                    y: 1.0,
                    z: 0.0,
                }
            } else {
                Vec3 {
                    x: 1.0,
                    y: 0.0,
                    z: 0.0,
                }
            };
            let tangent = normalize(cross(axis, reference));
            let bitangent = cross(axis, tangent);
            let angle = unit(seed, &e.id, index, 10) * std::f64::consts::TAU;
            let cos_min = e.cone_angle_degrees.to_radians().cos();
            let cos_theta = 1.0 - unit(seed, &e.id, index, 11) * (1.0 - cos_min);
            let sin_theta = (1.0 - cos_theta * cos_theta).max(0.0).sqrt();
            let direction = Vec3 {
                x: axis.x * cos_theta
                    + (tangent.x * angle.cos() + bitangent.x * angle.sin()) * sin_theta,
                y: axis.y * cos_theta
                    + (tangent.y * angle.cos() + bitangent.y * angle.sin()) * sin_theta,
                z: axis.z * cos_theta
                    + (tangent.z * angle.cos() + bitangent.z * angle.sin()) * sin_theta,
            };
            let speed = e.speed_min + (e.speed_max - e.speed_min) * unit(seed, &e.id, index, 9);
            Vec3 {
                x: direction.x * speed,
                y: direction.y * speed,
                z: direction.z * speed,
            }
        }
    }
}
fn sample<F>(
    d: &ParticleDefinition,
    seed: u64,
    age: u64,
    emission_frames: u64,
    scale: f64,
    turn: f64,
    origin_at: F,
    handle: &str,
) -> Vec<ParticleSnapshot>
where
    F: Fn(u64) -> Vec3,
{
    let mut result = Vec::new();
    let mut emitters = d.emitters.iter().collect::<Vec<_>>();
    emitters.sort_by(|a, b| a.id.cmp(&b.id));
    for e in emitters {
        let size_keys: Vec<(f64, [f64; 1])> = e.size_keys.iter().map(|k| (k.t, [k.size])).collect();
        let color_keys: Vec<(f64, [f64; 4])> = e.color_keys.iter().map(|k| (k.t, k.color)).collect();
        let (turn_cos, turn_sin) = (turn.cos(), turn.sin());
        let axis = if is_zero_vector(&e.orbit_axis) { Vec3 { x: 0.0, y: 0.0, z: 1.0 } } else { turn_z(normalize(e.orbit_axis), turn_cos, turn_sin) };
        let erosion_keys: Vec<(f64, [f64; 1])> = e.erosion_keys.iter().map(|k| (k.t, [k.threshold])).collect();
        let noisy = !is_zero_vector(&e.noise_strength);
        // Only births that can still be alive: a looping emitter never walks its whole history.
        let start = u64::from(e.start_delay_frames);
        let interval = u64::from(e.interval_frames.max(1));
        let end = emission_frames.min(age.saturating_add(1));
        let earliest = (age + 1).saturating_sub(u64::from(e.lifetime_frames)).max(start);
        let mut next_born = start + earliest.saturating_sub(start).div_ceil(interval) * interval;
        while next_born < end {
            let born = next_born;
            next_born += interval;
            if born > age || age - born >= u64::from(e.lifetime_frames) {
                continue;
            }
            let t = (age - born) as f64 / 60.0;
            let origin = origin_at(if e.space == ParticleSpace::Local { age } else { born });
            for j in 0..u64::from(e.count) {
                let index = born * u64::from(e.count) + j;
                let signed = |channel| unit(seed, &e.id, index, channel) * 2.0 - 1.0;
                // per-particle lifetime (randomness only shortens it, so the instance's maximum stays authored)
                let lifetime = if e.lifetime_random_frames > 0 {
                    e.lifetime_frames - (unit(seed, &e.id, index, 15) * f64::from(e.lifetime_random_frames + 1)).floor().min(f64::from(e.lifetime_random_frames)) as u32
                } else {
                    e.lifetime_frames
                };
                if age - born >= u64::from(lifetime) {
                    continue;
                }
                let normalized = (age - born) as f64 / f64::from(lifetime);
                let size_t = eased(e.size_easing, normalized);
                let color_t = eased(e.color_easing, normalized);
                // The play's turn: offsets and launch velocity in the effect's frame, then turned; gravity is world.
                let authored = birth(e, seed, index);
                let initial = turn_z(authored, turn_cos, turn_sin);
                let v = turn_z(velocity(e, seed, index, authored), turn_cos, turn_sin);
                let (dx, vx) = motion(v.x, e.gravity.x, e.drag, t);
                let (dy, vy) = motion(v.y, e.gravity.y, e.drag, t);
                let (dz, vz) = motion(v.z, e.gravity.z, e.drag, t);
                let mut relative = Vec3 { x: initial.x + dx, y: initial.y + dy, z: initial.z + dz };
                if noisy {
                    let drift = turbulence(e, seed, index, initial, t);
                    relative = Vec3 { x: relative.x + drift.x, y: relative.y + drift.y, z: relative.z + drift.z };
                }
                let mut travel = Vec3 { x: vx, y: vy, z: vz };
                if e.orbit_velocity != 0.0 {
                    // the whole path turns around the origin: velocity gains the tangential term w x r
                    let angle = e.orbit_velocity * t;
                    let turned = rotate_around(relative, axis, angle);
                    let spin = cross(axis, turned);
                    let moved = rotate_around(travel, axis, angle);
                    travel = Vec3 { x: moved.x + spin.x * e.orbit_velocity, y: moved.y + spin.y * e.orbit_velocity, z: moved.z + spin.z * e.orbit_velocity };
                    relative = turned;
                }
                let base_size = if size_keys.is_empty() { e.size_start + (e.size_end - e.size_start) * size_t } else { curve(&size_keys, normalized)[0] };
                let size = (base_size * (1.0 + signed(12) * e.size_random)).max(0.0) * scale;
                let color = if color_keys.is_empty() {
                    std::array::from_fn(|i| e.color_start[i] + (e.color_end[i] - e.color_start[i]) * color_t)
                } else {
                    curve(&color_keys, normalized)
                };
                let spin_rate = e.angular_velocity + signed(14) * e.angular_velocity_random;
                let mut rotation = e.rotation_start + (e.rotation_end - e.rotation_start) * size_t + spin_rate * t + signed(13) * e.rotation_random;
                if e.align_to_velocity && (travel.x != 0.0 || travel.y != 0.0) {
                    rotation += travel.y.atan2(travel.x);
                } else {
                    rotation += turn;
                }
                let mut uv_next = None;
                let mut frame_blend = 0.0;
                let uv = e.texture_frames.as_ref().filter(|_| e.texture.is_some()).map(|frames| {
                    let count = frames.count.unwrap_or(frames.columns * frames.rows).max(1);
                    let start = if frames.random_start { (unit(seed, &e.id, index, 16) * f64::from(count)).floor() as u32 } else { 0 };
                    let progress = if frames.fps > 0.0 { t * frames.fps } else { normalized * f64::from(count) };
                    let step = progress.floor() as u32;
                    let frame = (start + step) % count;
                    let (w, h) = (1.0 / f64::from(frames.columns), 1.0 / f64::from(frames.rows));
                    let cell = |frame: u32| [quantize_observation(f64::from(frame % frames.columns) * w), quantize_observation(f64::from(frame / frames.columns) * h), quantize_observation(w), quantize_observation(h)];
                    if frames.blend {
                        // Played once over life, the last cell holds; at a rate the cells loop.
                        let next_step = if frames.fps > 0.0 { step + 1 } else { (step + 1).min(count - 1) };
                        uv_next = Some(cell((start + next_step) % count));
                        frame_blend = quantize_observation(progress - progress.floor());
                    }
                    cell(frame)
                });
                let erosion = (!erosion_keys.is_empty()).then(|| [quantize_observation(curve(&erosion_keys, normalized)[0]), quantize_observation(e.erosion_softness)]);
                result.push(ParticleSnapshot {
                    id: format!("{handle}/{}/{index}", e.id),
                    instance: handle.into(),
                    emitter: e.id.clone(),
                    position: Vec3 {
                        x: quantize_observation(origin.x + relative.x * scale),
                        y: quantize_observation(origin.y + relative.y * scale),
                        z: quantize_observation(origin.z + relative.z * scale),
                    },
                    size: quantize_observation(size),
                    color: color.map(|c| quantize_observation(c.clamp(0.0, 1.0))),
                    rotation: quantize_observation(rotation),
                    sprite_shape: e.sprite_shape,
                    texture: e.texture.clone(),
                    uv,
                    uv_next,
                    frame_blend,
                    erosion,
                    additive: e.additive,
                });
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    fn definition() -> ParticleDefinition {
        serde_json::from_str(include_str!("../../../tests/fixtures/spark.particle.json")).unwrap()
    }
    #[test]
    fn batch_origins_are_bounded_atomic_and_share_a_handle() {
        let mut world = ParticleWorld::default();
        std::sync::Arc::make_mut(&mut world.definitions).insert("spark".into(), definition());
        let h = world
            .play_batch(
                "spark",
                vec![
                    Vec3::default(),
                    Vec3 {
                        x: 10.,
                        y: 0.,
                        z: 0.,
                    },
                ],
                42,
                0,
                1.0,
                0.0,
            )
            .unwrap();
        let a = world.snapshot(1);
        let b = world.snapshot(1);
        assert_eq!(
            serde_json::to_value(&a).unwrap(),
            serde_json::to_value(&b).unwrap()
        );
        assert!(a.iter().all(|p| p.instance == h));
        let ids: BTreeSet<_> = a.iter().map(|p| &p.id).collect();
        assert_eq!(ids.len(), a.len());
        assert!(
            world
                .play_batch(
                    "spark",
                    vec![Vec3 {
                        x: f64::NAN,
                        y: 0.,
                        z: 0.
                    }],
                    0,
                    0,
                    1.0,
                    0.0
                )
                .is_err()
        );
        assert!(
            world
                .play_batch("spark", vec![Vec3::default(); 4096], 0, 0, 1.0, 0.0)
                .is_err()
        );
        assert_eq!(world.stats(1)["active_handles"], 1);
        assert!(world.stop(&h));
        assert_eq!(world.stats(1)["reserved_particles"], 0);
    }
    #[test]
    fn sampling_is_seeded_seekable_and_backward_compatible() {
        let d = definition();
        let a = d.sample(7, 15, Vec3::default()).unwrap();
        assert_eq!(
            serde_json::to_value(&a).unwrap(),
            serde_json::to_value(d.sample(7, 15, Vec3::default()).unwrap()).unwrap()
        );
        assert_ne!(
            serde_json::to_value(&a).unwrap(),
            serde_json::to_value(d.sample(8, 15, Vec3::default()).unwrap()).unwrap()
        );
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
        e.direction = Vec3 {
            x: 1.,
            y: 0.,
            z: 0.,
        };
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
        let round: ParticleDefinition =
            serde_json::from_value(serde_json::to_value(&d).unwrap()).unwrap();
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
        assert!(d.sample(1, 60, Vec3::default()).unwrap()[0].position.x < plain.sample(1, 60, Vec3::default()).unwrap()[0].position.x, "drag slows the launch");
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
        assert!((start.position.x + half.position.x).abs() < 1e-4 && (start.position.y + half.position.y).abs() < 1e-4, "half a turn mirrors the point");
    }
    #[test]
    fn keys_shape_size_and_colour_over_life() {
        let d = one(|e| {
            e.lifetime_frames = 100;
            e.size_keys = vec![ParticleSizeKey { t: 0.0, size: 0.0 }, ParticleSizeKey { t: 0.2, size: 20.0 }, ParticleSizeKey { t: 1.0, size: 10.0 }];
            e.color_keys = vec![ParticleColorKey { t: 0.0, color: [1.0, 1.0, 1.0, 0.0] }, ParticleColorKey { t: 0.1, color: [1.0, 1.0, 1.0, 1.0] }, ParticleColorKey { t: 1.0, color: [1.0, 0.0, 0.0, 0.0] }];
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
            e.texture_frames = Some(ParticleTextureFrames { columns: 2, rows: 2, count: None, fps: 0.0, random_start: false, blend: false });
        });
        let uv = |d: &ParticleDefinition, frame| d.sample(1, frame, Vec3::default()).unwrap()[0].uv.unwrap();
        assert_eq!(uv(&d, 0), [0.0, 0.0, 0.5, 0.5]);
        assert_eq!(uv(&d, 10), [0.5, 0.0, 0.5, 0.5]);
        assert_eq!(uv(&d, 20), [0.0, 0.5, 0.5, 0.5]);
        assert_eq!(uv(&d, 39), [0.5, 0.5, 0.5, 0.5]);
        d.emitters[0].texture_frames = Some(ParticleTextureFrames { columns: 4, rows: 1, count: Some(3), fps: 6.0, random_start: false, blend: false });
        assert_eq!(uv(&d, 25), [0.5, 0.0, 0.25, 1.0], "6 fps after 25 frames is the third cell");
        assert_eq!(uv(&d, 35), [0.0, 0.0, 0.25, 1.0], "three frames loop back to the first");
        d.emitters[0].texture = None;
        assert!(d.validate().unwrap_err().starts_with("PARTICLE_FRAMES_INVALID"));
    }
    #[test]
    fn extensions_are_absent_from_json_until_used() {
        let d = definition();
        let json = serde_json::to_value(&d).unwrap();
        for key in ["drag", "orbit_velocity", "orbit_axis", "size_keys", "color_keys", "size_random", "rotation_random", "angular_velocity_random", "lifetime_random_frames", "align_to_velocity", "texture_frames", "emission_scale", "noise_strength", "noise_frequency", "noise_speed", "erosion_keys", "erosion_softness"] {
            assert!(json["emitters"][0].get(key).is_none(), "{key} is not serialized when off");
        }
        assert!(json.get("loop").is_none(), "loop is not serialized when off");
        let sample = serde_json::to_value(&d.sample(7, 15, Vec3::default()).unwrap()[0]).unwrap();
        for key in ["uv", "uv_next", "frame_blend", "erosion"] {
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
        assert!(ring.iter().all(|p| {
            (p.position.x * p.position.x + p.position.z * p.position.z - 9.0).abs() < 0.00001
        }));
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
        std::sync::Arc::make_mut(&mut world.definitions).insert("trail".into(), d);
        let h = world.play("trail", Vec3::default(), 42, 0, 1.0).unwrap();
        assert!(
            world
                .move_to(
                    &h,
                    Vec3 {
                        x: 5.,
                        y: 0.,
                        z: 0.
                    },
                    1
                )
                .unwrap()
        );
        let samples = world.snapshot(1);
        assert_eq!(samples.len(), 2);
        assert_eq!(samples[0].position.x, 0.);
        assert_eq!(samples[1].position.x, 5.);
        assert!(world.finish(&h, 1));
        assert_eq!(world.stats(1)["reserved_particles"], 2);
        let samples = world.snapshot(5);
        assert_eq!(samples.len(), 2);
        assert!(
            samples
                .iter()
                .all(|p| p.id.ends_with("/0") || p.id.ends_with("/1"))
        );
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
        std::sync::Arc::make_mut(&mut world.definitions).insert("glow".into(), d);
        let h = world.play("glow", Vec3::default(), 42, 0, 1.0).unwrap();
        assert!(world.move_to(&h, Vec3 { x: 5., y: 0., z: 0. }, 1).unwrap());
        let samples = world.snapshot(1);
        assert_eq!(samples.len(), 2);
        assert!(samples.iter().all(|p| p.position.x == 5.), "the frame-0 birth follows the origin too");
        assert!(world.move_to(&h, Vec3 { x: -3., y: 2., z: 0. }, 4).unwrap());
        let samples = world.snapshot(4);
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
        let defs = std::sync::Arc::make_mut(&mut world.definitions);
        defs.insert("dart".into(), d);
        defs.insert("drop".into(), dropping);
        defs.insert("aligned".into(), aligned);
        let quarter = std::f64::consts::FRAC_PI_2;
        let straight = world.play("dart", Vec3::default(), 3, 0, 1.0).unwrap();
        let up = world.play_turned("dart", Vec3::default(), 3, 0, 1.0, quarter).unwrap();
        let fall = world.play_turned("drop", Vec3::default(), 3, 0, 1.0, quarter).unwrap();
        let along = world.play_turned("aligned", Vec3::default(), 3, 0, 1.0, quarter).unwrap();
        let samples = world.snapshot(15);
        let of = |h: &str| samples.iter().find(|p| p.instance == h).unwrap().clone();
        let (a, b, c, d) = (of(&straight), of(&up), of(&fall), of(&along));
        assert!((a.position.x - 1.0).abs() < 1e-3 && a.position.y.abs() < 1e-3, "unturned flies along +x");
        assert!(b.position.x.abs() < 1e-3 && (b.position.y - 1.0).abs() < 1e-3, "a quarter turn flies along +y");
        assert!((b.rotation - quarter).abs() < 1e-3, "the particle turns with the play");
        assert!(c.position.x.abs() < 1e-3 && c.position.y < b.position.y - 0.1, "gravity still pulls down, not sideways");
        assert!((d.rotation - quarter).abs() < 1e-3, "an aligned particle follows its turned flight, not twice");
        assert!(world.play_turned("dart", Vec3::default(), 3, 0, 1.0, f64::NAN).unwrap_err().starts_with("PARTICLE_ROTATION_INVALID"));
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
        std::sync::Arc::make_mut(&mut world.definitions).insert("spark".into(), definition());
        let id = world.play("spark", Vec3::default(), 1, 0, 1.0).unwrap();
        assert!(!world.snapshot(0).is_empty());
        assert!(world.stop(&id));
        assert!(world.snapshot(0).is_empty());
        world.play("spark", Vec3::default(), 1, 0, 1.0).unwrap();
        world.advance(999);
        assert!(world.live.is_empty());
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
        std::sync::Arc::make_mut(&mut world.definitions).insert("puff".into(), d);
        let origin = Vec3 { x: 10.0, y: 0.0, z: 0.0 };
        let a = world.play("puff", origin, 4, 0, 1.0).unwrap();
        let b = world.play("puff", origin, 4, 0, 2.5).unwrap();
        let samples = world.snapshot(30);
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
        assert!(a.iter().zip(&b).all(|(a, b)| (a.position.x - b.position.x).hypot(a.position.y - b.position.y) < 0.1), "the drift is smooth frame to frame");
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
        std::sync::Arc::make_mut(&mut world.definitions).insert("aura".into(), d.clone());
        let h = world.play("aura", Vec3::default(), 1, 0, 1.0).unwrap();
        assert_eq!(world.stats(0)["reserved_particles"], 20);
        world.advance(5000);
        assert_eq!(world.snapshot(5000).len(), 20, "still emitting long after duration_frames");
        assert!(world.finish(&h, 5000));
        world.advance(5030);
        assert!(!world.snapshot(5030).is_empty() && world.snapshot(5030).len() < 20, "finish lets the last ones fade");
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
            e.texture_frames = Some(ParticleTextureFrames { columns: 4, rows: 1, count: None, fps: 0.0, random_start: false, blend: true });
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
