//! What the game gives `api.tween`, checked: keys, tracks and the numbers of an entity a track can drive.
use super::ease::{EASES, Ease};
use std::collections::BTreeMap;

/// Keys of one track.
pub const MAX_TWEEN_KEYS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Key {
    /// Seconds from the tween's start.
    pub at: f64,
    pub value: f64,
    /// The curve that arrives at this key.
    pub ease: Ease,
}

/// One number over time.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Track {
    pub keys: Vec<Key>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Looped {
    /// Starts over at the end.
    Repeat,
    /// Goes back the way it came, then again.
    Mirror,
}

/// What `api.tween.play` takes.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Spec {
    /// Empty means "engine".
    pub clock: String,
    pub looped: Option<Looped>,
    pub delay: f64,
    /// Forget it when it ends instead of keeping its last values to read.
    pub forget: bool,
    /// Numbers the game reads.
    pub values: BTreeMap<String, Track>,
    /// By entity id, then channel.
    pub entities: BTreeMap<String, BTreeMap<String, Track>>,
    /// By shader material, then uniform.
    pub uniforms: BTreeMap<String, BTreeMap<String, Track>>,
    /// Named moments, in seconds.
    pub marks: BTreeMap<String, f64>,
}

/// What `api.tween.to` takes.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Goal {
    pub channels: BTreeMap<String, f64>,
    pub seconds: f64,
    pub ease: Ease,
    pub delay: f64,
    /// Empty means "engine".
    pub clock: String,
    /// Empty picks one.
    pub name: String,
}

pub(crate) fn invalid(message: impl std::fmt::Display) -> String {
    format!("TWEEN_INVALID: {message}")
}

/// Seconds from 0 to a day.
pub(crate) fn seconds(value: f64, what: &str) -> Result<f64, String> {
    if (0.0..=86_400.0).contains(&value) { Ok(value) } else { Err(invalid(format!("{what} is seconds from 0 to 86400, not {value}"))) }
}

pub(crate) fn number(value: f64, what: &str) -> Result<f64, String> {
    if value.is_finite() && value.abs() <= 1.0e9 {
        Ok(value)
    } else {
        Err(invalid(format!("{what} is a finite number up to 1e9, not {value}")))
    }
}

impl Ease {
    /// The ease `name`; `what` says whose it is.
    pub fn named(name: &str, what: &str) -> Result<Self, String> {
        Self::parse(name).ok_or_else(|| {
            let known: Vec<&str> = EASES.iter().map(|(name, _)| *name).collect();
            invalid(format!("{what}: \"{name}\" is not an ease; use {}", known.join(", ")))
        })
    }
}

impl Track {
    pub fn check(&self, what: &str) -> Result<(), String> {
        if self.keys.is_empty() || self.keys.len() > MAX_TWEEN_KEYS {
            return Err(invalid(format!("{what} takes 1 to {MAX_TWEEN_KEYS} keys, not {}", self.keys.len())));
        }
        let mut last = 0.0;
        for key in &self.keys {
            seconds(key.at, &format!("{what}: a key's time"))?;
            number(key.value, &format!("{what}: a key's value"))?;
            if key.at < last {
                return Err(invalid(format!("{what}: key times go up, but {} comes after {last}", key.at)));
            }
            last = key.at;
        }
        Ok(())
    }

    pub fn end(&self) -> f64 {
        self.keys.last().map_or(0.0, |key| key.at)
    }

    pub fn at(&self, time: f64) -> f64 {
        let Some(mut from) = self.keys.first() else { return 0.0 };
        if time < from.at {
            return from.value;
        }
        for key in &self.keys[1..] {
            if time < key.at {
                return from.value + (key.value - from.value) * key.ease.at((time - from.at) / (key.at - from.at));
            }
            from = key;
        }
        // Where the last curve ends: an arch comes back to the key before it.
        match self.keys.as_slice() {
            [.., before, last] => before.value + (last.value - before.value) * last.ease.at(1.0),
            _ => from.value,
        }
    }

    /// A track whose first key comes later starts from `now`, where the thing it drives is.
    pub fn starting_from(mut self, now: f64) -> Self {
        if self.keys.first().is_some_and(|key| key.at > 0.0) {
            self.keys.insert(0, Key { at: 0.0, value: now, ease: Ease::Linear });
        }
        self
    }
}

/// One number of an entity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Channel {
    X,
    Y,
    Z,
    RotationX,
    RotationY,
    /// A 2D entity's only rotation.
    RotationZ,
    ScaleX,
    ScaleY,
    ScaleZ,
    Opacity,
}

impl Channel {
    /// The numbers `name` means on an entity with (`solid`) or without a Transform3D: "scale" is every axis.
    pub fn named(name: &str, solid: bool) -> Result<&'static [Self], String> {
        Ok(match (name, solid) {
            ("x", _) => &[Self::X],
            ("y", _) => &[Self::Y],
            ("z", true) => &[Self::Z],
            ("rotation_x", true) => &[Self::RotationX],
            ("rotation_y", true) => &[Self::RotationY],
            ("rotation", false) | ("rotation_z", true) => &[Self::RotationZ],
            ("scale_x", _) => &[Self::ScaleX],
            ("scale_y", _) => &[Self::ScaleY],
            ("scale_z", true) => &[Self::ScaleZ],
            ("scale", false) => &[Self::ScaleX, Self::ScaleY],
            ("scale", true) => &[Self::ScaleX, Self::ScaleY, Self::ScaleZ],
            ("opacity", _) => &[Self::Opacity],
            (_, false) => {
                return Err(format!("no \"{name}\" on a 2D entity; it has x, y, rotation, scale, scale_x, scale_y and opacity"));
            }
            (_, true) => {
                return Err(format!(
                    "no \"{name}\" on a Transform3D entity; it has x, y, z, rotation_x, rotation_y, rotation_z, scale, scale_x, scale_y, scale_z and opacity"
                ));
            }
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::X => "x",
            Self::Y => "y",
            Self::Z => "z",
            Self::RotationX => "rotation_x",
            Self::RotationY => "rotation_y",
            Self::RotationZ => "rotation_z",
            Self::ScaleX => "scale_x",
            Self::ScaleY => "scale_y",
            Self::ScaleZ => "scale_z",
            Self::Opacity => "opacity",
        }
    }
}
