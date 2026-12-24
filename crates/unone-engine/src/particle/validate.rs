//! Particle definition checks: every emitter and its extensions, and the
//! vectors, rotations and scales a play passes in.
use super::*;

impl ParticleDefinition {
    pub fn validate(&self) -> Result<(), String> {
        if self.version != 1
            || self.duration_frames == 0
            || self.duration_frames > 3600
            || self.emitters.is_empty()
            || self.emitters.len() > 16
        {
            return Err("PARTICLE_DEFINITION_INVALID: version=1, duration 1..3600, emitters 1..16 required".into());
        }
        let mut ids = BTreeSet::new();
        for e in &self.emitters {
            validate_emitter(e, &mut ids)?;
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
}

/// Checks one emitter, whose id must not be in `ids` yet (it is added).
fn validate_emitter<'a>(e: &'a ParticleEmitter, ids: &mut BTreeSet<&'a String>) -> Result<(), String> {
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
    for v in [e.spread, e.velocity_min, e.velocity_max, e.gravity, e.direction] {
        validate_particle_vector(v)?;
    }
    if shape_out_of_range(e) {
        return Err("PARTICLE_DEFINITION_INVALID: invalid shape, direction, velocity, curve endpoints or RGBA".into());
    }
    if let Some(texture) = &e.texture
        && (texture.trim().is_empty() || texture.len() > 512 || texture.chars().any(char::is_control))
    {
        return Err("PARTICLE_TEXTURE_INVALID: texture must be a non-empty asset id of at most 512 characters".into());
    }
    validate_emitter_extensions(e)
}

/// Whether the emitter's shape, direction, velocity, curve endpoints or
/// RGBA are out of range.
fn shape_out_of_range(e: &ParticleEmitter) -> bool {
    let scalar_values = [
        e.emission_radius, e.cone_angle_degrees, e.speed_min, e.speed_max, e.size_start, e.size_end, e.rotation_start, e.rotation_end,
        e.angular_velocity,
    ];
    scalar_values.iter().any(|v| !v.is_finite() || v.abs() > 1.0e9)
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
        || (e.velocity_mode == ParticleVelocityMode::Cone && vector_length(e.direction) <= f64::EPSILON)
        || !e.color_start.iter().chain(&e.color_end).all(|n| n.is_finite() && (0.0..=1.0).contains(n))
}

pub(super) fn validate_particle_vector(value: Vec3) -> Result<(), String> {
    if [value.x, value.y, value.z].iter().all(|n| n.is_finite() && n.abs() <= 1.0e9) {
        Ok(())
    } else {
        Err("PARTICLE_VECTOR_INVALID: finite coordinates within +/- 1e9 required".into())
    }
}

fn validate_rotation(rotation: f64) -> Result<(), String> {
    if rotation.is_finite() && rotation.abs() <= 1000.0 {
        Ok(())
    } else {
        Err("PARTICLE_ROTATION_INVALID: rotation must be finite radians within -1000..1000".into())
    }
}

/// The options of one play: its scale, rotation and tint.
pub(super) fn validate_play(play: &ParticlePlay) -> Result<(), String> {
    validate_scale(play.scale)?;
    validate_rotation(play.rotation)?;
    if play.tint.iter().all(|c| c.is_finite() && (0.0..=1.0).contains(c)) {
        Ok(())
    } else {
        Err("PARTICLE_TINT_INVALID: tint needs r, g and b, each 0..1".into())
    }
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
    validate_curves(e)?;
    if let Some(frames) = &e.texture_frames {
        let cells = frames.columns.saturating_mul(frames.rows);
        if e.texture.is_none()
            || !(1..=64).contains(&frames.columns)
            || !(1..=64).contains(&frames.rows)
            || frames.first >= cells
            || frames.count.is_some_and(|n| n == 0 || n > cells - frames.first)
            || !finite(frames.fps, 240.0)
            || frames.fps < 0.0
        {
            return Err(
                "PARTICLE_FRAMES_INVALID: texture_frames needs a texture, 1-64 columns and rows, first and count within the cells and fps 0..240"
                    .into(),
            );
        }
        if frames.hold && (frames.fps != 0.0 || frames.blend) {
            return Err("PARTICLE_FRAMES_INVALID: hold keeps one cell for the whole life; drop fps and blend, or hold".into());
        }
    }
    Ok(())
}

/// The size, colour and erosion keys: 2-8 keys each (or none), with t
/// increasing in 0..1 and values in range.
fn validate_curves(e: &ParticleEmitter) -> Result<(), String> {
    let keys = |ts: &mut dyn Iterator<Item = f64>, n: usize| {
        let ts: Vec<f64> = ts.collect();
        n == 0
            || ((2..=8).contains(&n) && ts.iter().all(|t| t.is_finite() && (0.0..=1.0).contains(t)) && ts.windows(2).all(|w| w[0] < w[1]))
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
    Ok(())
}
