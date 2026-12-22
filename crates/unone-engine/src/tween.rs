//! Tweens (`api.tween`): named timelines of numbers. The game says once where values go and when; the engine moves them
//! every fixed frame, writes the ones that belong to entities and shader uniforms, and keeps the rest for the game to
//! read. See docs/tween.md.
mod def;
mod ease;
mod world;

pub(crate) use def::{Goal, Key, Looped, Spec, Track};
pub(crate) use ease::Ease;
pub(crate) use world::TweenWorld;
pub use world::{MAX_TWEEN_KEYS, MAX_TWEENS, TweenObservation};

#[cfg(test)]
mod tests;
