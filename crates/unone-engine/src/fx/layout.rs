//! The numbers both readers of a compiled kind agree on: the CPU evaluator here and the Web player's vertex stage
//! (web/renderer/fx-shader.js). A change to anything here changes `FX_LAYOUT`, which both sides check.
//!
//! The table starts with its directory: [FX_LAYOUT, parts, kinds, 0], then per part in kind order
//! [address, kind, place in its kind, 0].
//!
//! A part's block, at its address in float4 texels:
//!   +0 shape, count, segments or stations, flags
//!   +1 plane, ripple_count, bend_every, uv tile (0: stretch)
//!   +2 path, path ease, sheet columns, sheet rows
//!   +3 random part, branch parent's address (-1: none), parent's count, segment_length (0: none)
//!   +4 min_segments, jag swing min, swing max, slide
//!   +5 jag lift min, lift max, swell, floor (NO_FLOOR: none)
//!   +3 .. +3+POINTS        one header per point: mode, parameter offset, 0, 0
//!   +3+POINTS .. +SLOTS    one entry per scalar channel: block address or -1, default, 0, 0
//! A channel's block:
//!   +0 form, key count, loop seconds (0: none), modifier bits
//!   then [wave: amount, period, phase, 0] [jitter: amount, every, salt, 0] [over_length: n, then n of u, multiplier]
//!   then for a value or speed one value texel, for keys per key (age, ease, 0, 0) and a value texel.
//! A value texel: kind, a, b, salt. Constant: a. Parameter: the piece's parameter float at offset a. Random: from a to
//! b, drawn from the piece's seed, the part, the instance and the salt. Spread: from a toward b by instance / count.
//! The random part is the part's own number, or its leader's for a layer, so a layer draws what its leader draws.
pub const FX_LAYOUT: u32 = 2;

pub const MAX_FX_KINDS: usize = 256;
pub const MAX_FX_PARTS: usize = 8;
pub const MAX_FX_COUNT: u32 = 256;
pub const MAX_FX_ALIVE: u32 = 4096;
pub const MAX_FX_PARAM_FLOATS: usize = 32;
pub const MAX_FX_KEYS: usize = 16;
pub const MAX_FX_CLOCKS: usize = 16;
pub const MAX_FX_SEGMENTS: u32 = 128;
pub const MAX_FX_STATIONS: u32 = 64;
/// Places a moved piece keeps for its trails.
pub const FX_RECORD: usize = 64;

pub const SHAPE_QUAD: f64 = 0.0;
pub const SHAPE_RING: f64 = 1.0;
pub const SHAPE_DISC: f64 = 2.0;
pub const SHAPE_RIBBON: f64 = 3.0;

pub const PLANE_GROUND: f64 = 0.0;
pub const PLANE_UPRIGHT: f64 = 1.0;
pub const PLANE_CAMERA: f64 = 2.0;

pub const PATH_STILL: f64 = 0.0;
pub const PATH_LINE: f64 = 1.0;
pub const PATH_THROW: f64 = 2.0;
pub const PATH_BEZIER: f64 = 3.0;
pub const PATH_CIRCLE: f64 = 4.0;
pub const PATH_FALL: f64 = 5.0;

pub const FLAG_WORLD: u32 = 1;
pub const FLAG_ALIGN_PATH: u32 = 2;
pub const FLAG_SWEEP_MIDDLE: u32 = 4;
pub const FLAG_ANCHOR_BOTTOM: u32 = 8;
pub const FLAG_SPAN: u32 = 16;
pub const FLAG_JAG: u32 = 32;
pub const FLAG_BRANCH: u32 = 64;
/// No floor under a jag's kinks.
pub const NO_FLOOR: f64 = -1.0e30;

pub const FORM_VALUE: f64 = 0.0;
pub const FORM_KEYS: f64 = 1.0;
pub const FORM_SPEED: f64 = 2.0;

pub const MOD_WAVE: u32 = 1;
pub const MOD_JITTER: u32 = 2;
pub const MOD_OVER_LENGTH: u32 = 4;
pub const MOD_PER_STATION: u32 = 8;

pub const VALUE_CONST: f64 = 0.0;
pub const VALUE_PARAM: f64 = 1.0;
pub const VALUE_RANDOM: f64 = 2.0;
pub const VALUE_SPREAD: f64 = 3.0;

pub const POINT_ZERO: f64 = 0.0;
pub const POINT_CARTESIAN: f64 = 1.0;
pub const POINT_POLAR: f64 = 2.0;
pub const POINT_PARAM: f64 = 3.0;
/// The circle path's centre when none is given: the part's start.
pub const POINT_START: f64 = 4.0;

pub const POINT_OFFSET: usize = 0;
pub const POINT_TO: usize = 1;
pub const POINT_C1: usize = 2;
pub const POINT_C2: usize = 3;
pub const POINT_CENTER: usize = 4;
pub const POINT_VELOCITY: usize = 5;
pub const POINT_SPAN_TO: usize = 6;
pub const POINTS: usize = 7;

pub const S_ALPHA: usize = 0;
pub const S_COLOR: usize = 1;
pub const S_UV: usize = 4;
pub const S_FRAME: usize = 6;
pub const S_WIDTH: usize = 7;
pub const S_HEIGHT: usize = 8;
pub const S_SPIN: usize = 9;
pub const S_TILT: usize = 10;
pub const S_ROLL: usize = 11;
pub const S_RADIUS: usize = 12;
pub const S_START: usize = 13;
pub const S_SWEEP: usize = 14;
pub const S_RIPPLE: usize = 15;
pub const S_LENGTH: usize = 16;
pub const S_BEND: usize = 17;
pub const S_ARRIVE: usize = 18;
pub const S_PATH_HEIGHT: usize = 19;
pub const S_PATH_RADIUS: usize = 20;
pub const S_PATH_ANGLE: usize = 21;
pub const S_GRAVITY: usize = 22;
pub const S_DRAG: usize = 23;
pub const S_LIFT: usize = 24;
pub const S_REVEAL: usize = 25;
/// A branch's place along its parent, 0 to 1.
pub const S_AT: usize = 26;
/// Three slots per point, in point order: forward, left, up (or angle, distance, up).
pub const P_FIRST: usize = 27;
pub const SLOTS: usize = P_FIRST + 3 * POINTS;
pub const PART_HEADER: usize = 6;

/// What a channel is when the part does not give it.
pub const SLOT_DEFAULTS: [f64; SLOTS] = {
    let mut d = [0.0; SLOTS];
    d[S_ALPHA] = 1.0;
    d[S_COLOR] = 1.0;
    d[S_COLOR + 1] = 1.0;
    d[S_COLOR + 2] = 1.0;
    d[S_WIDTH] = 1.0;
    d[S_HEIGHT] = 1.0;
    d[S_RADIUS] = 1.0;
    d[S_SWEEP] = std::f64::consts::TAU;
    d[S_LENGTH] = 0.2;
    d[S_ARRIVE] = 1.0;
    d[S_PATH_HEIGHT] = 1.0;
    d[S_PATH_RADIUS] = 1.0;
    d[S_GRAVITY] = 9.8;
    d[S_REVEAL] = 1.0;
    d
};

/// A piece's row in the table the player draws from, in float4 texels.
///   0 born (hi, lo), life (-1: held), seed (0 .. 2^24)
///   1 age `finish` was called at (-1: not yet), 0, fade in, fade out
///   2 point xyz, facing
///   3 point xyz and facing at birth
///   4 clock, kind, record row (-1: none), record length
///   5 .. 12 parameters, 32 floats
pub const ROW_TEXELS: usize = 13;
pub const ROW_FLOATS: usize = ROW_TEXELS * 4;

/// The 24-bit seed a piece's random values are drawn from, kept exact in a float.
pub fn seed24(seed: u64) -> u32 {
    (seed & 0xff_ffff) as u32
}

fn mix(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^ (x >> 16)
}

/// A number from 0 to 1, the same in GLSL (`fxRandom`).
pub fn random(seed: u32, part: u32, index: u32, salt: u32, bucket: u32) -> f64 {
    let x = mix(seed ^ mix(part.wrapping_mul(0x9e37_79b9).wrapping_add(index)) ^ mix(salt.wrapping_add(bucket.wrapping_mul(0x85eb_ca6b))));
    f64::from(x >> 8) / 16_777_216.0
}

/// The engine's eases, the same formulas as in GLSL (`fxEase`).
pub fn ease(kind: u32, t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    match kind {
        1 => t * t * (3.0 - 2.0 * t),
        2 => t * t * t,
        3 => 1.0 - (1.0 - t).powi(3),
        4 => {
            let u = t - 1.0;
            1.0 + 2.70158 * u * u * u + 1.70158 * u * u
        }
        5 => (std::f64::consts::PI * t).sin().max(0.0),
        6 => {
            if t >= 1.0 {
                1.0
            } else {
                0.0
            }
        }
        _ => t,
    }
}

/// A float as two floats whose sum is it, so the GPU subtracts long times without losing the fraction.
pub fn split(value: f64) -> (f32, f32) {
    let hi = value as f32;
    (hi, (value - f64::from(hi)) as f32)
}
