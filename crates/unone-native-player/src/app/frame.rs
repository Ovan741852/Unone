//! One display frame: the ticks that are due, sound, pictures and drawing.
use std::{sync::LazyLock, time::{Duration, Instant}};

use super::App;
use crate::{R, application, frame_log::{self, Frame}, host::HostLoop, pace::Ticking};

/// What comes of a frame the player tried to draw.
enum Drawn {
    /// The surface was not ready; the next frame tries again.
    Skipped,
    Shown,
}

impl App {
    pub(super) fn on_redraw(&mut self, event_loop: &dyn HostLoop) {
        if self.pace.is_paused() {
            return;
        }
        match self.frame() {
            Err(error) => self.fail(error, event_loop),
            Ok(Drawn::Shown) if application::finish_requested(&self.game.snapshot().application, true, self.settings.headless) => {
                self.quit_request_presented = true;
                self.quit(event_loop);
            }
            Ok(_) if self.telemetry.is_complete(&self.settings) => {
                self.quit(event_loop);
                // winit cannot leave the iOS event loop: a finished measurement or
                // capture run would keep drawing and report again on every frame.
                #[cfg(target_os = "ios")]
                std::process::exit(0);
            }
            Ok(_) => {}
        }
    }

    fn frame(&mut self) -> R<Drawn> {
        #[cfg(target_os = "ios")]
        self.follow_safe_area()?;
        let now = Instant::now();
        let elapsed = self.pace.frame(now);
        let steps = self.pace.steps(elapsed, self.ticking());
        let measured = self.telemetry.begin(self.game.snapshot().frame);
        let ticking = Instant::now();
        let ran = self.run_ticks(steps, measured)?;
        let ticked = Instant::now();
        let beside = steps > 0 && !self.game.snapshot().application.quit_requested && self.lanes.go_beside();
        if beside {
            self.begin_tick(true)?;
        } else if !self.game.is_ticking() {
            self.sync_pictures()?;
        }
        let loaded = Instant::now();
        self.audio.sync(self.game.snapshot());
        let sounded = Instant::now();
        self.unsupported.note(self.game.snapshot());
        let drawn = self.present(elapsed, measured)?;
        let waited = self.waited();
        if steps > 0 {
            self.lanes.worked(ran, ticked.elapsed().saturating_sub(waited));
        }
        self.note_slow_frame(steps, waited, [ticking, ticked, loaded, sounded]);
        self.log_frame(Frame {
            interval: elapsed, waited, rules: ran, beside,
            tick_wait: ticked - ticking, pictures: loaded - ticked, sound: sounded - loaded, draw: sounded.elapsed(),
            ..Default::default()
        })?;
        Ok(drawn)
    }

    /// `--frame-log`: writes the frame down with what the game and the renderer say of it.
    pub(super) fn log_frame(&mut self, frame: Frame) -> R<()> {
        let Some(log) = &mut self.frame_log else { return Ok(()) };
        let snapshot = self.game.snapshot();
        let (frame, mark) = (Frame { frame: snapshot.frame, heap: self.game.heap(), rules_worked: self.game.rules_worked(), gpu_ms: self.telemetry.gpu_ms(), ..frame }, snapshot.observations.get(frame_log::MARK));
        match self.display.as_ref().map(|display| &display.renderer) {
            Some(renderer) => log.write(&Frame { draws: renderer.counts().draws, ..frame }, mark, renderer.cpu_phases(), renderer.waited_for()),
            None => log.write(&frame, mark, std::iter::empty(), &[]),
        }
    }

    /// How long the last drawing waited for the display, which is not work.
    fn waited(&self) -> Duration {
        let phases = self.display.iter().flat_map(|display| display.renderer.cpu_phases());
        Duration::from_secs_f64(phases.filter(|(name, _)| *name == "acquire").map(|(_, ms)| ms / 1000.).sum())
    }

    /// The UIKit safe rectangle can change while the drawable keeps the same size.
    #[cfg(target_os = "ios")]
    fn follow_safe_area(&mut self) -> R<()> {
        if self.game.is_replay() {
            return Ok(());
        }
        let Some(safe) = self.display.as_ref().and_then(|display| display.window.system_safe_area()) else { return Ok(()) };
        if self.settings.host_safe_area != Some(safe) {
            self.game.set_safe_area(safe)?;
            self.settings.host_safe_area = Some(safe);
        }
        Ok(())
    }

    fn ticking(&self) -> Ticking {
        let ending = self.game.snapshot().application.quit_requested;
        if self.settings.freeze_simulation || ending || self.game.awaits_presentation() {
            Ticking::Held
        } else if self.settings.fixed_tick {
            Ticking::EachFrame
        } else {
            Ticking::RealTime
        }
    }

    /// Advances `steps` ticks, stopping early once the game asks to quit, and says how long they ran. The first of them
    /// may have run beside the last drawing.
    fn run_ticks(&mut self, steps: usize, measured: bool) -> R<Duration> {
        let mut ran = Duration::ZERO;
        for step in 0..steps {
            if !self.game.is_ticking() {
                // Only the last tick of a frame is seen: the game may leave out the drawing of those before it.
                self.begin_tick(step + 1 == steps)?;
            }
            let took = self.settle()?.unwrap_or_default();
            ran += took;
            if measured {
                self.telemetry.ticked(took);
            }
            if self.game.snapshot().application.quit_requested {
                break;
            }
        }
        Ok(ran)
    }

    /// Draws the game and, when that reaches the screen, counts, captures and measures the frame.
    fn present(&mut self, elapsed: Duration, measured: bool) -> R<Drawn> {
        let submitting = Instant::now();
        let display = self.display.as_mut().expect("only a window redraws");
        display.renderer.mouse_at(self.controls.mouse());
        if !self.game.draw(&mut display.renderer)? {
            return Ok(Drawn::Skipped);
        }
        display.show_pointer(!display.renderer.replaces_pointer());
        let renderer = &mut display.renderer;
        self.game.presented();
        self.telemetry.shown(&self.game.package().digest, renderer);
        self.captures.take(&self.settings, self.telemetry.drawn(), renderer)?;
        if measured {
            self.telemetry.measure(elapsed, submitting, renderer);
        }
        Ok(Drawn::Shown)
    }

    /// With UNONE_SLOW_FRAME_MS set, say where a frame that worked longer spent its time.
    fn note_slow_frame(&self, steps: usize, waited: Duration, [ticking, ticked, loaded, sounded]: [Instant; 4]) {
        static LIMIT: LazyLock<Option<f64>> = LazyLock::new(|| std::env::var("UNONE_SLOW_FRAME_MS").ok()?.parse().ok());
        let ms = |from: Instant, to: Instant| (to - from).as_secs_f64() * 1000.;
        let Some(limit) = *LIMIT else { return };
        let now = Instant::now();
        let work = ms(ticking, now) - waited.as_secs_f64() * 1000.;
        if work < limit {
            return;
        }
        let phases: Vec<String> = self.display.iter().flat_map(|display| display.renderer.cpu_phases())
            .filter(|(_, ms)| *ms >= 0.5).map(|(name, ms)| format!("{name}={ms:.1}")).collect();
        println!("UNONE_SLOW_FRAME frame={} work={work:.1} ticks={steps} tick={:.1} audio={:.1} textures={:.1} draw={:.1} [{}]",
            self.game.snapshot().frame, ms(ticking, ticked), ms(loaded, sounded), ms(ticked, loaded), ms(sounded, now), phases.join(" "));
    }
}
