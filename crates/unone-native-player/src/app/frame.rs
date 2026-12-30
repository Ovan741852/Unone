//! One display frame: the ticks that are due, sound, pictures and drawing.
use std::{sync::LazyLock, time::{Duration, Instant}};

use super::App;
use crate::{R, application, host::HostLoop, pace::Ticking};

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
        self.run_ticks(steps, measured)?;
        let ticked = Instant::now();
        self.audio.sync(self.game.snapshot());
        let sounded = Instant::now();
        self.unsupported.note(self.game.snapshot());
        self.sync_pictures()?;
        let loaded = Instant::now();
        let drawn = self.present(elapsed, measured)?;
        self.note_slow_frame(steps, [ticking, ticked, sounded, loaded]);
        Ok(drawn)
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

    /// Advance `steps` ticks, stopping early once the game asks to quit.
    fn run_ticks(&mut self, steps: usize, measured: bool) -> R<()> {
        for step in 0..steps {
            let ticking = Instant::now();
            // Only the last tick of a frame is seen: the game may leave out the drawing of those before it.
            unone_engine::set_host_presenting(step + 1 == steps);
            let advanced = self.advance_tick();
            unone_engine::set_host_presenting(true);
            advanced?;
            if measured {
                self.telemetry.ticked(ticking.elapsed());
            }
            if self.game.snapshot().application.quit_requested {
                break;
            }
        }
        Ok(())
    }

    /// Draws the game and, when that reaches the screen, counts, captures and measures the frame.
    fn present(&mut self, elapsed: Duration, measured: bool) -> R<Drawn> {
        let submitting = Instant::now();
        let renderer = &mut self.display.as_mut().expect("only a window redraws").renderer;
        if !self.game.draw(renderer)? {
            return Ok(Drawn::Skipped);
        }
        self.game.presented();
        self.telemetry.shown(&self.game.package().digest, renderer);
        self.captures.take(&self.settings, self.telemetry.drawn(), renderer)?;
        if measured {
            self.telemetry.measure(elapsed, submitting, renderer);
        }
        Ok(Drawn::Shown)
    }

    /// With UNONE_SLOW_FRAME_MS set, say where a frame that worked longer spent its time.
    /// Waiting for the display (acquire) is not work.
    fn note_slow_frame(&self, steps: usize, [ticking, ticked, sounded, loaded]: [Instant; 4]) {
        static LIMIT: LazyLock<Option<f64>> = LazyLock::new(|| std::env::var("UNONE_SLOW_FRAME_MS").ok()?.parse().ok());
        let ms = |from: Instant, to: Instant| (to - from).as_secs_f64() * 1000.;
        let Some(limit) = *LIMIT else { return };
        let now = Instant::now();
        let phases: Vec<_> = self.display.iter().flat_map(|display| display.renderer.cpu_phases()).collect();
        let waited: f64 = phases.iter().filter(|(name, _)| *name == "acquire").map(|(_, ms)| ms).sum();
        let work = ms(ticking, now) - waited;
        if work < limit {
            return;
        }
        let phases: Vec<String> = phases.iter()
            .filter(|(_, ms)| *ms >= 0.5).map(|(name, ms)| format!("{name}={ms:.1}")).collect();
        println!("UNONE_SLOW_FRAME frame={} work={work:.1} ticks={steps} tick={:.1} audio={:.1} textures={:.1} draw={:.1} [{}]",
            self.game.snapshot().frame, ms(ticking, ticked), ms(ticked, sounded), ms(sounded, loaded), ms(loaded, now), phases.join(" "));
    }
}
