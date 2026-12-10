//! The bus's sources: one-shots, loops and voices starting, changing,
//! fading, pausing, following their entity and stopping.
use super::*;

impl AudioBus {
    /// This frame's one-shot events as an observation shows them.
    pub(crate) fn observed_events(&self) -> Vec<AudioEvent> {
        self.events
            .iter()
            .map(|event| AudioEvent {
                volume: quantize_observation(event.volume),
                speed: quantize_observation(event.speed),
                position: event.position.map(quantize_vec2),
                ..event.clone()
            })
            .collect()
    }

    /// The playing loops as an observation shows them.
    pub(crate) fn observed_loops(&self) -> Vec<AudioLoop> {
        self.loops
            .iter()
            .map(|source| AudioLoop {
                volume: quantize_observation(source.volume),
                speed: quantize_observation(source.speed),
                position: source.position.map(quantize_vec2),
                ..source.clone()
            })
            .collect()
    }

    /// Open a frame: the events of earlier frames have been observed and go.
    ///
    /// Events are dropped here rather than at the end of the frame that made
    /// them, so the last frame of a run is still readable afterwards — that is
    /// the frame a test asserts on. It also means a sound fired in
    /// `Game.start`, which has no tick of its own, is heard on frame 0 like any
    /// other. An event still appears in exactly one observation.
    pub fn begin_frame(&mut self, frame: u64) {
        self.events.retain(|event| event.frame >= frame);
    }

    /// Close a frame: any fade whose last frame this was is over.
    ///
    /// Retirement is frame arithmetic, so the engine decides it alone.
    pub fn end_frame(&mut self, frame: u64) {
        // A paused source does not advance through its fade; the deadline moves
        // with it, so resuming continues from where it stopped.
        for source in &mut self.loops {
            if source.paused {
                source.phase_started_frame = source.phase_started_frame.saturating_add(1);
            }
        }
        self.loops.retain(|source| {
            source.phase != AudioPhase::FadingOut
                || frame < source.phase_started_frame + u64::from(source.phase_frames)
        });
        for source in &mut self.loops {
            if source.phase == AudioPhase::FadingIn
                && frame >= source.phase_started_frame + u64::from(source.phase_frames)
            {
                source.phase = AudioPhase::Playing;
                source.phase_started_frame = frame;
                source.phase_frames = 0;
            }
        }
    }

    fn allocate_handle(&mut self) -> String {
        self.next_handle += 1;
        format!("audio-{}", self.next_handle)
    }

    /// Fire a one-shot. It exists for this frame only.
    pub fn play(
        &mut self,
        asset: &str,
        options: &AudioOptions,
        frame: u64,
    ) -> Result<String, String> {
        let (volume, speed) = self.check(asset, options)?;
        let handle = self.allocate_handle();
        self.events.push(play_event(&handle, asset, options, (volume, speed), (false, false), frame));
        Ok(handle)
    }

    /// Start a loop, applying the category's rules first.
    pub fn start_loop(
        &mut self,
        asset: &str,
        options: &AudioOptions,
        frame: u64,
    ) -> Result<String, String> {
        self.start_source(asset, options, frame, false)
    }

    /// Start a voice: a clip played once that the game keeps hold of, so it can
    /// be changed and stopped while it plays. It counts as a live source until
    /// `stop`, which the game calls when it knows the clip is over.
    pub fn start_voice(
        &mut self,
        asset: &str,
        options: &AudioOptions,
        frame: u64,
    ) -> Result<String, String> {
        self.start_source(asset, options, frame, true)
    }

    /// Change a live source. Reports whether the handle is live.
    pub fn change(&mut self, handle: &str, change: &AudioChange) -> Result<bool, String> {
        if let Some(volume) = change.volume {
            check_volume(volume, "source")?;
        }
        if let Some(speed) = change.speed {
            check_speed(speed)?;
        }
        if let Some(pan) = change.pan {
            check_pan(pan)?;
        }
        if let Some(position) = change.position
            && (!position.x.is_finite() || !position.y.is_finite())
        {
            return Err("Audio position must be finite.".to_string());
        }
        let Some(source) = self.loops.iter_mut().find(|source| source.handle == handle) else {
            return Ok(false);
        };
        if let Some(volume) = change.volume {
            source.volume = volume;
        }
        if let Some(speed) = change.speed {
            source.speed = speed;
        }
        if let Some(pan) = change.pan {
            source.pan = pan;
        }
        if change.position.is_some() {
            source.position = change.position;
        }
        Ok(true)
    }

    fn start_source(
        &mut self,
        asset: &str,
        options: &AudioOptions,
        frame: u64,
        once: bool,
    ) -> Result<String, String> {
        let (volume, speed) = self.check(asset, options)?;
        let rules = options
            .category
            .as_ref()
            .map(|name| self.config.category(name))
            .unwrap_or_default();
        if rules.exclusive
            && let Some(category) = &options.category
        {
            self.stop_matching(frame, |source| source.category.as_deref() == Some(category.as_str()));
        }
        let live = self
            .loops
            .iter()
            .filter(|source| source.phase != AudioPhase::FadingOut)
            .count();
        if live >= MAX_LIVE_AUDIO_LOOPS {
            return Err(format!(
                "No more than {MAX_LIVE_AUDIO_LOOPS} loops may play at once; stop loops that are no longer needed with api.audio.stop first."
            ));
        }
        let handle = self.allocate_handle();
        let fade_in = rules.fade_in_frames;
        self.loops.push(AudioLoop {
            handle: handle.clone(),
            asset: asset.to_string(),
            category: options.category.clone(),
            volume,
            speed,
            position: options.position,
            entity: options.entity.clone(),
            paused: false,
            pan: options.pan.unwrap_or(0.0),
            once,
            started_frame: frame,
            phase: if fade_in > 0 {
                AudioPhase::FadingIn
            } else {
                AudioPhase::Playing
            },
            phase_started_frame: frame,
            phase_frames: fade_in,
        });
        self.events.push(play_event(&handle, asset, options, (volume, speed), (true, once), frame));
        Ok(handle)
    }

    /// Stop a loop, honouring its category's fade.
    ///
    /// Reports whether the handle was playing. With a fade the source stays in
    /// the list while it fades out, so "stopped" does not mean "already silent".
    pub fn stop(&mut self, handle: &str, frame: u64) -> bool {
        let Some(index) = self
            .loops
            .iter()
            .position(|source| source.handle == handle && source.phase != AudioPhase::FadingOut)
        else {
            return false;
        };
        let fade_out = self.loops[index]
            .category
            .as_ref()
            .map(|name| self.config.category(name).fade_out_frames)
            .unwrap_or(0);
        let source = &mut self.loops[index];
        let event = AudioEvent {
            kind: AudioEventKind::Stop,
            handle: handle.to_string(),
            asset: source.asset.clone(),
            category: source.category.clone(),
            volume: source.volume,
            speed: source.speed,
            position: source.position,
            entity: source.entity.clone(),
            pan: source.pan,
            looping: true,
            once: source.once,
            frame,
        };
        if fade_out == 0 {
            self.loops.remove(index);
        } else {
            source.phase = AudioPhase::FadingOut;
            source.phase_started_frame = frame;
            source.phase_frames = fade_out;
        }
        self.events.push(event);
        true
    }

    /// Stop every loop, reporting how many were playing.
    pub fn stop_all(&mut self, frame: u64) -> usize {
        self.stop_matching(frame, |_| true)
    }

    /// Stop every playing source `matches` picks, reporting how many.
    fn stop_matching(&mut self, frame: u64, matches: impl Fn(&AudioLoop) -> bool) -> usize {
        let handles: Vec<String> = self
            .loops
            .iter()
            .filter(|source| matches(source))
            .filter(|source| source.phase != AudioPhase::FadingOut)
            .map(|source| source.handle.clone())
            .collect();
        let stopped = handles.len();
        for handle in handles {
            self.stop(&handle, frame);
        }
        stopped
    }

    /// Pause or resume one loop. Reports whether it changed.
    pub fn set_paused(&mut self, handle: &str, paused: bool) -> bool {
        let Some(source) = self.loops.iter_mut().find(|source| source.handle == handle) else {
            return false;
        };
        if source.paused == paused {
            return false;
        }
        source.paused = paused;
        true
    }

    /// Pause or resume every loop, reporting how many changed.
    ///
    /// This is the pause menu: the music is still there and still where it was
    /// in its fade, it just makes no sound.
    pub fn set_all_paused(&mut self, paused: bool) -> usize {
        let mut changed = 0;
        for source in &mut self.loops {
            if source.paused != paused {
                source.paused = paused;
                changed += 1;
            }
        }
        changed
    }

    /// Keep entity-attached sources on their entity, and stop the ones whose
    /// entity is gone.
    ///
    /// A source attached to something that no longer exists has no position to
    /// be at. Leaving it playing at the last place the entity stood is the
    /// behaviour nobody wants and everybody has to write around.
    pub fn follow_entities(&mut self, frame: u64, position_of: impl Fn(&str) -> Option<Vec2>) {
        let mut orphaned = Vec::new();
        for source in &mut self.loops {
            let Some(entity) = source.entity.clone() else {
                continue;
            };
            match position_of(&entity) {
                Some(position) => source.position = Some(position),
                None if source.phase != AudioPhase::FadingOut => {
                    orphaned.push(source.handle.clone())
                }
                None => {}
            }
        }
        for handle in orphaned {
            self.stop(&handle, frame);
        }
    }

    fn check(&self, asset: &str, options: &AudioOptions) -> Result<(f64, f64), String> {
        if asset.trim().is_empty() {
            return Err("Audio asset must not be empty.".to_string());
        }
        // An undeclared category would silently use default rules, so a typo
        // ("sfX", "music" vs "bgm") must fail rather than lose its volume/fades.
        if let Some(name) = &options.category
            && !self.config.categories.contains_key(name)
        {
            let declared: Vec<&str> = self.config.categories.keys().map(String::as_str).collect();
            return Err(format!(
                "AUDIO_CATEGORY_UNKNOWN: '{name}' is not declared in project audio.categories (declared: [{}]).",
                declared.join(", ")
            ));
        }
        options.resolve()
    }
}

/// The Play event of a source starting on `frame`.
fn play_event(
    handle: &str,
    asset: &str,
    options: &AudioOptions,
    (volume, speed): (f64, f64),
    (looping, once): (bool, bool),
    frame: u64,
) -> AudioEvent {
    AudioEvent {
        kind: AudioEventKind::Play,
        handle: handle.to_string(),
        asset: asset.to_string(),
        category: options.category.clone(),
        volume,
        speed,
        position: options.position,
        entity: options.entity.clone(),
        pan: options.pan.unwrap_or(0.0),
        looping,
        once,
        frame,
    }
}
