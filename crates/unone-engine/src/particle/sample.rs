//! Pure particle sampling: where every live particle of a play is at a
//! frame, from its seed alone.
use super::*;

/// One play's sampling inputs: its seed, scale, turn, tint, layer and handle.
pub(super) struct Play<'a> {
    seed: u64,
    scale: f64,
    turn: f64,
    turn_cos: f64,
    turn_sin: f64,
    tint: [f64; 3],
    layer: ParticleLayer,
    handle: &'a str,
    /// No 3D camera sees the play.
    flat: bool,
}

impl<'a> Play<'a> {
    pub(super) fn new(d: &ParticleDefinition, seed: u64, play: &ParticlePlay, handle: &'a str, flat: bool) -> Self {
        let &ParticlePlay { scale, rotation, tint } = play;
        Play { seed, scale, turn: rotation, turn_cos: rotation.cos(), turn_sin: rotation.sin(), tint, layer: d.layer, handle, flat }
    }
}

/// The emitters of `d` in the order their particles are listed. An overlay is drawn in that order, so it is the
/// authored one; the world has always listed them by id.
pub(super) fn listed(d: &ParticleDefinition) -> Vec<&ParticleEmitter> {
    let mut emitters = d.emitters.iter().collect::<Vec<_>>();
    if d.layer == ParticleLayer::World {
        emitters.sort_by(|a, b| a.id.cmp(&b.id));
    }
    emitters
}

/// What an emitter's particles share while sampled: its key curves, its
/// orbit axis in the play's turn and whether noise moves them.
struct EmitterKeys {
    size: Vec<(f64, [f64; 1])>,
    color: Vec<(f64, [f64; 4])>,
    erosion: Vec<(f64, [f64; 1])>,
    orbit_axis: Vec3,
    noisy: bool,
}

impl EmitterKeys {
    fn new(e: &ParticleEmitter, play: &Play) -> Self {
        EmitterKeys {
            size: e.size_keys.iter().map(|k| (k.t, [k.size])).collect(),
            color: e.color_keys.iter().map(|k| (k.t, k.color)).collect(),
            erosion: e.erosion_keys.iter().map(|k| (k.t, [k.threshold])).collect(),
            orbit_axis: if is_zero_vector(&e.orbit_axis) {
                Vec3 { x: 0.0, y: 0.0, z: 1.0 }
            } else {
                turn_z(normalize(e.orbit_axis), play.turn_cos, play.turn_sin)
            },
            noisy: !is_zero_vector(&e.noise_strength),
        }
    }
}

/// The flipbook cell to draw and, when the frames blend, the next cell and
/// how far it has faded in.
#[derive(Default)]
struct Cells {
    uv: Option<[f64; 4]>,
    uv_next: Option<[f64; 4]>,
    frame_blend: f64,
}

/// Every particle of `emitters` alive `age` frames into a play that emits for
/// `emission_frames`. `origin_at` gives the play's origin at a frame.
pub(super) fn sample<F>(emitters: &[&ParticleEmitter], play: &Play, age: u64, emission_frames: u64, origin_at: F) -> Vec<ParticleSnapshot>
where
    F: Fn(u64) -> Vec3,
{
    let mut result = Vec::new();
    for e in emitters {
        let keys = EmitterKeys::new(e, play);
        for born in live_births(e, age, emission_frames) {
            let t = (age - born) as f64 / 60.0;
            let origin = origin_at(if e.space == ParticleSpace::Local { age } else { born });
            for j in 0..u64::from(e.count) {
                let index = born * u64::from(e.count) + j;
                result.extend(particle(e, &keys, play, index, age - born, t, origin));
            }
        }
    }
    result
}

/// How many particles `sample` returns for the same play, without placing them.
pub(super) fn live_count(d: &ParticleDefinition, seed: u64, age: u64, emission_frames: u64) -> usize {
    let alive = |e: &ParticleEmitter| {
        let (births, count) = (live_births(e, age, emission_frames), u64::from(e.count));
        if e.lifetime_random_frames == 0 {
            return births.count() * count as usize;
        }
        let survivors =
            |born: u64| (born * count..(born + 1) * count).filter(move |&index| age - born < particle_lifetime(e, seed, index).into());
        births.map(|born| survivors(born).count()).sum()
    };
    d.emitters.iter().map(alive).sum()
}

/// The frames on which `e` emitted particles that can still be alive at
/// `age`: a looping emitter never walks its whole history.
fn live_births(e: &ParticleEmitter, age: u64, emission_frames: u64) -> impl Iterator<Item = u64> {
    let start = u64::from(e.start_delay_frames);
    let interval = u64::from(e.interval_frames.max(1));
    let end = emission_frames.min(age.saturating_add(1));
    let earliest = (age + 1).saturating_sub(u64::from(e.lifetime_frames)).max(start);
    let first = start + earliest.saturating_sub(start).div_ceil(interval) * interval;
    let lifetime = u64::from(e.lifetime_frames);
    (first..end).step_by(interval as usize).filter(move |&born| born <= age && age - born < lifetime)
}

/// Particle `index` of `e`, `elapsed` frames (`t` seconds) after its birth
/// around `origin`, or `None` once its own lifetime is over.
fn particle(
    e: &ParticleEmitter,
    keys: &EmitterKeys,
    play: &Play,
    index: u64,
    elapsed: u64,
    t: f64,
    origin: Vec3,
) -> Option<ParticleSnapshot> {
    let seed = play.seed;
    let lifetime = particle_lifetime(e, seed, index);
    if elapsed >= u64::from(lifetime) {
        return None;
    }
    let normalized = elapsed as f64 / f64::from(lifetime);
    let size_t = eased(e.size_easing, normalized);
    let color_t = eased(e.color_easing, normalized);
    let (relative, travel) = path(e, keys, play, index, t);
    let base_size =
        if keys.size.is_empty() { e.size_start + (e.size_end - e.size_start) * size_t } else { curve(&keys.size, normalized)[0] };
    let size_random = unit(seed, &e.id, index, 12) * 2.0 - 1.0;
    let size = (base_size * (1.0 + size_random * e.size_random)).max(0.0) * play.scale;
    let mut color: [f64; 4] = if keys.color.is_empty() {
        std::array::from_fn(|i| e.color_start[i] + (e.color_end[i] - e.color_start[i]) * color_t)
    } else {
        curve(&keys.color, normalized)
    };
    for (channel, tint) in color.iter_mut().zip(play.tint) {
        *channel *= tint;
    }
    let cells = flipbook(e, seed, index, t, normalized);
    let erosion = (!keys.erosion.is_empty())
        .then(|| [quantize_observation(curve(&keys.erosion, normalized)[0]), quantize_observation(e.erosion_softness)]);
    let scale = play.scale;
    Some(ParticleSnapshot {
        id: format!("{}/{}/{index}", play.handle, e.id),
        instance: play.handle.into(),
        emitter: e.id.clone(),
        position: Vec3 {
            x: quantize_observation(origin.x + relative.x * scale),
            y: quantize_observation(origin.y + relative.y * scale),
            // Without a 3D camera height is only a place among the sprites: a play keeps its own.
            z: quantize_observation(origin.z + if play.flat { 0. } else { relative.z * scale }),
        },
        size: quantize_observation(size),
        color: color.map(|c| quantize_observation(c.clamp(0.0, 1.0))),
        rotation: quantize_observation(rotation(e, play, index, size_t, t, travel)),
        sprite_shape: e.sprite_shape,
        texture: e.texture.clone(),
        uv: cells.uv,
        uv_next: cells.uv_next,
        frame_blend: cells.frame_blend,
        erosion,
        additive: e.additive,
        layer: play.layer,
    })
}

/// The particle's own lifetime in frames: randomness only shortens it, so
/// the instance's maximum stays authored.
fn particle_lifetime(e: &ParticleEmitter, seed: u64, index: u64) -> u32 {
    if e.lifetime_random_frames > 0 {
        e.lifetime_frames
            - (unit(seed, &e.id, index, 15) * f64::from(e.lifetime_random_frames + 1)).floor().min(f64::from(e.lifetime_random_frames))
                as u32
    } else {
        e.lifetime_frames
    }
}

/// Where the particle is from the play's origin, before the play's scale,
/// and its velocity there. Offsets and launch velocity are in the effect's
/// frame and turned with the play; gravity is the world's.
fn path(e: &ParticleEmitter, keys: &EmitterKeys, play: &Play, index: u64, t: f64) -> (Vec3, Vec3) {
    let seed = play.seed;
    let authored = birth(e, seed, index);
    let initial = turn_z(authored, play.turn_cos, play.turn_sin);
    let v = turn_z(velocity(e, seed, index, authored), play.turn_cos, play.turn_sin);
    let (dx, vx) = motion(v.x, e.gravity.x, e.drag, t);
    let (dy, vy) = motion(v.y, e.gravity.y, e.drag, t);
    let (dz, vz) = motion(v.z, e.gravity.z, e.drag, t);
    let mut relative = Vec3 { x: initial.x + dx, y: initial.y + dy, z: initial.z + dz };
    if keys.noisy {
        let drift = turbulence(e, seed, index, initial, t);
        relative = Vec3 { x: relative.x + drift.x, y: relative.y + drift.y, z: relative.z + drift.z };
    }
    let mut travel = Vec3 { x: vx, y: vy, z: vz };
    if e.orbit_velocity != 0.0 {
        // the whole path turns around the origin: velocity gains the tangential term w x r
        let axis = keys.orbit_axis;
        let angle = e.orbit_velocity * t;
        let turned = rotate_around(relative, axis, angle);
        let spin = cross(axis, turned);
        let moved = rotate_around(travel, axis, angle);
        travel =
            Vec3 { x: moved.x + spin.x * e.orbit_velocity, y: moved.y + spin.y * e.orbit_velocity, z: moved.z + spin.z * e.orbit_velocity };
        relative = turned;
    }
    (relative, travel)
}

/// The sprite's rotation: its authored turn and spin over life with their
/// randomness, then along its travel when aligned, or else the play's turn.
fn rotation(e: &ParticleEmitter, play: &Play, index: u64, size_t: f64, t: f64, travel: Vec3) -> f64 {
    let signed = |channel| unit(play.seed, &e.id, index, channel) * 2.0 - 1.0;
    let spin_rate = e.angular_velocity + signed(14) * e.angular_velocity_random;
    let rotation = e.rotation_start + (e.rotation_end - e.rotation_start) * size_t + spin_rate * t + signed(13) * e.rotation_random;
    if e.align_to_velocity && (travel.x != 0.0 || travel.y != 0.0) { rotation + travel.y.atan2(travel.x) } else { rotation + play.turn }
}

/// The flipbook cells at `t` seconds (`normalized` of its life) into the
/// particle's life; none without a texture and frames.
fn flipbook(e: &ParticleEmitter, seed: u64, index: u64, t: f64, normalized: f64) -> Cells {
    let Some(frames) = e.texture_frames.as_ref().filter(|_| e.texture.is_some()) else {
        return Cells::default();
    };
    let count = frames.used();
    let start = if frames.random_start { (unit(seed, &e.id, index, 16) * f64::from(count)).floor() as u32 } else { 0 };
    let progress = if frames.hold {
        0.0
    } else if frames.fps > 0.0 {
        t * frames.fps
    } else {
        normalized * f64::from(count)
    };
    let step = progress.floor() as u32;
    let frame = (start + step) % count;
    let (w, h) = (1.0 / f64::from(frames.columns), 1.0 / f64::from(frames.rows));
    let cell = |frame: u32| {
        let frame = frames.first + frame;
        [
            quantize_observation(f64::from(frame % frames.columns) * w),
            quantize_observation(f64::from(frame / frames.columns) * h),
            quantize_observation(w),
            quantize_observation(h),
        ]
    };
    if !frames.blend {
        return Cells { uv: Some(cell(frame)), ..Cells::default() };
    }
    // Played once over life, the last cell holds; at a rate the cells loop.
    let next_step = if frames.fps > 0.0 { step + 1 } else { (step + 1).min(count - 1) };
    Cells {
        uv: Some(cell(frame)),
        uv_next: Some(cell((start + next_step) % count)),
        frame_blend: quantize_observation(progress - progress.floor()),
    }
}

fn turn_z(v: Vec3, cos: f64, sin: f64) -> Vec3 {
    Vec3 { x: v.x * cos - v.y * sin, y: v.x * sin + v.y * cos, z: v.z }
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
    let mut n = seed ^ index.wrapping_mul(0x9e3779b97f4a7c15) ^ channel.wrapping_mul(0xd6e8feb86659fd93);
    for b in emitter.bytes() {
        n = (n ^ u64::from(b)).wrapping_mul(1099511628211);
    }
    n = (n ^ (n >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    n = (n ^ (n >> 27)).wrapping_mul(0x94d049bb133111eb);
    n ^= n >> 31;
    (n >> 11) as f64 / 9007199254740992.0
}
pub(super) fn vector_length(v: Vec3) -> f64 {
    (v.x * v.x + v.y * v.y + v.z * v.z).sqrt()
}
fn normalize(v: Vec3) -> Vec3 {
    let length = vector_length(v);
    if length <= f64::EPSILON { Vec3::default() } else { Vec3 { x: v.x / length, y: v.y / length, z: v.z / length } }
}
fn cross(a: Vec3, b: Vec3) -> Vec3 {
    Vec3 { x: a.y * b.z - a.z * b.y, y: a.z * b.x - a.x * b.z, z: a.x * b.y - a.y * b.x }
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
    Vec3 { x: radius * angle.cos(), y, z: radius * angle.sin() }
}
fn offset(e: &ParticleEmitter, seed: u64, index: u64) -> Vec3 {
    let random = |channel| unit(seed, &e.id, index, channel) * 2.0 - 1.0;
    match e.emission_shape {
        ParticleEmissionShape::Point => Vec3::default(),
        ParticleEmissionShape::Box => Vec3 { x: random(0) * e.spread.x, y: random(1) * e.spread.y, z: random(2) * e.spread.z },
        ParticleEmissionShape::Sphere => {
            let direction = sphere_direction(seed, &e.id, index, 0);
            let radius = unit(seed, &e.id, index, 2).cbrt() * e.emission_radius;
            Vec3 { x: direction.x * radius, y: direction.y * radius, z: direction.z * radius }
        }
        ParticleEmissionShape::Ring => {
            let angle = unit(seed, &e.id, index, 0) * std::f64::consts::TAU;
            Vec3 { x: angle.cos() * e.emission_radius, y: random(1) * e.spread.y, z: angle.sin() * e.emission_radius }
        }
        ParticleEmissionShape::Circle | ParticleEmissionShape::CircleEdge => {
            let angle = unit(seed, &e.id, index, 0) * std::f64::consts::TAU;
            let radius = if e.emission_shape == ParticleEmissionShape::Circle {
                unit(seed, &e.id, index, 2).sqrt() * e.emission_radius
            } else {
                e.emission_radius
            };
            Vec3 { x: angle.cos() * radius, y: angle.sin() * radius, z: 0.0 }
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
            let direction = if vector_length(offset) > f64::EPSILON { normalize(offset) } else { sphere_direction(seed, &e.id, index, 6) };
            let speed = e.speed_min + (e.speed_max - e.speed_min) * unit(seed, &e.id, index, 9);
            Vec3 { x: direction.x * speed, y: direction.y * speed, z: direction.z * speed }
        }
        ParticleVelocityMode::Cone => cone_velocity(e, seed, index),
    }
}
/// A launch inside the cone around `direction`, at a speed between the
/// emitter's minimum and maximum.
fn cone_velocity(e: &ParticleEmitter, seed: u64, index: u64) -> Vec3 {
    let axis = normalize(e.direction);
    let reference = if axis.y.abs() < 0.999 { Vec3 { x: 0.0, y: 1.0, z: 0.0 } } else { Vec3 { x: 1.0, y: 0.0, z: 0.0 } };
    let tangent = normalize(cross(axis, reference));
    let bitangent = cross(axis, tangent);
    let angle = unit(seed, &e.id, index, 10) * std::f64::consts::TAU;
    let cos_min = e.cone_angle_degrees.to_radians().cos();
    let cos_theta = 1.0 - unit(seed, &e.id, index, 11) * (1.0 - cos_min);
    let sin_theta = (1.0 - cos_theta * cos_theta).max(0.0).sqrt();
    let direction = Vec3 {
        x: axis.x * cos_theta + (tangent.x * angle.cos() + bitangent.x * angle.sin()) * sin_theta,
        y: axis.y * cos_theta + (tangent.y * angle.cos() + bitangent.y * angle.sin()) * sin_theta,
        z: axis.z * cos_theta + (tangent.z * angle.cos() + bitangent.z * angle.sin()) * sin_theta,
    };
    let speed = e.speed_min + (e.speed_max - e.speed_min) * unit(seed, &e.id, index, 9);
    Vec3 { x: direction.x * speed, y: direction.y * speed, z: direction.z * speed }
}
