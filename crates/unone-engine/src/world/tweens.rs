//! Live tweens and the clocks they run on.
use super::{Entities, EntityState, ShaderMaterials};
use crate::{
    fx::FxWorld,
    scene::RigidBodyType,
    shader::ShaderUniform,
    tween::{Channel, Goal, Key, Looped, MAX_TWEENS, Spec, Track, TweenObservation, invalid, number, seconds},
    values::quantize_observation,
};
use std::collections::BTreeMap;

/// The rest of the world a tween reads and moves, lent for one call.
pub(super) struct Stage<'a> {
    pub frame: u64,
    pub fx: &'a FxWorld,
    pub entities: &'a mut Entities,
    pub shaders: &'a mut ShaderMaterials,
    #[cfg(feature = "physics3d")]
    pub physics: Option<&'a crate::rigid3d::PhysicsWorld3D>,
}

impl Stage<'_> {
    /// Whether the 3D solver decides where this entity stands.
    fn solves(&self, id: &str) -> bool {
        #[cfg(feature = "physics3d")]
        return self.physics.is_some_and(|physics| physics.contains(id));
        #[cfg(not(feature = "physics3d"))]
        {
            let _ = id;
            false
        }
    }

    /// The numbers `channel` means on entity `id`, each with its track.
    fn drive(&mut self, id: &str, channel: &str, track: &Track, out: &mut Vec<(Target, Track)>) -> Result<(), String> {
        let solved = self.solves(id);
        let entity = self.entities.get_mut(id).ok_or_else(|| format!("TWEEN_TARGET_UNKNOWN: entity \"{id}\" does not exist"))?;
        let falls = entity.rigidbody.as_ref().is_some_and(|body| body.body_type == RigidBodyType::Dynamic);
        for channel in Channel::named(channel, entity.transform3d.is_some()).map_err(|error| invalid(format!("entities.{id}: {error}")))? {
            if (solved && *channel != Channel::Opacity) || (falls && matches!(channel, Channel::X | Channel::Y)) {
                return Err(format!(
                    "TWEEN_PHYSICS: physics moves \"{id}\", so a tween cannot drive its {}; use the physics API, or tween a picture that follows it",
                    channel.name()
                ));
            }
            let now = read(*channel, entity).ok_or_else(|| invalid(format!("entities.{id}: it has no sprite, so no opacity")))?;
            out.push((Target::Entity(id.to_string(), *channel), track.clone().starting_from(now)));
        }
        Ok(())
    }
}

/// Values, driven numbers and marks one tween may have in all.
const MAX_TWEEN_PARTS: usize = 256;
const MAX_CLOCKS: usize = 16;
const ENGINE: &str = "engine";
/// Clocks add up frames of 1/60, so a moment counts as reached this much early.
const EPSILON: f64 = 1.0e-6;

#[derive(Debug, Clone, PartialEq)]
enum Target {
    Entity(String, Channel),
    Uniform(String, String),
}

impl Target {
    fn shown(&self) -> String {
        match self {
            Self::Entity(id, channel) => format!("{id}.{}", channel.name()),
            Self::Uniform(material, uniform) => format!("{material}.{uniform}"),
        }
    }
}

#[derive(Debug, Clone)]
struct Tween {
    clock: String,
    /// Its clock's time at second 0.
    born: f64,
    length: f64,
    looped: Option<Looped>,
    forget: bool,
    values: BTreeMap<String, Track>,
    driven: Vec<(Target, Track)>,
    marks: BTreeMap<String, f64>,
    /// The marks this frame passed.
    passed: Vec<String>,
    /// Seconds since second 0, loops included; -1 before its first frame, so a mark at 0 passes.
    reached: f64,
    done: bool,
    started_frame: u64,
    serial: u64,
}

impl Tween {
    /// Where on its tracks it is.
    fn place(&self) -> f64 {
        let elapsed = self.reached.max(0.0);
        match self.looped {
            None => elapsed.min(self.length),
            Some(Looped::Repeat) => elapsed - (elapsed / self.length).floor() * self.length,
            Some(Looped::Mirror) => {
                let both = 2.0 * self.length;
                let turn = elapsed - (elapsed / both).floor() * both;
                if turn > self.length { both - turn } else { turn }
            }
        }
    }

    /// The marks after `from` seconds, up to and at `to`.
    fn marks_between(&self, from: f64, to: f64) -> Vec<String> {
        let to = to + EPSILON;
        let from = from + EPSILON;
        // Whether a moment that comes back every `period` last came in between.
        let came = |at: f64, period: f64| {
            let turns = ((to - at) / period).floor();
            turns >= 0.0 && at + turns * period > from
        };
        let hit = |at: f64| match self.looped {
            None => at > from && at <= to,
            Some(Looped::Repeat) => came(at, self.length),
            Some(Looped::Mirror) => came(at, 2.0 * self.length) || came(2.0 * self.length - at, 2.0 * self.length),
        };
        self.marks.iter().filter(|(_, at)| hit(**at)).map(|(name, _)| name.clone()).collect()
    }

    /// Nothing is left of it for the game to read or the engine to move.
    fn spent(&self) -> bool {
        (self.done && (self.forget || self.values.is_empty()))
            || (self.values.is_empty() && self.driven.is_empty() && self.marks.is_empty())
    }
}

#[derive(Debug, Clone, Copy)]
struct Clock {
    time: f64,
    rate: f64,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Tweens {
    tweens: BTreeMap<String, Tween>,
    /// Clocks `api.tween.clock` made; the engine's and those of the scene's effects live elsewhere.
    clocks: BTreeMap<String, Clock>,
    serial: u64,
    started: u64,
    ended: u64,
    /// Numbers a newer tween took over.
    taken: u64,
    /// Numbers whose entity or uniform went away first.
    lost: u64,
    /// Ended tweens forgotten to make room.
    dropped: u64,
    warnings: Vec<String>,
}

/// `names` for an error: the first few, and how many more.
fn listed<'a>(names: impl ExactSizeIterator<Item = &'a String>) -> String {
    let count = names.len();
    if count == 0 {
        return "none".into();
    }
    let shown: Vec<&str> = names.take(12).map(String::as_str).collect();
    if count > shown.len() { format!("{} and {} more", shown.join(", "), count - shown.len()) } else { shown.join(", ") }
}

fn check_name(name: &str, what: &str) -> Result<(), String> {
    if name.is_empty() || name.len() > 128 { Err(invalid(format!("{what} is 1 to 128 bytes, not \"{name}\""))) } else { Ok(()) }
}

/// Checks every track and mark of a tween: how long it lasts, and the numbers it drives with their tracks.
fn prepare(name: &str, spec: &mut Spec, stage: &mut Stage<'_>) -> Result<(f64, Vec<(Target, Track)>), String> {
    let mut length: f64 = 0.0;
    for (value, track) in &spec.values {
        track.check(&format!("values.{value}"))?;
        length = length.max(track.end());
    }
    let mut driven = Vec::new();
    for (id, channels) in &spec.entities {
        for (channel, track) in channels {
            track.check(&format!("entities.{id}.{channel}"))?;
            length = length.max(track.end());
            stage.drive(id, channel, track, &mut driven)?;
        }
    }
    for (material, uniforms) in std::mem::take(&mut spec.uniforms) {
        let declared = stage.shaders.get(&material);
        let declared = declared.ok_or_else(|| format!("TWEEN_TARGET_UNKNOWN: shader material \"{material}\" does not exist"))?;
        for (uniform, track) in uniforms {
            track.check(&format!("uniforms.{material}.{uniform}"))?;
            length = length.max(track.end());
            let Some(ShaderUniform::Float(now)) = declared.uniforms.get(&uniform) else {
                return Err(format!("TWEEN_TARGET_UNKNOWN: \"{material}\" declares no uniform \"{uniform}\" that is one number"));
            };
            driven.push((Target::Uniform(material.clone(), uniform), track.starting_from(*now)));
        }
    }
    for (mark, at) in &spec.marks {
        length = length.max(seconds(*at, &format!("marks.{mark}"))?);
    }
    let parts = spec.values.len() + spec.marks.len() + driven.len();
    if parts == 0 || parts > MAX_TWEEN_PARTS {
        return Err(invalid(format!("\"{name}\" has {parts} values, driven numbers and marks; a tween has 1 to {MAX_TWEEN_PARTS}")));
    }
    for (at, (target, _)) in driven.iter().enumerate() {
        if driven[..at].iter().any(|(other, _)| other == target) {
            return Err(invalid(format!("\"{name}\" drives {} twice; \"scale\" is every axis", target.shown())));
        }
    }
    if spec.looped.is_some() && length <= 0.0 {
        return Err(invalid("a loop needs a key or a mark after second 0"));
    }
    Ok((length, driven))
}

impl Tweens {
    /// Value `track` of tween `name` now; `fallback` when no such tween is kept.
    pub fn value(&self, name: &str, track: &str, fallback: Option<f64>) -> Result<f64, String> {
        let Some(tween) = self.tweens.get(name) else {
            return fallback.ok_or_else(|| {
                format!(
                    "TWEEN_UNKNOWN: no tween \"{name}\" is kept (never played, stopped, or forgotten at its end); there is: {}. Give a third argument to read when it is not there",
                    listed(self.tweens.keys())
                )
            });
        };
        let track = tween
            .values
            .get(track)
            .ok_or_else(|| format!("TWEEN_VALUE_UNKNOWN: \"{name}\" has no value \"{track}\"; it has: {}", listed(tween.values.keys())))?;
        Ok(track.at(tween.place()))
    }

    /// Every value of tween `name` now; `None` when no such tween is kept.
    pub fn values(&self, name: &str) -> Option<Vec<(String, f64)>> {
        self.tweens.get(name).map(|tween| {
            let place = tween.place();
            tween.values.iter().map(|(track, keys)| (track.clone(), keys.at(place))).collect()
        })
    }

    pub fn passed(&self, name: &str, mark: &str) -> Result<bool, String> {
        let Some(tween) = self.tweens.get(name) else { return Ok(false) };
        if !tween.marks.contains_key(mark) {
            return Err(format!("TWEEN_MARK_UNKNOWN: \"{name}\" has no mark \"{mark}\"; it has: {}", listed(tween.marks.keys())));
        }
        Ok(tween.passed.iter().any(|passed| passed == mark))
    }

    pub fn is_playing(&self, name: &str) -> bool {
        self.tweens.get(name).is_some_and(|tween| !tween.done)
    }

    /// Seconds since second 0, loops included.
    pub fn time(&self, name: &str) -> Option<f64> {
        self.tweens.get(name).map(|tween| tween.reached.max(0.0))
    }

    /// Forgets a tween; what it drove stays where it is.
    pub fn stop(&mut self, name: &str) -> bool {
        self.tweens.remove(name).is_some()
    }

    fn playing(&self) -> usize {
        self.tweens.values().filter(|tween| !tween.done).count()
    }

    pub fn take_warnings(&mut self) -> Vec<String> {
        std::mem::take(&mut self.warnings)
    }

    pub fn stats(&self) -> serde_json::Value {
        let playing = self.playing();
        let driving: usize = self.tweens.values().filter(|tween| !tween.done).map(|tween| tween.driven.len()).sum();
        serde_json::json!({
            "playing": playing, "held": self.tweens.len() - playing, "max": MAX_TWEENS, "driving": driving, "started": self.started,
            "ended": self.ended, "taken": self.taken, "lost": self.lost, "dropped": self.dropped,
        })
    }

    pub fn list(&self) -> serde_json::Value {
        let row = |(name, tween): (&String, &Tween)| {
            serde_json::json!({
                "name": name, "clock": tween.clock, "time": tween.reached.max(0.0), "length": tween.length, "playing": !tween.done,
                "looped": tween.looped.is_some(), "started_frame": tween.started_frame,
                "values": tween.values.keys().collect::<Vec<_>>(),
                "drives": tween.driven.iter().map(|(target, _)| target.shown()).collect::<Vec<_>>(),
            })
        };
        serde_json::Value::Array(self.tweens.iter().map(row).collect())
    }

    pub fn observation(&self) -> Option<TweenObservation> {
        if self.tweens.is_empty() {
            return None;
        }
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        let mut feed = |bytes: &[u8]| {
            for byte in bytes {
                hash ^= u64::from(*byte);
                hash = hash.wrapping_mul(0x0100_0000_01b3);
            }
        };
        for (name, tween) in &self.tweens {
            feed(name.as_bytes());
            feed(&quantize_observation(tween.reached).to_bits().to_le_bytes());
            feed(&[u8::from(tween.done)]);
        }
        let playing = self.playing();
        Some(TweenObservation { playing, held: self.tweens.len() - playing, state: format!("{hash:016x}") })
    }

    /// Makes room for one more: the tween that started first of those that ended.
    fn make_room(&mut self, name: &str) -> Result<(), String> {
        if self.tweens.contains_key(name) || self.tweens.len() < MAX_TWEENS {
            return Ok(());
        }
        let oldest = self.tweens.iter().filter(|(_, tween)| tween.done).min_by_key(|(_, tween)| tween.serial).map(|(name, _)| name.clone());
        let Some(oldest) = oldest else {
            return Err(format!("TWEEN_FULL: {MAX_TWEENS} tweens are playing, so \"{name}\" cannot start; api.tween.list() shows them"));
        };
        if self.dropped == 0 {
            self.warnings.push(format!(
                "TWEEN_DROPPED: {MAX_TWEENS} tweens are kept, so the ended \"{oldest}\" was forgotten to start \"{name}\". Reuse names, stop a tween once its values are read, or play it with hold = false"
            ));
        }
        self.dropped += 1;
        self.tweens.remove(&oldest);
        Ok(())
    }

    /// One frame of the clocks `api.tween.clock` made.
    pub fn advance_clocks(&mut self, frame_seconds: f64) {
        for clock in self.clocks.values_mut() {
            clock.time += frame_seconds * clock.rate;
        }
    }

    /// Whether a frame has anything to do here.
    pub fn is_idle(&self) -> bool {
        self.tweens.is_empty()
    }
}

impl Tweens {
    /// A clock's time: the engine's, one of the scene's effect clocks, or one `api.tween.clock` made.
    fn now(&self, name: &str, stage: &Stage<'_>) -> Result<f64, String> {
        if name == ENGINE {
            return Ok(stage.frame as f64 / 60.0);
        }
        if let Ok(time) = stage.fx.time(name) {
            return Ok(time);
        }
        self.clocks.get(name).map(|clock| clock.time).ok_or_else(|| {
            let engine = ENGINE.to_string();
            let mut names: Vec<&String> = vec![&engine];
            names.extend(stage.fx.clock_names().iter().filter(|clock| *clock != ENGINE).chain(self.clocks.keys()));
            format!(
                "TWEEN_CLOCK_UNKNOWN: there is no clock \"{name}\"; clocks: {}. Make it with api.tween.clock(\"{name}\", {{rate = 1}}) or name it in a scene fx kind",
                listed(names.into_iter())
            )
        })
    }

    /// Makes, paces or sets a clock. One of the scene's effect clocks stays that: effects and tweens on it move together.
    pub(super) fn set_clock(&mut self, name: &str, rate: Option<f64>, time: Option<f64>, fx: &mut FxWorld) -> Result<(), String> {
        if name == ENGINE {
            return Err(invalid("\"engine\" is simulation time and cannot be paced; run the tweens on a clock of your own"));
        }
        if fx.time(name).is_ok() {
            return fx.set_clock(name, rate, time);
        }
        check_name(name, "a clock's name")?;
        if rate.is_some_and(|rate| !(0.0..=100.0).contains(&rate)) {
            return Err(invalid("a clock's rate is 0 (paused) to 100"));
        }
        let time = time.map(|time| number(time, "a clock's time")).transpose()?;
        if !self.clocks.contains_key(name) && self.clocks.len() >= MAX_CLOCKS {
            return Err(invalid(format!("at most {MAX_CLOCKS} clocks; there is: {}", listed(self.clocks.keys()))));
        }
        let clock = self.clocks.entry(name.to_string()).or_insert(Clock { time: 0.0, rate: 1.0 });
        clock.rate = rate.unwrap_or(clock.rate);
        clock.time = time.unwrap_or(clock.time);
        Ok(())
    }

    /// What `driven` drives leaves every tween that drove it until now.
    fn take_over(&mut self, driven: &[(Target, Track)]) {
        for tween in self.tweens.values_mut() {
            let before = tween.driven.len();
            tween.driven.retain(|(target, _)| !driven.iter().any(|(other, _)| other == target));
            if !tween.done {
                self.taken += (before - tween.driven.len()) as u64;
            }
        }
    }

    /// Starts tween `name`, over again if it was playing; what it drives stands at its second 0 from now on.
    pub(super) fn play(&mut self, name: &str, mut spec: Spec, stage: &mut Stage<'_>) -> Result<(), String> {
        check_name(name, "a tween's name")?;
        let clock = if spec.clock.is_empty() { ENGINE.to_string() } else { std::mem::take(&mut spec.clock) };
        let born = self.now(&clock, stage)? + seconds(spec.delay, "delay")?;
        let (length, driven) = prepare(name, &mut spec, stage)?;
        self.make_room(name)?;
        self.tweens.remove(name);
        self.take_over(&driven);
        self.started += 1;
        self.serial += 1;
        let tween = Tween {
            clock,
            born,
            length,
            looped: spec.looped,
            forget: spec.forget,
            values: spec.values,
            driven,
            marks: spec.marks,
            passed: Vec::new(),
            reached: -1.0,
            done: false,
            started_frame: stage.frame,
            serial: self.serial,
        };
        self.tweens.insert(name.to_string(), tween);
        self.write(name, stage);
        Ok(())
    }

    /// Takes an entity from where it is to `goal`; the tween's name.
    pub(super) fn take_to(&mut self, id: &str, goal: Goal, stage: &mut Stage<'_>) -> Result<String, String> {
        let at = seconds(goal.seconds, "seconds")?;
        if goal.channels.is_empty() {
            return Err(invalid("tween.to needs a number to reach, such as {x = 3, opacity = 0}"));
        }
        let track = |value: &f64| Track { keys: vec![Key { at, value: *value, ease: goal.ease }] };
        let channels = goal.channels.iter().map(|(channel, value)| (channel.clone(), track(value))).collect();
        // `play` counts this same number up when it succeeds.
        let name = if goal.name.is_empty() { format!("to:{}", self.serial + 1) } else { goal.name };
        let entities = [(id.to_string(), channels)].into();
        self.play(&name, Spec { clock: goal.clock, delay: goal.delay, entities, ..Spec::default() }, stage)?;
        Ok(name)
    }

    /// Jumps to `at` seconds. The marks jumped over do not pass.
    pub(super) fn seek(&mut self, name: &str, at: f64, stage: &mut Stage<'_>) -> Result<bool, String> {
        self.jump(name, Some(at), stage)
    }

    /// Jumps to `at` seconds, or to the end.
    fn jump(&mut self, name: &str, at: Option<f64>, stage: &mut Stage<'_>) -> Result<bool, String> {
        let Some(tween) = self.tweens.get(name) else { return Ok(false) };
        let at = match at {
            Some(at) => seconds(at, "seconds")?,
            None => tween.length,
        };
        let now = self.now(&tween.clock, stage)?;
        let Some(tween) = self.tweens.get_mut(name) else { return Ok(false) };
        let was_done = tween.done;
        tween.born = now - at;
        tween.reached = at;
        tween.passed.clear();
        tween.done = tween.looped.is_none() && at >= tween.length;
        if tween.done && !was_done {
            self.ended += 1;
        }
        self.write(name, stage);
        Ok(true)
    }

    /// Ends a playing tween at its last keys, a looping one too.
    pub(super) fn finish(&mut self, name: &str, stage: &mut Stage<'_>) -> Result<bool, String> {
        match self.tweens.get_mut(name) {
            Some(tween) if !tween.done => tween.looped = None,
            _ => return Ok(false),
        }
        self.jump(name, None, stage)
    }

    /// Writes what one tween drives where it is now.
    fn write(&mut self, name: &str, stage: &mut Stage<'_>) {
        let Some(tween) = self.tweens.get_mut(name) else { return };
        let place = tween.place();
        let mut driven = std::mem::take(&mut tween.driven);
        let mut gone = None;
        let before = driven.len();
        driven.retain(|(target, track)| {
            let value = track.at(place);
            let written = match target {
                Target::Entity(id, channel) => stage.entities.get_mut(id).is_some_and(|entity| write(*channel, entity, value)),
                Target::Uniform(material, uniform) => {
                    let current = stage.shaders.get(material).and_then(|declared| declared.uniforms.get(uniform));
                    // A write copies the registry the last snapshot shares: skip one that changes nothing.
                    current == Some(&ShaderUniform::Float(value))
                        || stage.shaders.set_uniform(material, uniform, ShaderUniform::Float(value)).is_ok()
                }
            };
            if !written && gone.is_none() {
                gone = Some(target.shown());
            }
            written
        });
        if let Some(gone) = gone {
            if self.lost == 0 {
                self.warnings.push(format!(
                    "TWEEN_TARGET_GONE: {gone} went away while \"{name}\" was moving it; api.tween.stats().lost counts the rest"
                ));
            }
            self.lost += (before - driven.len()) as u64;
        }
        if let Some(tween) = self.tweens.get_mut(name) {
            tween.driven = driven;
        }
    }

    /// Moves every tween to its clock's time, before the game's update reads it.
    pub(super) fn step(&mut self, stage: &mut Stage<'_>) {
        self.tweens.retain(|_, tween| !tween.spent());
        let mut playing = Vec::new();
        for (name, tween) in &mut self.tweens {
            tween.passed.clear();
            if !tween.done {
                playing.push((name.clone(), tween.clock.clone(), tween.born));
            }
        }
        for (name, clock, born) in playing {
            // A loaded scene may have dropped the effect clock it ran on: it holds still.
            let Ok(now) = self.now(&clock, stage) else { continue };
            let Some(tween) = self.tweens.get_mut(&name) else { continue };
            let elapsed = now - born;
            if elapsed < -EPSILON && tween.reached < 0.0 {
                continue; // Its delay.
            }
            let ends = tween.looped.is_none() && elapsed + EPSILON >= tween.length;
            let elapsed = if ends { tween.length } else { elapsed.max(0.0) };
            tween.passed = tween.marks_between(tween.reached, elapsed);
            tween.reached = elapsed;
            if ends {
                tween.done = true;
                self.ended += 1;
            }
            self.write(&name, stage);
        }
    }
}

/// Transforms refuse a scale of 0; a key of 0 or less shrinks the entity out of sight instead.
const LEAST_SCALE: f64 = 0.0001;

fn slot(channel: Channel, entity: &mut EntityState) -> Option<&mut f64> {
    if channel == Channel::Opacity {
        return entity.sprite.as_mut().map(|sprite| &mut sprite.opacity);
    }
    if let Some(solid) = &mut entity.transform3d {
        return Some(match channel {
            Channel::X => &mut solid.position.x,
            Channel::Y => &mut solid.position.y,
            Channel::Z => &mut solid.position.z,
            Channel::RotationX => &mut solid.rotation.x,
            Channel::RotationY => &mut solid.rotation.y,
            Channel::RotationZ => &mut solid.rotation.z,
            Channel::ScaleX => &mut solid.scale.x,
            Channel::ScaleY => &mut solid.scale.y,
            Channel::ScaleZ | Channel::Opacity => &mut solid.scale.z,
        });
    }
    match channel {
        Channel::X => Some(&mut entity.transform.x),
        Channel::Y => Some(&mut entity.transform.y),
        Channel::RotationZ => Some(&mut entity.rotation),
        Channel::ScaleX => Some(&mut entity.scale.x),
        Channel::ScaleY => Some(&mut entity.scale.y),
        _ => None,
    }
}

fn read(channel: Channel, entity: &mut EntityState) -> Option<f64> {
    slot(channel, entity).map(|slot| *slot)
}

/// False when the entity no longer has this number.
fn write(channel: Channel, entity: &mut EntityState, value: f64) -> bool {
    let value = match channel {
        Channel::Opacity => value.clamp(0.0, 1.0),
        Channel::ScaleX | Channel::ScaleY | Channel::ScaleZ => value.max(LEAST_SCALE),
        _ => value,
    };
    slot(channel, entity).map(|slot| *slot = value).is_some()
}
