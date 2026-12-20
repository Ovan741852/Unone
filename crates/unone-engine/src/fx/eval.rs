//! Reads a compiled part at an age: the same arithmetic as the Web player's vertex stage (web/renderer/fx-shader.js),
//! here for `api.fx.sample`, tests and hosts that do not draw on a GPU.
use super::layout::*;
use crate::Vec3;

/// What a channel or point of one instance of a part reads besides the table.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Instance<'a> {
    pub params: &'a [f64],
    pub seed: u32,
    /// The part number its random values are drawn with (`kind * MAX_FX_PARTS + part`; a layer's leader's).
    pub part: u32,
    pub index: u32,
    /// The part's instance count, for spread values.
    pub count: u32,
}

/// The piece's frame: its point, and forward, left and up as world directions.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Frame {
    pub origin: Vec3,
    pub forward: Vec3,
    pub left: Vec3,
    pub up: Vec3,
    /// The project's up, which a branch's frame does not turn.
    pub world_up: Vec3,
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
fn dot(a: Vec3, b: Vec3) -> f64 {
    a.x * b.x + a.y * b.y + a.z * b.z
}
fn cross(a: Vec3, b: Vec3) -> Vec3 {
    Vec3 { x: a.y * b.z - a.z * b.y, y: a.z * b.x - a.x * b.z, z: a.x * b.y - a.y * b.x }
}
fn mix(a: Vec3, b: Vec3, t: f64) -> Vec3 {
    add(a, scale(sub(b, a), t))
}
/// `v` made one long, or `fallback` when it is too short to have a direction.
fn unit(v: Vec3, fallback: Vec3) -> Vec3 {
    let length = dot(v, v).sqrt();
    if length > 1e-6 { scale(v, 1.0 / length) } else { fallback }
}

/// Random salts of a jag's kink k: its swing share, its lift share and its slide.
const SALT_SWING: u32 = 16384;
const SALT_LIFT: u32 = 16448;
const SALT_SLIDE: u32 = 16512;

/// A jag's axes for the line `d`: the swing across it on the ground (the frame's left as it nears vertical) and the
/// lift, which is up for a level line.
pub(crate) fn jag_axes(d: Vec3, frame: &Frame) -> (Vec3, Vec3) {
    let across = add(cross(frame.world_up, d), scale(frame.left, 0.05 * dot(d, d).sqrt()));
    let swing = unit(across, frame.left);
    (swing, unit(cross(d, swing), frame.world_up))
}

impl Frame {
    /// `facing` radians anticlockwise about up, 0 along +x.
    pub fn new(origin: Vec3, facing: f64, z_up: bool) -> Self {
        let (s, c) = facing.sin_cos();
        if z_up {
            let up = Vec3 { x: 0.0, y: 0.0, z: 1.0 };
            Self { origin, forward: Vec3 { x: c, y: s, z: 0.0 }, left: Vec3 { x: -s, y: c, z: 0.0 }, up, world_up: up }
        } else {
            // up × forward, with forward turning from +x toward -z.
            let up = Vec3 { x: 0.0, y: 1.0, z: 0.0 };
            Self { origin, forward: Vec3 { x: c, y: 0.0, z: -s }, left: Vec3 { x: -s, y: 0.0, z: -c }, up, world_up: up }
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
            3 => texel[1] + (texel[2] - texel[1]) * f64::from(instance.index) / f64::from(instance.count.max(1)),
            _ => texel[1],
        }
    }

    /// A scalar channel of the part at `address`, at `age` seconds and `u` along a ribbon (0 head, 1 tail).
    pub fn channel(&self, part: usize, slot: usize, age: f64, u: f64, instance: &Instance) -> f64 {
        self.channel_at(part, slot, age, u, 0, instance)
    }

    /// The same at station `station` of a ribbon or ring, which per-station jitter draws for.
    pub fn channel_at(&self, part: usize, slot: usize, age: f64, u: f64, station: u32, instance: &Instance) -> f64 {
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
            let salt = if mods & MOD_PER_STATION != 0 { salt as u32 + 65536 * (station + 1) } else { salt as u32 };
            v += amount * (2.0 * random(instance.seed, instance.part, instance.index, salt, bucket) - 1.0);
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

    /// The segments of span ribbon `part` between `start` and `to`: `stations - 1`, or by `segment_length`.
    pub fn segments(&self, part: usize, start: Vec3, to: Vec3) -> u32 {
        let most = (self.header(part, 0)[2] as u32).saturating_sub(1).max(1);
        let length = self.header(part, 3)[3];
        if length <= 0.0 {
            return most;
        }
        let least = (self.header(part, 4)[0] as u32).clamp(1, most);
        let d = sub(to, start);
        ((dot(d, d).sqrt() / length).ceil() as u32).clamp(least, most)
    }

    fn bucket(&self, part: usize, age: f64) -> u32 {
        (age.max(0.0) / self.header(part, 1)[2]).floor() as u32
    }

    /// How far along its line station k of n sits, 0 to 1: a jag's kinks slide by `jag.slide`, others are even.
    pub fn place(&self, part: usize, k: u32, n: u32, age: f64, instance: &Instance) -> f64 {
        if k == 0 {
            return 0.0;
        }
        if k >= n {
            return 1.0;
        }
        let slide = if self.header(part, 0)[3] as u32 & FLAG_JAG != 0 { self.header(part, 4)[3] } else { 0.0 };
        let r = random(instance.seed, instance.part, instance.index, SALT_SLIDE + k, self.bucket(part, age));
        (f64::from(k) + (r - 0.5) * slide) / f64::from(n)
    }

    /// Station k of n of a jagged span ribbon on its whole line (a reveal does not move it).
    pub fn kink(&self, part: usize, k: u32, n: u32, age: f64, instance: &Instance, frame: &Frame) -> Vec3 {
        let start = self.path(part, age, instance, frame);
        let to = self.point(part, POINT_SPAN_TO, age, instance, frame);
        if k == 0 {
            return start;
        }
        if k >= n {
            return to;
        }
        let t = self.place(part, k, n, age, instance);
        let d = sub(to, start);
        let (swing, lift_axis) = jag_axes(d, frame);
        let bucket = self.bucket(part, age);
        let share = |row: [f64; 4], first: usize, salt: u32| {
            row[first] + (row[first + 1] - row[first]) * random(instance.seed, instance.part, instance.index, salt + k, bucket)
        };
        let [_, swing_min, swing_max, _] = self.header(part, 4);
        let lift_row = self.header(part, 5);
        let swell = (std::f64::consts::PI * t).sin().max(0.0).powf(lift_row[2]);
        let side = if k % 2 == 1 { 1.0 } else { -1.0 };
        let bend = self.channel_at(part, S_BEND, age, t, k, instance) * swell * share([0.0, swing_min, swing_max, 0.0], 1, SALT_SWING);
        let lift = self.channel_at(part, S_LIFT, age, t, k, instance) * swell * share(lift_row, 0, SALT_LIFT);
        let mut p = add(add(add(start, scale(d, t)), scale(swing, side * bend)), scale(lift_axis, lift));
        let height = dot(p, frame.world_up);
        if height < lift_row[3] {
            p = add(p, scale(frame.world_up, lift_row[3] - height));
        }
        p
    }

    /// The stations a span ribbon is drawn through, when the CPU can place them: with a jag, or with no bend. Stations
    /// past its `reveal` sit on the front.
    pub fn stations(&self, part: usize, age: f64, instance: &Instance, frame: &Frame) -> Option<Vec<Vec3>> {
        let flags = self.header(part, 0)[3] as u32;
        if flags & FLAG_SPAN == 0 {
            return None;
        }
        let jag = flags & FLAG_JAG != 0;
        if !jag && self.texel(part + PART_HEADER + POINTS + S_BEND)[0] >= 0.0 {
            return None;
        }
        let start = self.path(part, age, instance, frame);
        let to = self.point(part, POINT_SPAN_TO, age, instance, frame);
        let n = self.segments(part, start, to);
        let station = |k: u32| if jag { self.kink(part, k, n, age, instance, frame) } else { mix(start, to, f64::from(k) / f64::from(n)) };
        let front = self.channel(part, S_REVEAL, age, 0.0, instance).clamp(0.0, 1.0);
        let places: Vec<f64> = (0..=n).map(|k| self.place(part, k, n, age, instance)).collect();
        let shown = places.iter().rposition(|place| *place <= front).unwrap_or(0) as u32;
        let tip = if shown >= n {
            to
        } else {
            let (a, b) = (places[shown as usize], places[shown as usize + 1]);
            mix(station(shown), station(shown + 1), if b > a { (front - a) / (b - a) } else { 0.0 })
        };
        Some((0..=n).map(|k| if k <= shown { station(k) } else { tip }).collect())
    }

    /// The frame a branch is measured in: at its parent's station, along the parent's line, its left the side that
    /// station swings to and its up the parent's lift axis; and whether the parent's reveal has not reached it yet.
    pub fn branch_frame(&self, part: usize, age: f64, instance: &Instance, frame: &Frame) -> (Frame, bool) {
        let [_, parent, count, _] = self.header(part, 3);
        let parent = parent as usize;
        let count = (count as u32).max(1);
        let line = Instance { part: self.header(parent, 3)[0] as u32, index: instance.index % count, count, ..*instance };
        let start = self.path(parent, age, &line, frame);
        let to = self.point(parent, POINT_SPAN_TO, age, &line, frame);
        let n = self.segments(parent, start, to);
        let k = (self.channel(part, S_AT, age, 0.0, instance).clamp(0.0, 1.0) * f64::from(n)).round() as u32;
        let hidden = self.place(parent, k, n, age, &line) > self.channel(parent, S_REVEAL, age, 0.0, &line).clamp(0.0, 1.0) + 1e-9;
        let d = sub(to, start);
        let (swing, lift) = jag_axes(d, frame);
        let left = if k > 0 && k < n && k.is_multiple_of(2) { scale(swing, -1.0) } else { swing };
        let root = self.kink(parent, k, n, age, &line, frame);
        (Frame { origin: root, forward: unit(d, frame.forward), left, up: lift, world_up: frame.world_up }, hidden)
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
