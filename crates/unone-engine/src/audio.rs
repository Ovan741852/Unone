//! What the game asked to be heard, and the rules between those sounds.
//!
//! The engine owns which sound starts, which one survives a switch, and the
//! exact frame a fading source leaves — all of it deterministic and part of the
//! observation. It does not own decoding, mixing, output devices or the
//! player's volume: those are the host's. A game that plays a different sound
//! is in a different state whether or not anything is audible, which is why
//! this is world state and not a host-side side effect.
//!
//! One-shots and loops are published differently, and that split is what keeps
//! the engine out of clip durations. A one-shot is an event that exists for the
//! frame it was fired, exactly like a contact. A loop is state with a handle
//! that lasts until something stops it, exactly like an effect. Knowing when a
//! one-shot finished would need a decoder or a duration constant the engine
//! cannot verify, so it never claims to know.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::world::{Vec2, quantize_observation, quantize_vec2};

mod mix;
mod sources;

/// A game leaking loops should fail loudly rather than grow without bound.
pub const MAX_LIVE_AUDIO_LOOPS: usize = 64;

/// Rules this build acts on. Named here so an error can list them.
pub const IMPLEMENTED_AUDIO_RULES: [&str; 4] =
    ["exclusive", "fade_in_frames", "fade_out_frames", "volume"];

fn default_volume() -> f64 {
    1.0
}

/// How a game groups its sounds, and what the engine does about the grouping.
///
/// The engine does not name `bgm` or `sfx`: the taxonomy is the game's. It owns
/// only the rules, because they decide which source survives a switch, and that
/// is world state a test asserts.
///
/// The reserved fields exist so the declaration shape does not have to change
/// when they are implemented. Declaring one is an **error**, never a silent
/// no-op: a game believing it configured something it did not is the hardest
/// kind of audio bug to find.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AudioCategory {
    /// Only one loop in this category plays at a time; starting another begins
    /// stopping the previous one.
    #[serde(default)]
    pub exclusive: bool,
    #[serde(default)]
    pub fade_in_frames: u32,
    #[serde(default)]
    pub fade_out_frames: u32,
    /// The bus level this category starts at, the way a mixer group has a
    /// volume before anything plays. A settings screen changes it at runtime.
    #[serde(default = "default_volume")]
    pub volume: f64,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_concurrent: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_limit: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ducking: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exclusive_group: Option<serde_json::Value>,
}

impl Default for AudioCategory {
    fn default() -> Self {
        Self {
            exclusive: false,
            fade_in_frames: 0,
            fade_out_frames: 0,
            volume: 1.0,
            max_concurrent: None,
            on_limit: None,
            ducking: None,
            priority: None,
            exclusive_group: None,
        }
    }
}

impl AudioCategory {
    fn reserved_rule(&self) -> Option<&'static str> {
        [
            ("max_concurrent", self.max_concurrent.is_some()),
            ("on_limit", self.on_limit.is_some()),
            ("ducking", self.ducking.is_some()),
            ("priority", self.priority.is_some()),
            ("exclusive_group", self.exclusive_group.is_some()),
        ]
        .into_iter()
        .find_map(|(name, declared)| declared.then_some(name))
    }
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AudioConfig {
    #[serde(default)]
    pub categories: BTreeMap<String, AudioCategory>,
}

impl AudioConfig {
    /// Refuse a declaration this build cannot honour.
    pub fn validate(&self) -> Result<(), String> {
        for (name, rules) in &self.categories {
            if let Some(reserved) = rules.reserved_rule() {
                return Err(format!(
                    "Audio category '{name}' declares '{reserved}': this rule name is reserved, but this build does not implement it.\
                     Declaring it has no effect, so it is treated as a configuration error. Rules implemented by this build: {}.",
                    IMPLEMENTED_AUDIO_RULES.join(", ")
                ));
            }
        }
        Ok(())
    }

    fn category(&self, name: &str) -> AudioCategory {
        self.categories.get(name).cloned().unwrap_or_default()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioEventKind {
    Play,
    Stop,
}

/// Something the game asked for on this frame. Rebuilt every frame, like a
/// contact.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AudioEvent {
    pub kind: AudioEventKind,
    pub handle: String,
    pub asset: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    pub volume: f64,
    pub speed: f64,
    /// `None` means the sound is not positional. The engine never computes
    /// attenuation; a host may pan on this or ignore it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position: Option<Vec2>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entity: Option<String>,
    /// Left (-1) to right (1). Centre is left out of the observation.
    #[serde(skip_serializing_if = "is_centre")]
    pub pan: f64,
    /// The source is live in `audio_loops` (a loop or a voice) rather than a
    /// one-shot. A host plays a one-shot from its event and a live source from
    /// `audio_loops`, so it skips the Play event of a source with `loop` set.
    #[serde(rename = "loop")]
    pub looping: bool,
    /// The source's clip plays once (a voice), as its `audio_loops` record says.
    #[serde(skip_serializing_if = "is_false")]
    pub once: bool,
    pub frame: u64,
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn is_centre(value: &f64) -> bool {
    *value == 0.0
}

/// Bus levels a settings screen changes at runtime.
///
/// Published so a replay reproduces the same mix and a test can assert it.
/// The host multiplies a source's own volume by its category's level and the
/// master level, exactly as a mixer group does.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AudioMix {
    pub master: f64,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub categories: BTreeMap<String, f64>,
}

impl AudioMix {
    /// Whether anything has moved off the declared defaults.
    ///
    /// A game that never touches the mix keeps the observation it had, so
    /// existing digests do not change.
    pub fn is_default(&self, config: &AudioConfig) -> bool {
        self.master == 1.0
            && self
                .categories
                .iter()
                .all(|(name, level)| *level == config.category(name).volume)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioPhase {
    FadingIn,
    Playing,
    FadingOut,
}

/// A loop the host should currently be playing.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AudioLoop {
    pub handle: String,
    pub asset: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    pub volume: f64,
    pub speed: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position: Option<Vec2>,
    /// The entity this source is attached to, if any. The engine keeps
    /// `position` on that entity every frame and stops the loop when the
    /// entity is gone, the way a source attached to an object does.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entity: Option<String>,
    /// A paused loop still exists and still holds its place in a fade; it just
    /// makes no sound. This is the pause menu, not a stop.
    #[serde(skip_serializing_if = "is_false")]
    pub paused: bool,
    /// Left (-1) to right (1). Centre is left out of the observation.
    #[serde(skip_serializing_if = "is_centre")]
    pub pan: f64,
    /// A voice: the clip plays once and then there is silence until the game
    /// stops the handle. The engine never learns when a clip ends.
    #[serde(skip_serializing_if = "is_false")]
    pub once: bool,
    pub started_frame: u64,
    pub phase: AudioPhase,
    /// Frame the current phase began, and how long it lasts. A fade is frame
    /// arithmetic the engine can own exactly; the host does the gain ramp and
    /// never reports back, so a replay hears the same thing.
    pub phase_started_frame: u64,
    pub phase_frames: u32,
}

/// Options a game passes when starting a sound.
#[derive(Debug, Clone, Default)]
pub struct AudioOptions {
    pub volume: Option<f64>,
    pub speed: Option<f64>,
    pub category: Option<String>,
    pub position: Option<Vec2>,
    /// Attach the sound to an entity instead of a fixed point.
    pub entity: Option<String>,
    /// Left (-1) to right (1).
    pub pan: Option<f64>,
}

/// What `audio.set` changes on a playing source. Anything left out stays.
#[derive(Debug, Clone, Default)]
pub struct AudioChange {
    pub volume: Option<f64>,
    pub speed: Option<f64>,
    pub pan: Option<f64>,
    pub position: Option<Vec2>,
}

fn check_speed(speed: f64) -> Result<f64, String> {
    if !speed.is_finite() || speed <= 0.0 {
        return Err(format!(
            "Audio speed must be a finite number greater than 0; received {speed}."
        ));
    }
    Ok(speed)
}

fn check_pan(pan: f64) -> Result<f64, String> {
    if !pan.is_finite() || !(-1.0..=1.0).contains(&pan) {
        return Err(format!("Audio pan must be between -1 and 1; received {pan}."));
    }
    Ok(pan)
}

impl AudioOptions {
    fn resolve(&self) -> Result<(f64, f64), String> {
        let volume = self.volume.unwrap_or(1.0);
        let speed = self.speed.unwrap_or(1.0);
        if !volume.is_finite() || !(0.0..=1.0).contains(&volume) {
            return Err(format!(
                "Audio volume must be between 0 and 1; received {volume}."
            ));
        }
        check_speed(speed)?;
        check_pan(self.pan.unwrap_or(0.0))?;
        if let Some(position) = self.position
            && (!position.x.is_finite() || !position.y.is_finite())
        {
            return Err("Audio position must be finite.".to_string());
        }
        Ok((volume, speed))
    }
}

/// Everything the engine knows about sound.
#[derive(Debug, Clone, Default)]
pub struct AudioBus {
    pub config: AudioConfig,
    pub events: Vec<AudioEvent>,
    pub loops: Vec<AudioLoop>,
    master_volume: Option<f64>,
    category_volumes: BTreeMap<String, f64>,
    next_handle: u64,
}

fn check_volume(volume: f64, what: &str) -> Result<f64, String> {
    if !volume.is_finite() || !(0.0..=1.0).contains(&volume) {
        return Err(format!(
            "The volume for audio '{what}' must be between 0 and 1; received {volume}."
        ));
    }
    Ok(volume)
}

#[cfg(test)]
mod voice_tests {
    use super::*;

    fn bus() -> AudioBus {
        AudioBus::default()
    }

    #[test]
    fn a_voice_is_a_live_source_that_plays_once_and_can_change() {
        let mut audio = bus();
        let options = AudioOptions { pan: Some(-0.5), volume: Some(0.5), ..Default::default() };
        let handle = audio.start_voice("sfx://hit", &options, 3).unwrap();
        assert!(audio.loops[0].once);
        assert_eq!(audio.loops[0].pan, -0.5);
        let change = AudioChange { pan: Some(0.25), volume: Some(0.1), ..Default::default() };
        assert!(audio.change(&handle, &change).unwrap());
        assert_eq!((audio.loops[0].pan, audio.loops[0].volume), (0.25, 0.1));
        assert!(audio.stop(&handle, 4));
        assert!(audio.loops.is_empty());
        assert!(!audio.change(&handle, &change).unwrap());
    }

    #[test]
    fn a_loop_stays_a_loop_and_pan_is_checked() {
        let mut audio = bus();
        audio.start_loop("music://a", &AudioOptions::default(), 0).unwrap();
        assert!(!audio.loops[0].once);
        let wide = AudioOptions { pan: Some(1.5), ..Default::default() };
        assert!(audio.play("sfx://a", &wide, 0).unwrap_err().contains("pan"));
        let handle = audio.loops[0].handle.clone();
        let change = AudioChange { pan: Some(f64::NAN), ..Default::default() };
        assert!(audio.change(&handle, &change).unwrap_err().contains("pan"));
    }

    #[test]
    fn centre_and_loops_leave_the_observation_as_it_was() {
        let mut audio = bus();
        audio.start_loop("music://a", &AudioOptions::default(), 0).unwrap();
        let value = serde_json::to_value(&audio.loops[0]).unwrap();
        assert!(value.get("pan").is_none() && value.get("once").is_none());
        let event = serde_json::to_value(&audio.events[0]).unwrap();
        assert!(event.get("pan").is_none() && event.get("once").is_none());
    }

    #[test]
    fn a_voice_says_once_on_its_play_and_stop_events_like_its_record() {
        let mut audio = bus();
        let handle = audio.start_voice("sfx://hit", &AudioOptions::default(), 3).unwrap();
        assert!(audio.stop(&handle, 3));
        let events: Vec<_> = audio.events.iter().map(|event| serde_json::to_value(event).unwrap()).collect();
        assert_eq!(events.len(), 2);
        for event in events {
            assert_eq!((&event["loop"], &event["once"]), (&serde_json::json!(true), &serde_json::json!(true)), "{event}");
        }
        audio.play("sfx://hit", &AudioOptions::default(), 3).unwrap();
        let one_shot = serde_json::to_value(audio.events.last().unwrap()).unwrap();
        assert!(one_shot["loop"] == false && one_shot.get("once").is_none(), "{one_shot}");
    }
}

#[cfg(test)]
mod tests {
    use super::{AudioBus, AudioConfig, AudioOptions, AudioPhase, Vec2};

    fn bus(json: serde_json::Value) -> AudioBus {
        let config: AudioConfig = serde_json::from_value(json).unwrap();
        config.validate().unwrap();
        AudioBus {
            config,
            ..AudioBus::default()
        }
    }

    fn in_category(name: &str) -> AudioOptions {
        AudioOptions {
            category: Some(name.to_string()),
            ..AudioOptions::default()
        }
    }

    #[test]
    fn a_one_shot_exists_only_for_the_frame_it_fired() {
        let mut audio = AudioBus::default();
        audio
            .play("sfx://click", &AudioOptions::default(), 1)
            .unwrap();
        assert_eq!(audio.events.len(), 1);
        assert!(audio.loops.is_empty(), "a one-shot is never a live source");

        audio.end_frame(1);
        audio.begin_frame(2);
        assert!(audio.events.is_empty(), "events do not survive their frame");
    }

    /// The rule the slot machine needs: a new track replaces the old one, and
    /// the old one leaves on an exact frame with no host reporting back.
    #[test]
    fn an_exclusive_category_fades_the_previous_track_out_on_an_exact_frame() {
        let mut audio = bus(serde_json::json!({
            "categories": { "bgm": { "exclusive": true, "fade_out_frames": 30 } }
        }));
        let first = audio
            .start_loop("music://lobby", &in_category("bgm"), 0)
            .unwrap();
        audio.end_frame(0);

        let second = audio
            .start_loop("music://game", &in_category("bgm"), 100)
            .unwrap();
        assert_ne!(first, second);
        let fading = audio
            .loops
            .iter()
            .find(|source| source.handle == first)
            .expect("the previous track is still fading, not gone");
        assert_eq!(fading.phase, AudioPhase::FadingOut);
        assert_eq!(fading.phase_started_frame, 100);
        assert_eq!(fading.phase_frames, 30);

        for frame in 100..=129 {
            audio.end_frame(frame);
        }
        assert!(
            audio.loops.iter().any(|source| source.handle == first),
            "a fade must last its full length: 30 frames from 100 means through 130"
        );
        audio.end_frame(130);
        assert!(
            !audio.loops.iter().any(|source| source.handle == first),
            "the fade ends on the exact frame the engine decided"
        );
        assert!(audio.loops.iter().any(|source| source.handle == second));
    }

    #[test]
    fn a_fade_in_becomes_playing_on_its_own() {
        let mut audio = bus(serde_json::json!({
            "categories": { "bgm": { "fade_in_frames": 10 } }
        }));
        audio
            .start_loop("music://lobby", &in_category("bgm"), 0)
            .unwrap();
        assert_eq!(audio.loops[0].phase, AudioPhase::FadingIn);
        for frame in 0..=9 {
            audio.end_frame(frame);
        }
        assert_eq!(audio.loops[0].phase, AudioPhase::FadingIn);
        audio.end_frame(10);
        assert_eq!(audio.loops[0].phase, AudioPhase::Playing);
        assert_eq!(audio.loops[0].phase_frames, 0);
    }

    #[test]
    fn handles_are_ordered_so_the_same_input_reads_the_same() {
        let mut audio = AudioBus::default();
        assert_eq!(
            audio.play("sfx://a", &AudioOptions::default(), 0).unwrap(),
            "audio-1"
        );
        assert_eq!(
            audio
                .start_loop("music://b", &AudioOptions::default(), 0)
                .unwrap(),
            "audio-2"
        );
        assert!(audio.stop("audio-2", 0));
        assert!(!audio.stop("audio-2", 0), "stopping twice reports false");
        assert_eq!(audio.stop_all(0), 0);
    }

    #[test]
    fn bad_values_are_refused_and_change_nothing() {
        let mut audio = AudioBus::default();
        for options in [
            AudioOptions {
                volume: Some(1.5),
                ..AudioOptions::default()
            },
            AudioOptions {
                speed: Some(0.0),
                ..AudioOptions::default()
            },
        ] {
            assert!(audio.play("sfx://x", &options, 0).is_err());
        }
        assert!(audio.play("  ", &AudioOptions::default(), 0).is_err());
        assert!(
            audio.events.is_empty() && audio.loops.is_empty(),
            "a refused call must leave no trace"
        );
        assert!(
            audio
                .start_loop("music://x", &AudioOptions::default(), 0)
                .is_ok()
        );
    }

    #[test]
    fn the_loop_limit_is_refused_rather_than_grown_past() {
        let mut audio = AudioBus::default();
        for _ in 0..super::MAX_LIVE_AUDIO_LOOPS {
            audio
                .start_loop("music://x", &AudioOptions::default(), 0)
                .unwrap();
        }
        let error = audio
            .start_loop("music://x", &AudioOptions::default(), 0)
            .unwrap_err();
        assert!(error.contains("api.audio.stop"), "{error}");
    }

    /// Every settings screen has these sliders, and a replay has to reproduce
    /// them, so the mix is state rather than a host-side preference.
    #[test]
    fn bus_levels_are_engine_state_and_only_appear_once_changed() {
        let mut audio = bus(serde_json::json!({
            "categories": { "bgm": { "volume": 0.5 } }
        }));
        assert!(
            audio.mix().is_default(&audio.config),
            "a game that changed nothing must not change its observation"
        );
        assert_eq!(audio.category_volume("bgm"), 0.5, "the declared level");
        assert_eq!(audio.category_volume("sfx"), 1.0, "an undeclared category");

        audio.set_category_volume("bgm", 0.2).unwrap();
        audio.set_master_volume(0.8).unwrap();
        let mix = audio.mix();
        assert!(!mix.is_default(&audio.config));
        assert_eq!(mix.master, 0.8);
        assert_eq!(mix.categories.get("bgm").copied(), Some(0.2));

        assert!(audio.set_master_volume(1.5).is_err());
        assert!(audio.set_category_volume("", 0.5).is_err());
        assert_eq!(
            audio.mix().master,
            0.8,
            "a refused change leaves the mix alone"
        );
    }

    /// Pausing must not consume the fade, or leaving a pause menu jumps the
    /// music to wherever the fade would have got to on its own.
    #[test]
    fn a_paused_loop_holds_its_place_in_a_fade() {
        let mut audio = bus(serde_json::json!({
            "categories": { "bgm": { "fade_in_frames": 10 } }
        }));
        let handle = audio
            .start_loop("music://lobby", &in_category("bgm"), 0)
            .unwrap();
        for frame in 0..=4 {
            audio.end_frame(frame);
        }
        assert!(audio.set_paused(&handle, true));
        assert!(!audio.set_paused(&handle, true), "already paused");
        for frame in 5..=100 {
            audio.end_frame(frame);
        }
        assert_eq!(
            audio.loops[0].phase,
            AudioPhase::FadingIn,
            "a paused fade must not run out on its own"
        );
        assert!(audio.set_paused(&handle, false));
        for frame in 101..=105 {
            audio.end_frame(frame);
        }
        assert_eq!(
            audio.loops[0].phase,
            AudioPhase::FadingIn,
            "5 of the 6 remaining frames is still not the whole fade"
        );
        audio.end_frame(106);
        assert_eq!(
            audio.loops[0].phase,
            AudioPhase::Playing,
            "the fade finishes after exactly the frames it had left"
        );
        assert_eq!(audio.set_all_paused(true), 1);
        assert_eq!(audio.set_all_paused(true), 0);
    }

    /// A source attached to something that no longer exists has no position to
    /// be at, so the engine stops it instead of leaving it where the entity was.
    #[test]
    fn an_attached_loop_follows_its_entity_and_stops_when_it_is_gone() {
        let mut audio = AudioBus::default();
        audio
            .start_loop(
                "sfx://engine",
                &AudioOptions {
                    entity: Some("car".to_string()),
                    ..AudioOptions::default()
                },
                0,
            )
            .unwrap();
        audio.end_frame(0);
        audio.begin_frame(1);

        audio.follow_entities(1, |id| (id == "car").then_some(Vec2 { x: 3.0, y: 1.0 }));
        assert_eq!(audio.loops[0].position, Some(Vec2 { x: 3.0, y: 1.0 }));
        assert!(audio.events.is_empty());

        audio.end_frame(1);
        audio.begin_frame(2);
        audio.follow_entities(2, |_| None);
        assert!(audio.loops.is_empty(), "the loop leaves with its entity");
        assert_eq!(audio.events.len(), 1, "and says so");
        assert_eq!(audio.events[0].kind, super::AudioEventKind::Stop);
    }

    /// A rule this build does not act on must be refused, never ignored.
    #[test]
    fn a_reserved_rule_is_refused_and_says_what_is_implemented() {
        let config: AudioConfig = serde_json::from_value(serde_json::json!({
            "categories": { "sfx": { "max_concurrent": 4 } }
        }))
        .unwrap();
        let error = config.validate().unwrap_err();
        assert!(error.contains("max_concurrent"), "{error}");
        assert!(error.contains("fade_out_frames"), "{error}");
    }

    /// An unknown rule is a typo, and a typo that silently does nothing is the
    /// same failure as a reserved one.
    #[test]
    fn an_unknown_rule_is_refused_at_parse_time() {
        let parsed: Result<AudioConfig, _> = serde_json::from_value(serde_json::json!({
            "categories": { "sfx": { "revrb": true } }
        }));
        assert!(parsed.is_err(), "unknown rules must not parse");
    }
}
