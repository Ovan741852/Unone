//! Reads a compiled part at an age: the same arithmetic as the Web player's vertex stage (web/renderer/fx-shader.js),
//! here for `api.fx.sample`, tests and hosts that do not draw on a GPU.
use super::layout::*;
use crate::Vec3;

/// What a channel or point of one instance of a part reads besides the table.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Instance<'a> {
    pub params: &'a [f64],
    pub seed: u32,
    /// The part's number among all kinds' parts (`kind * MAX_FX_PARTS + part`).
    pub part: u32,
    pub index: u32,
}

/// The piece's frame: its point, and forward, left and up as world directions.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Frame {
    pub origin: Vec3,
    pub forward: Vec3,
    pub left: Vec3,
    pub up: Vec3,
}

pub(crate) fn add(a: Vec3, b: Vec3) -> Vec3 {
    Vec3 { x: a.x + b.x, y: a.y + b.y, z: a.z + b.z }
}
pub(crate) fn sub(a: Vec3, b: Vec3) -> Vec3 {
    Vec3 { x: a.x - b.x, y: a.y - b.y, z: a.z - b.z }
}
pub(crate) fn scale(a: Vec3, k: f64) -> Vec3 {
    Vec3 { x: a.x * k, y: a.y * k, z: a.z * k }
}

impl Frame {
    /// `facing` radians anticlockwise about up, 0 along +x.
    pub fn new(origin: Vec3, facing: f64, z_up: bool) -> Self {
        let (s, c) = facing.sin_cos();
        if z_up {
            Self { origin, forward: Vec3 { x: c, y: s, z: 0.0 }, left: Vec3 { x: -s, y: c, z: 0.0 }, up: Vec3 { x: 0.0, y: 0.0, z: 1.0 } }
        } else {
            // up × forward, with forward turning from +x toward -z.
            Self { origin, forward: Vec3 { x: c, y: 0.0, z: -s }, left: Vec3 { x: -s, y: 0.0, z: -c }, up: Vec3 { x: 0.0, y: 1.0, z: 0.0 } }
        }
    }
    pub fn direction(&self, forward: f64, left: f64, up: f64) -> Vec3 {
        add(add(scale(self.forward, forward), scale(self.left, left)), scale(self.up, up))
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Table<'a>(pub &'a [[f32; 4]]);

impl Table<'_> {
    fn texel(&self, address: usize) -> [f64; 4] {
        self.0.get(address).map_or([0.0; 4], |t| t.map(f64::from))
    }

    fn value(&self, texel: [f64; 4], instance: &Instance) -> f64 {
        match texel[0] as u32 {
            1 => instance.params.get(texel[1] as usize).copied().unwrap_or(0.0),
            2 => texel[1] + (texel[2] - texel[1]) * random(instance.seed, instance.part, instance.index, texel[3] as u32, 0),
            _ => texel[1],
        }
    }

    /// A scalar channel of the part at `address`, at `age` seconds and `u` along a ribbon (0 head, 1 tail).
    pub fn channel(&self, part: usize, slot: usize, age: f64, u: f64, instance: &Instance) -> f64 {
        let entry = self.texel(part + PART_HEADER + POINTS + slot);
        if entry[0] < 0.0 {
            return entry[1];
        }
        let block = entry[0] as usize;
        let [form, keys, looped, mods] = self.texel(block);
        let mods = mods as u32;
        let mut at = block + 1;
        let wave = (mods & MOD_WAVE != 0).then(|| {
            at += 1;
            self.texel(at - 1)
        });
        let jitter = (mods & MOD_JITTER != 0).then(|| {
            at += 1;
            self.texel(at - 1)
        });
        let over = (mods & MOD_OVER_LENGTH != 0).then(|| {
            let n = self.texel(at)[0] as usize;
            let first = at + 1;
            at += 1 + n;
            (first, n)
        });
        let mut v = if form == FORM_KEYS {
            let a = if looped > 0.0 { age.rem_euclid(looped) } else { age };
            let count = keys as usize;
            let mut previous = (self.texel(at)[0], self.value(self.texel(at + 1), instance));
            let mut v = previous.1;
            for k in 1..count {
                let key = self.texel(at + 2 * k);
                let value = self.value(self.texel(at + 2 * k + 1), instance);
                if a <= key[0] {
                    let span = key[0] - previous.0;
                    let t = if span > 0.0 { (a - previous.0) / span } else { 1.0 };
                    v = previous.1 + (value - previous.1) * ease(key[1] as u32, t);
                    break;
                }
                v = value;
                previous = (key[0], value);
            }
            v
        } else if form == FORM_SPEED {
            self.value(self.texel(at), instance) * age
        } else {
            self.value(self.texel(at), instance)
        };
        if let Some([amount, period, phase, _]) = wave {
            v += amount * (std::f64::consts::TAU * age / period + phase).sin();
        }
        if let Some([amount, every, salt, _]) = jitter {
            let bucket = (age / every).floor().max(0.0) as u32;
            v += amount * (2.0 * random(instance.seed, instance.part, instance.index, salt as u32, bucket) - 1.0);
        }
        if let Some((first, n)) = over {
            v *= self.along(first, n, u);
        }
        v
    }

    fn along(&self, first: usize, n: usize, u: f64) -> f64 {
        let mut previous = self.texel(first);
        if u <= previous[0] {
            return previous[1];
        }
        for k in 1..n {
            let point = self.texel(first + k);
            if u <= point[0] {
                let span = point[0] - previous[0];
                let t = if span > 0.0 { (u - previous[0]) / span } else { 1.0 };
                return previous[1] + (point[1] - previous[1]) * t;
            }
            previous = point;
        }
        previous[1]
    }

    pub fn header(&self, part: usize, row: usize) -> [f64; 4] {
        self.texel(part + row)
    }

    fn point_mode(&self, part: usize, point: usize) -> [f64; 4] {
        self.texel(part + PART_HEADER + point)
    }

    /// A point's three numbers in the piece's frame, or a world position for a parameter point.
    fn point_raw(&self, part: usize, point: usize, age: f64, instance: &Instance) -> (f64, Vec3) {
        let mode = self.point_mode(part, point);
        let slot = P_FIRST + point * 3;
        let c = |k: usize| self.channel(part, slot + k, age, 0.0, instance);
        match mode[0] {
            m if m == POINT_CARTESIAN => (m, Vec3 { x: c(0), y: c(1), z: c(2) }),
            m if m == POINT_POLAR => {
                let (angle, distance) = (c(0), c(1));
                (m, Vec3 { x: distance * angle.cos(), y: distance * angle.sin(), z: c(2) })
            }
            m if m == POINT_PARAM => {
                let at = mode[1] as usize;
                let p = |k: usize| instance.params.get(at + k).copied().unwrap_or(0.0);
                (m, Vec3 { x: p(0), y: p(1), z: p(2) })
            }
            m => (m, Vec3::default()),
        }
    }

    /// A point in world space.
    pub fn point(&self, part: usize, point: usize, age: f64, instance: &Instance, frame: &Frame) -> Vec3 {
        let (mode, raw) = self.point_raw(part, point, age, instance);
        if mode == POINT_PARAM { raw } else { add(frame.origin, frame.direction(raw.x, raw.y, raw.z)) }
    }

    fn vector(&self, part: usize, point: usize, age: f64, instance: &Instance, frame: &Frame) -> Vec3 {
        let (mode, raw) = self.point_raw(part, point, age, instance);
        if mode == POINT_PARAM { raw } else { frame.direction(raw.x, raw.y, raw.z) }
    }

    /// Where the part's point is at `age`, in world space.
    pub fn path(&self, part: usize, age: f64, instance: &Instance, frame: &Frame) -> Vec3 {
        let [path, path_ease, _, _] = self.header(part, 2);
        let start = self.point(part, POINT_OFFSET, age, instance, frame);
        let c = |slot: usize| self.channel(part, slot, age, 0.0, instance);
        let progress = |arrive: f64| if arrive > 0.0 { (age / arrive).clamp(0.0, 1.0) } else { 1.0 };
        if path == PATH_LINE {
            let to = self.point(part, POINT_TO, age, instance, frame);
            return add(start, scale(sub(to, start), ease(path_ease as u32, progress(c(S_ARRIVE)))));
        }
        if path == PATH_THROW {
            let to = self.point(part, POINT_TO, age, instance, frame);
            let k = progress(c(S_ARRIVE));
            return add(add(start, scale(sub(to, start), k)), scale(frame.up, c(S_PATH_HEIGHT) * 4.0 * k * (1.0 - k)));
        }
        if path == PATH_BEZIER {
            let (c1, c2, to) = (
                self.point(part, POINT_C1, age, instance, frame),
                self.point(part, POINT_C2, age, instance, frame),
                self.point(part, POINT_TO, age, instance, frame),
            );
            let t = ease(path_ease as u32, progress(c(S_ARRIVE)));
            let s = 1.0 - t;
            return add(add(scale(start, s * s * s), scale(c1, 3.0 * s * s * t)), add(scale(c2, 3.0 * s * t * t), scale(to, t * t * t)));
        }
        if path == PATH_CIRCLE {
            let center = if self.point_mode(part, POINT_CENTER)[0] == POINT_START {
                start
            } else {
                self.point(part, POINT_CENTER, age, instance, frame)
            };
            let (radius, angle) = (c(S_PATH_RADIUS), c(S_PATH_ANGLE));
            return add(center, frame.direction(radius * angle.cos(), radius * angle.sin(), 0.0));
        }
        if path == PATH_FALL {
            let velocity = self.vector(part, POINT_VELOCITY, age, instance, frame);
            let (gravity, drag) = (c(S_GRAVITY), c(S_DRAG));
            let (moved, fallen) = if drag > 1e-6 {
                let decay = 1.0 - (-drag * age).exp();
                (decay / drag, gravity * (age / drag - decay / (drag * drag)))
            } else {
                (age, 0.5 * gravity * age * age)
            };
            return sub(add(start, scale(velocity, moved)), scale(frame.up, fallen));
        }
        start
    }
}

/// When a piece's death fade starts and ends, in seconds of age; `None` while it has no end yet.
pub(crate) fn death(life: Option<f64>, finished: Option<f64>, fade_out: f64) -> Option<(f64, f64)> {
    match (life, finished) {
        (Some(life), Some(at)) if at < life - fade_out => Some((at, (at + fade_out).min(life))),
        (Some(life), _) => Some(((life - fade_out).max(0.0), life)),
        (None, Some(at)) => Some((at, at + fade_out)),
        (None, None) => None,
    }
}

/// The birth and death fade at `age`; 0 once the piece has ended.
pub(crate) fn fade(age: f64, fade_in: f64, death: Option<(f64, f64)>) -> f64 {
    // A clock set back before a piece's birth hides it.
    if age < 0.0 {
        return 0.0;
    }
    let smooth = |t: f64| ease(1, t);
    let born = if fade_in > 0.0 { smooth(age / fade_in) } else { 1.0 };
    let dying = match death {
        None => 1.0,
        Some((_, end)) if age >= end => 0.0,
        Some((start, end)) if end > start => 1.0 - smooth((age - start) / (end - start)),
        Some((start, _)) if age >= start => 0.0,
        Some(_) => 1.0,
    };
    born * dying
}
