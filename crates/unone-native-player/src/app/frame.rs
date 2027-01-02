//! One display frame: the ticks that are due, sound, pictures and drawing.
use std::time::{Duration, Instant};

use super::{App, Display};
use crate::{R, application, frame_log::{self, Frame}, host::HostLoop};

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
        let steps = self.pace.steps(elapsed, self.game.ticking(&self.settings));
        let measured = self.telemetry.begin(self.game.snapshot().frame);
        let ticking = Instant::now();
        let ran = self.run_ticks(steps, measured)?;
        let ticked = Instant::now();
        self.game.scroll(&mut self.controls, self.display.as_ref().map(Display::view), now)?;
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
        let waited = self.display.as_ref().map(Display::waited).unwrap_or_default();
        if steps > 0 {
            self.lanes.worked(ran, ticked.elapsed().saturating_sub(waited));
        }
        if let Some(display) = &self.display {
            display.note_slow_frame(self.game.snapshot().frame, steps, waited, [ticking, ticked, loaded, sounded]);
        }
        self.log_frame(Frame {
            interval: elapsed, waited, rules: ran, beside,
            tick_wait: ticked - ticking, pictures: loaded - ticked, sound: sounded - loaded, draw: sounded.elapsed(), ..Default::default()
        })?;
        Ok(drawn)
    }

    /// `--frame-log`: writes the frame down with what the game and the renderer say of it.
    pub(super) fn log_frame(&mut self, frame: Frame) -> R<()> {
        let Some(log) = &mut self.frame_log else { return Ok(()) };
        let snapshot = self.game.snapshot();
        let (frame, mark) = (Frame { frame: snapshot.frame, heap: self.game.heap(), rules_worked: self.game.rules_worked(), gpu_ms: self.telemetry.gpu_ms(), ..frame }, snapshot.observations.get(frame_log::MARK));
        match self.display.as_ref().map(|display| &display.renderer) {
            Some(renderer) => log.write(&Frame { draws: renderer.counts().draws, world: renderer.world_share(), gpu_speed: renderer.gpu_speed(), ..frame }, mark, renderer.cpu_phases(), renderer.waited_for()),
            None => log.write(&frame, mark, std::iter::empty(), &[]),
        }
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
        self.controls.show(&mut display.renderer);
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
}
