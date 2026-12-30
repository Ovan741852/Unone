//! Tweens (`api.tween`): named timelines of numbers. The game says once where values go and when; the engine moves them
//! every fixed frame, writes the ones that belong to entities and shader uniforms, and keeps the rest for the game to
//! read. See docs/tween.md.
mod def;
mod ease;

pub use def::MAX_TWEEN_KEYS;
pub(crate) use def::{Channel, Goal, Key, Looped, Spec, Track, number, seconds};
pub(crate) use ease::Ease;

/// Tweens kept at once, ended ones whose values can still be read included.
pub const MAX_TWEENS: usize = 1024;

pub(crate) fn invalid(message: impl std::fmt::Display) -> String {
    format!("TWEEN_INVALID: {message}")
}

/// What observations carry of tweens.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct TweenObservation {
    pub playing: usize,
    /// Ended tweens whose values can still be read.
    pub held: usize,
    /// A hash of every tween's name and place.
    pub state: String,
}

#[cfg(test)]
mod tests;
