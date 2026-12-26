//! Native audio adapter.
//!
//! The engine decides which sounds exist. This module only decodes the
//! verified asset bytes and drives the host output device.

use std::{
    cell::{Cell, OnceCell},
    collections::{BTreeMap, BTreeSet},
    io::Cursor,
    num::NonZero,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
    thread::JoinHandle,
    time::Duration,
};

use rodio::{Decoder, DeviceSinkBuilder, MixerDeviceSink, Player, Source};
use serde_json::Value;
use unone_engine::{AudioPhase, WorldSnapshot};

use crate::Package;

/// Left (-1) to right (1), changed while the source plays.
#[derive(Clone)]
struct SharedPan(Arc<AtomicU32>);

impl SharedPan {
    fn new(pan: f64) -> Self {
        Self(Arc::new(AtomicU32::new((pan as f32).to_bits())))
    }

    fn set(&self, pan: f64) {
        self.0.store((pan as f32).to_bits(), Ordering::Relaxed);
    }

    /// Equal-power gains for the left and right channels.
    fn gains(&self) -> (f32, f32) {
        let pan = f32::from_bits(self.0.load(Ordering::Relaxed)).clamp(-1.0, 1.0);
        let angle = (pan + 1.0) * std::f32::consts::FRAC_PI_4;
        (angle.cos(), angle.sin())
    }
}

/// A mono or stereo source played as stereo through a pan.
struct PannedSource<S> {
    input: S,
    pan: SharedPan,
    right: Option<f32>,
}

impl<S: Source<Item = f32>> Iterator for PannedSource<S> {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if let Some(right) = self.right.take() {
            return Some(right);
        }
        let (left_gain, right_gain) = self.pan.gains();
        let left = self.input.next()?;
        let right = if self.input.channels().get() >= 2 {
            self.input.next().unwrap_or(left)
        } else {
            left
        };
        self.right = Some(right * right_gain);
        Some(left * left_gain)
    }
}

impl<S: Source<Item = f32>> Source for PannedSource<S> {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> NonZero<u16> {
        NonZero::new(2).expect("two is not zero")
    }

    fn sample_rate(&self) -> NonZero<u32> {
        self.input.sample_rate()
    }

    fn total_duration(&self) -> Option<Duration> {
        self.input.total_duration()
    }
}

pub struct NativeAudio {
    output: OnceCell<Result<MixerDeviceSink, String>>,
    /// The device while it opens on a thread of its own (`open_output`).
    opening: Cell<Option<JoinHandle<Result<MixerDeviceSink, String>>>>,
    assets: BTreeMap<String, Vec<u8>>,
    bundled_assets: BTreeMap<String, String>,
    package: Option<Rc<Package>>,
    declared_levels: BTreeMap<String, f32>,
    loops: BTreeMap<String, Player>,
    pans: BTreeMap<String, SharedPan>,
    one_shots: Vec<Player>,
    failures: Vec<String>,
}

fn open_output() -> Result<MixerDeviceSink, String> {
    DeviceSinkBuilder::open_default_sink().map_err(|error| format!("native output device unavailable: {error}"))
}

#[cfg(test)]
mod tests {
    use super::NativeAudio;
    use std::collections::BTreeMap;
    use unone_engine::AudioPhase;

    #[test]
    fn fade_gain_is_frame_deterministic() {
        let snapshot = unone_engine::WorldSnapshot {
            render_pipeline: None,
            lighting: None,
            materials: Default::default(),
            network_commands: Vec::new(),
            ui_image_batches:Default::default(),
            projected_frame:None,
            ui_cursor:None,
            physical_input_receipt:None,
            projected_geometry:Default::default(),projected_viewport:None,projected_world_visible:true,
            application: Default::default(),
            spatial: Default::default(),
            heightfields: Default::default(),
            geometry3d: Default::default(),
            geometry3d_placements: Default::default(),
            geometry3d_instances: Default::default(),
            data_textures: Default::default(),
            shader_materials: Default::default(),
            jobs: None,
            instances3d: Default::default(),
            physics3d: None,
            particle_effects: Default::default(),
            particles: Vec::new(),
            fx_kinds: Default::default(),
            fx: None,
            fx_draw: None,
            tweens: None,
            frame: 5,
            time_seconds: 0.0,
            camera: Default::default(),
            camera3d: None,
            entities: Default::default(),
            observations: Default::default(),
            ui: None,
            effects: Vec::new(),
            contacts: Vec::new(),
            ground_contacts: Vec::new(),
            audio_events: Vec::new(),
            audio_loops: Vec::new(),
            audio_mix: None,
            recovered_errors: None,
        };
        assert_eq!(
            NativeAudio::phase_gain(&snapshot, AudioPhase::FadingIn, 0, 10),
            0.5
        );
        assert_eq!(
            NativeAudio::phase_gain(&snapshot, AudioPhase::FadingOut, 0, 10),
            0.5
        );
        assert_eq!(
            NativeAudio::phase_gain(&snapshot, AudioPhase::Playing, 0, 0),
            1.0
        );
    }

    #[test]
    fn verified_pcm_wav_decodes_without_an_output_device() {
        // A decoder test must not depend on the CI machine having speakers.
        let mut wav = b"RIFF\x24\x00\x00\x00WAVEfmt \x10\x00\x00\x00\x01\x00\x01\x00\x44\xac\x00\x00\x88\x58\x01\x00\x02\x00\x10\x00data\x00\x00\x00\x00".to_vec();
        wav.extend_from_slice(&[]);
        let mut audio = NativeAudio {
            output: Default::default(),
            opening: Default::default(),
            assets: BTreeMap::from([(String::from("audio://tone"), wav)]),
            bundled_assets: BTreeMap::new(),
            package: None,
            declared_levels: BTreeMap::new(),
            loops: BTreeMap::new(),
            pans: BTreeMap::new(),
            one_shots: Vec::new(),
            failures: Vec::new(),
        };
        assert!(audio.decode("audio://tone", false).is_ok());
        let error = match audio.decode("audio://missing", false) {
            Ok(_) => panic!("missing asset must fail closed"),
            Err(error) => error,
        };
        assert!(error.contains("NATIVE_AUDIO_ASSET_MISSING"));
    }
}

impl NativeAudio {
    pub fn new(package: Rc<Package>) -> Self {
        let mut audio = Self {
            output: OnceCell::new(),
            opening: Cell::new(None),
            assets: BTreeMap::new(),
            bundled_assets: BTreeMap::new(),
            package: package.on_demand.is_some().then(|| Rc::clone(&package)),
            declared_levels: BTreeMap::new(),
            loops: BTreeMap::new(),
            pans: BTreeMap::new(),
            one_shots: Vec::new(),
            failures: Vec::new(),
        };
        if let Err(error) = audio.load_assets(&package) {
            audio.failures.push(error);
        }
        audio.load_declared_levels(&package);
        if audio.assets.is_empty() && audio.bundled_assets.is_empty() {
            return audio;
        }
        // A phone takes a tenth of a second and more to open its output. The game's start does not wait for that;
        // the first sound does, if it comes sooner.
        let opening = cfg!(target_os = "ios").then(|| std::thread::Builder::new().name("unone-audio-open".into()).spawn(open_output).ok()).flatten();
        match opening {
            Some(thread) => audio.opening.set(Some(thread)),
            None => { let _ = audio.output.set(open_output()); }
        }
        audio
    }

    fn is_opening(&self) -> bool {
        let thread = self.opening.take();
        let opening = thread.as_ref().is_some_and(|thread| !thread.is_finished());
        self.opening.set(thread);
        opening
    }

    /// The output device: None when this game has no sounds or the device did not open.
    fn output(&self) -> Option<&MixerDeviceSink> {
        if self.output.get().is_none() && let Some(thread) = self.opening.take() {
            let _ = self.output.set(thread.join().unwrap_or_else(|_| Err("native output device unavailable: opening it failed".into())));
        }
        self.output.get()?.as_ref().ok()
    }

    fn load_assets(&mut self, package: &Package) -> Result<(), String> {
        let bytes = package
            .get("content/assets.json")
            .map_err(|_| "NATIVE_AUDIO_ASSET_MANIFEST_MISSING".to_string())?;
        let manifest: Value = serde_json::from_slice(bytes)
            .map_err(|error| format!("NATIVE_AUDIO_ASSET_MANIFEST_INVALID: {error}"))?;
        for asset in manifest["assets"].as_array().into_iter().flatten() {
            if asset["kind"].as_str() != Some("audio") {
                continue;
            }
            let id = asset["id"]
                .as_str()
                .ok_or("NATIVE_AUDIO_ASSET_ID_MISSING")?;
            let source = asset["source"]
                .as_str()
                .ok_or("NATIVE_AUDIO_ASSET_SOURCE_MISSING")?;
            let path = format!("content/{source}");
            if self.package.is_some() {
                self.bundled_assets.insert(id.to_string(), path);
            } else {
                self.assets.insert(id.to_string(), package.get(&path)?.to_vec());
            }
        }
        Ok(())
    }

    fn load_declared_levels(&mut self, package: &Package) {
        let Ok(bytes) = package.get("content/project.json") else {
            return;
        };
        let Ok(project) = serde_json::from_slice::<Value>(bytes) else {
            return;
        };
        let Some(categories) = project["config"]["audio"]["categories"].as_object() else {
            return;
        };
        for (name, value) in categories {
            if let Some(level) = value["volume"].as_f64().filter(|level| level.is_finite()) {
                self.declared_levels
                    .insert(name.clone(), level.clamp(0.0, 1.0) as f32);
            }
        }
    }

    fn sink(&self) -> Option<Player> {
        self.output().map(|output| Player::connect_new(output.mixer()))
    }

    fn decode(
        &mut self,
        asset: &str,
        looping: bool,
    ) -> Result<Box<dyn Source<Item = f32> + Send>, String> {
        let bytes = if let Some(bytes) = self.assets.get(asset) {
            bytes.clone()
        } else if let (Some(package), Some(path)) = (&self.package, self.bundled_assets.get(asset)) {
            package.get(path)?.to_vec()
        } else {
            return Err(format!("NATIVE_AUDIO_ASSET_MISSING: {asset}"));
        };
        let decoder = Decoder::try_from(Cursor::new(bytes))
            .map_err(|error| format!("NATIVE_AUDIO_DECODE_FAILED: {asset}: {error}"))?;
        if looping {
            Ok(Box::new(decoder.repeat_infinite()))
        } else {
            Ok(Box::new(decoder))
        }
    }

    fn bus_gain(
        snapshot: &WorldSnapshot,
        category: Option<&str>,
        declared_levels: &BTreeMap<String, f32>,
    ) -> f32 {
        let Some(mix) = snapshot.audio_mix.as_ref() else {
            return category
                .and_then(|name| declared_levels.get(name).copied())
                .unwrap_or(1.0);
        };
        let category_gain = category
            .and_then(|name| mix.categories.get(name))
            .copied()
            .or_else(|| {
                category.and_then(|name| declared_levels.get(name).map(|value| *value as f64))
            })
            .unwrap_or(1.0);
        (mix.master * category_gain).clamp(0.0, 1.0) as f32
    }

    fn phase_gain(snapshot: &WorldSnapshot, phase: AudioPhase, started: u64, frames: u32) -> f32 {
        if frames == 0 {
            return 1.0;
        }
        let elapsed = snapshot
            .frame
            .saturating_sub(started)
            .min(u64::from(frames)) as f32;
        let progress = elapsed / frames as f32;
        match phase {
            AudioPhase::FadingIn => progress,
            AudioPhase::FadingOut => 1.0 - progress,
            AudioPhase::Playing => 1.0,
        }
    }

    fn update_loop(&mut self, source: &unone_engine::AudioLoop, snapshot: &WorldSnapshot) {
        let Some(sink) = self.loops.get(&source.handle) else {
            return;
        };
        let gain = source.volume as f32
            * Self::bus_gain(snapshot, source.category.as_deref(), &self.declared_levels)
            * Self::phase_gain(
                snapshot,
                source.phase,
                source.phase_started_frame,
                source.phase_frames,
            );
        sink.set_volume(gain.clamp(0.0, 1.0));
        sink.set_speed(source.speed as f32);
        if let Some(pan) = self.pans.get(&source.handle) {
            pan.set(source.pan);
        }
        if source.paused {
            sink.pause();
        } else {
            sink.play();
        }
    }

    fn start_loop(&mut self, source: &unone_engine::AudioLoop, snapshot: &WorldSnapshot) {
        if self.loops.contains_key(&source.handle) || self.output().is_none() {
            return;
        }
        let Some(sink) = self.sink() else {
            return;
        };
        match self.decode(&source.asset, !source.once) {
            Ok(decoded) => {
                let pan = SharedPan::new(source.pan);
                sink.append(PannedSource { input: decoded, pan: pan.clone(), right: None });
                self.pans.insert(source.handle.clone(), pan);
                sink.set_speed(source.speed as f32);
                self.loops.insert(source.handle.clone(), sink);
                self.update_loop(source, snapshot);
            }
            Err(error) if crate::package::is_arriving(&error) => {} // the next sync asks again
            Err(error) => self.failures.push(error),
        }
    }

    fn stop_loop(&mut self, handle: &str) {
        if let Some(sink) = self.loops.remove(handle) {
            sink.stop();
        }
        self.pans.remove(handle);
    }

    fn play_one_shot(&mut self, event: &unone_engine::AudioEvent, snapshot: &WorldSnapshot) {
        let Some(sink) = self.sink() else {
            return;
        };
        match self.decode(&event.asset, false) {
            Ok(decoded) => {
                sink.append(PannedSource {
                    input: decoded,
                    pan: SharedPan::new(event.pan),
                    right: None,
                });
                sink.set_volume(
                    (event.volume as f32
                        * Self::bus_gain(
                            snapshot,
                            event.category.as_deref(),
                            &self.declared_levels,
                        ))
                    .clamp(0.0, 1.0),
                );
                sink.set_speed(event.speed as f32);
                self.one_shots.push(sink);
            }
            // A sound of this moment that is still being downloaded is left out; it is there the next time.
            Err(error) if crate::package::is_arriving(&error) => {}
            Err(error) => self.failures.push(error),
        }
    }

    pub fn sync(&mut self, snapshot: &WorldSnapshot) {
        self.one_shots.retain(|sink| !sink.empty());
        // Still opening: a loop starts in a later sync, and only a sound of this moment waits.
        if snapshot.audio_events.is_empty() && self.is_opening() { return; }
        if self.output().is_none() {
            return;
        }
        for event in &snapshot.audio_events {
            match event.kind {
                unone_engine::AudioEventKind::Stop => self.stop_loop(&event.handle),
                unone_engine::AudioEventKind::Play if !event.looping => self.play_one_shot(event, snapshot),
                unone_engine::AudioEventKind::Play => {}
            }
        }
        let live: BTreeSet<_> = snapshot
            .audio_loops
            .iter()
            .map(|source| source.handle.clone())
            .collect();
        let old: Vec<_> = self
            .loops
            .keys()
            .filter(|handle| !live.contains(*handle))
            .cloned()
            .collect();
        for handle in old {
            self.stop_loop(&handle);
        }
        for source in &snapshot.audio_loops {
            self.start_loop(source, snapshot);
            self.update_loop(source, snapshot);
        }
    }

    pub fn pause(&self) {
        for sink in self.loops.values() {
            sink.pause();
        }
    }

    pub fn resume(&self) {
        for sink in self.loops.values() {
            sink.play();
        }
    }

    pub fn report(&self) -> Value {
        serde_json::json!({
            "available": self.output().is_some(),
            "declared_assets": self.assets.len() + self.bundled_assets.len(),
            "live": self.loops.keys().collect::<Vec<_>>(),
            "failures": self.failures,
            "unavailable": self.output.get().and_then(|output| output.as_ref().err()),
        })
    }
}
