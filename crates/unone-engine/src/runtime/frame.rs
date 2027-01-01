//! One frame as a transaction. [`Frame::begin`] opens every per-frame scope
//! once each retryable host barrier has passed; the frame then runs the
//! script, physics and pending work, advances, observes and records; and only
//! a frame that got that far commits. Anything left uncommitted rolls back.
//! The steps and their order are in [`EngineRuntime::tick_admitted`].

use std::time::{Duration, Instant};

#[cfg(feature = "jobs")]
use super::jobs;
#[cfg(feature = "preview-tools")]
use super::profiling;
#[cfg(feature = "phase-profile")]
use super::profiling::phases::{self, Phase};
use super::{
    EngineRuntime, FIXED_DT, cells::ApiState, host_time, input::InputTick, measurements::FrameParts, recoverable_update_error,
    script::Script, script_diagnostic, sprite_resources,
};
use crate::{diagnostics::Diagnostic, performance::timed, project_paths::ProjectPaths, systems::SystemSettings, world::WorldSnapshot};

/// The scopes a frame has begun. `commit` takes them one by one; whatever is
/// still here when the frame ends early rolls back in the order `drop` states.
struct FrameScopes {
    #[cfg(feature = "phase-profile")]
    phase: Option<phases::TickScope>,
    image_group: Option<crate::image_groups::Tick>,
    sprite: Option<sprite_resources::Tick>,
    input: Option<InputTick>,
    host_time: Option<host_time::TimeScope>,
    /// The on-demand data delivery the host admitted for this frame.
    data: Option<crate::data_assets::deferred::Tick>,
}

impl Drop for FrameScopes {
    fn drop(&mut self) {
        // The reverse of the order the frame began them; the data delivery,
        // admitted before the frame, last.
        #[cfg(feature = "phase-profile")]
        drop(self.phase.take());
        drop(self.image_group.take());
        drop(self.sprite.take());
        drop(self.input.take());
        drop(self.host_time.take());
        drop(self.data.take());
    }
}

impl FrameScopes {
    /// Every cell is named, so a new one has to be placed: undone by a scope
    /// when the frame fails, or left out with the reason.
    fn begin(cells: &ApiState, script: &Script, data: Option<crate::data_assets::deferred::Tick>) -> Result<Self, String> {
        let ApiState {
            host_time,
            input,
            sprite_resources,
            image_groups,
            world,
            // Its on-demand delivery is `data`.
            data_assets: _,
            // `abort_work` retires what a failed frame left in these.
            spatial: _,
            #[cfg(feature = "jobs")]
                jobs: _,
            // Not undone: what the game did here before it failed stays, as
            // what it did to the world does.
            random: _,
            observations: _,
            ui: _,
            save_payload: _,
            trace: _,
            script_profile: _,
            errors: _,
            #[cfg(feature = "preview-tools")]
                ui_churn: _,
            #[cfg(feature = "preview-tools")]
                debug_tools: _,
            // Fixed after load, set by the host, or only nonzero inside a UI
            // view callback.
            ui_viewport: _,
            runtime_packages: _,
            pure_view: _,
        } = cells;
        let mut scopes = FrameScopes {
            #[cfg(feature = "phase-profile")]
            phase: None,
            image_group: None,
            sprite: None,
            input: None,
            host_time: None,
            data,
        };
        scopes.host_time = Some(host_time::TimeScope::begin(host_time, "tick", cells.frame())?);
        // Input becomes accepted execution only after every retryable host
        // barrier has passed. A pending spatial/job result is not a failed
        // physical-input execution and must leave the staged batch intact.
        scopes.input = Some(InputTick::begin(input));
        let receipts = input.borrow().pending_presentation().clone();
        scopes.sprite = Some(sprite_resources::Tick::begin(sprite_resources, world, &receipts)?);
        scopes.image_group = Some(crate::image_groups::Tick::begin(image_groups, &receipts.image_groups));
        #[cfg(feature = "phase-profile")]
        {
            scopes.phase = phases::TickScope::begin(script.lua(), cells.frame() + 1);
        }
        #[cfg(not(feature = "phase-profile"))]
        let _ = script;
        Ok(scopes)
    }

    /// Commits host time first: if that fails, nothing else commits.
    fn commit(&mut self) -> Result<(), String> {
        if let Some(scope) = self.host_time.take() {
            scope.commit()?;
        }
        if let Some(tick) = self.input.take() {
            tick.commit();
        }
        if let Some(tick) = self.sprite.take() {
            tick.commit();
        }
        if let Some(tick) = self.image_group.take() {
            tick.commit();
        }
        if let Some(tick) = self.data.take() {
            tick.commit();
        }
        Ok(())
    }
}

/// A frame on its way: what it works on and the scopes it has open.
struct Frame<'a> {
    cells: &'a ApiState,
    script: &'a Script,
    systems: &'a SystemSettings,
    paths: &'a ProjectPaths,
    scopes: FrameScopes,
}

impl<'a> Frame<'a> {
    /// Passes the retryable host barriers, then begins the frame's scopes.
    fn begin(
        cells: &'a ApiState,
        script: &'a Script,
        systems: &'a SystemSettings,
        paths: &'a ProjectPaths,
        data: Option<crate::data_assets::deferred::Tick>,
    ) -> Result<Self, Box<Diagnostic>> {
        let failed = |message: String| Box::new(script_diagnostic(paths, message));
        let frame = cells.frame();
        // External jobs may still be pending. Keep that preflight retryable
        // before activating the spatial update phase.
        #[cfg(feature = "jobs")]
        if systems.is_enabled("jobs") {
            cells.jobs.borrow_mut().begin(frame).map_err(failed)?;
        }
        cells.spatial.borrow_mut().begin(frame).map_err(failed)?;
        let scopes = FrameScopes::begin(cells, script, data).map_err(failed)?;
        Ok(Self { cells, script, systems, paths, scopes })
    }

    fn error(&self, message: impl ToString) -> Box<Diagnostic> {
        Box::new(script_diagnostic(self.paths, message.to_string()))
    }

    #[cfg(feature = "phase-profile")]
    fn record(&self, phase: Phase, time: Duration) {
        if let Some(scope) = &self.scopes.phase {
            scope.record(phase, time);
        }
    }

    /// Opens the update: this tick's clock, tweens and sounds, before the game runs.
    fn open_update(&self) {
        {
            let mut world = self.cells.world.borrow_mut();
            world.clock.begin_tick();
            let frame = world.clock.frame();
            self.cells.script_profile.borrow_mut().begin_update(frame + 1);
            #[cfg(feature = "audio")]
            if self.systems.is_enabled("audio") {
                world.audio.begin_frame(frame);
            }
        }
        self.step_tweens();
    }

    /// Tells the game that the player left or is back. Each call has the error policy of an update to itself, so that one
    /// that fails takes neither the other nor this tick's update with it. Says how long they ran.
    fn tell_visibility(&self) -> Result<Duration, Box<Diagnostic>> {
        let (hide, show) = self.cells.input.borrow().visibility_calls();
        let (told, time) = timed(|| {
            if hide {
                self.script.on_hide().or_else(|error| self.forgive(&error))?;
            }
            show.map_or(Ok(()), |away| self.script.on_show(away).or_else(|error| self.forgive(&error)))
        });
        told.inspect_err(|error: &Box<Diagnostic>| self.abort_work(&error.explanation))?;
        Ok(time)
    }

    /// Runs `Game.onHide` and `Game.onShow` where they are due, then `Game.update` (and due job schedules), under the
    /// error policy.
    fn update(&self) -> Result<Duration, Box<Diagnostic>> {
        self.open_update();
        let told = self.tell_visibility()?;
        #[cfg(all(feature = "preview-tools", not(feature = "phase-profile")))]
        let vm_probe = if profiling::state(self.script.lua()).borrow().is_active() {
            // SAFETY: this scope ends immediately after update.call, before
            // removing/changing sampler callbacks, including on Lua errors.
            let probe = unsafe { profiling::vm_metrics::Probe::begin(self.script.lua()) };
            Some(probe.map_err(|err| self.abort_spatial(err.to_string()))?)
        } else {
            None
        };
        // The outer error is a host failure (job schedules); the inner one is
        // what escaped Game.update itself.
        let (script, script_time) = timed(|| -> Result<mlua::Result<()>, Box<Diagnostic>> {
            // Dropped before vm_probe finishes, which restores the same slot.
            let _watch = self.script.watch("Game.update");
            #[cfg(feature = "jobs")]
            if self.systems.is_enabled("jobs") {
                jobs::pump_schedules(self.script.lua(), &self.cells.jobs, self.script.api()).map_err(|e| self.error(e))?;
            }
            Ok(self.script.update())
        });
        let script_time = told + script_time;
        #[cfg(feature = "phase-profile")]
        self.record(Phase::Script, script_time);
        #[cfg(feature = "preview-tools")]
        {
            let returned = matches!(script, Ok(Ok(())));
            #[cfg(not(feature = "phase-profile"))]
            if let Some(probe) = vm_probe {
                let frame = probe.finish(self.cells.frame() + 1, returned);
                profiling::state(self.script.lua()).borrow_mut().record_vm(frame);
            }
            if !returned {
                profiling::stop(self.script.lua());
                self.cells.ui_churn.borrow_mut().stop_window();
            }
        }
        let script = self.apply_error_policy(script);
        if let Err(error) = &script {
            self.abort_work(&error.explanation);
        }
        script?;
        Ok(script_time)
    }

    /// Moves the tweens to this frame, so the update reads what the frame shows. Their time is a span of its own beside
    /// the game's, in frames that have any.
    fn step_tweens(&self) {
        const SPAN: &str = "engine.tween";
        let mut world = self.cells.world.borrow_mut();
        if world.tweens.is_idle() {
            return;
        }
        self.cells.script_profile.borrow_mut().enter(SPAN);
        let ((), elapsed) = timed(|| world.step_tweens());
        self.cells.script_profile.borrow_mut().span(SPAN, elapsed, 0);
        let frame = world.clock.frame() + 1;
        self.cells.note_each(frame, "tween_warning", world.tweens.take_warnings());
    }

    /// Strict policy: any update error fails the tick. Under
    /// script_errors=continue the rest of that update is skipped and the
    /// frame completes as if it had returned, until too many fail in a row.
    fn apply_error_policy(&self, script: Result<mlua::Result<()>, Box<Diagnostic>>) -> Result<(), Box<Diagnostic>> {
        match script {
            Err(host) => Err(host),
            Ok(Ok(())) => {
                self.cells.errors.borrow_mut().update_returned();
                Ok(())
            }
            Ok(Err(error)) => self.forgive(&error),
        }
    }

    /// Goes on after what the game's script raised, where the policy says so.
    fn forgive(&self, error: &mlua::Error) -> Result<(), Box<Diagnostic>> {
        let diagnostic = self.error(error);
        let recoverable = recoverable_update_error(error, &diagnostic);
        self.cells.errors.borrow_mut().recover_script_error(self.cells.frame() + 1, diagnostic, recoverable)
    }

    fn step_physics(&self) -> Result<Duration, Box<Diagnostic>> {
        let (physics_result, physics_time) = timed(|| -> Result<(), Box<Diagnostic>> {
            #[cfg(feature = "physics2d")]
            if self.systems.is_enabled("physics2d") {
                self.cells.world.borrow_mut().step_physics(FIXED_DT);
            }
            #[cfg(feature = "physics3d")]
            if self.systems.is_enabled("physics3d") {
                self.cells.world.borrow_mut().step_bodies(FIXED_DT).map_err(|message| {
                    Box::new(Diagnostic::error("PHYSICS3D_STATE_INVALID", "3D simulation exceeded its numeric bounds", message))
                })?;
            }
            Ok(())
        });
        #[cfg(feature = "phase-profile")]
        self.record(Phase::Physics, physics_time);
        if let Err(error) = &physics_result {
            self.abort_work(&error.explanation);
        }
        physics_result?;
        Ok(physics_time)
    }

    /// A failed update or physics step retires this frame's jobs and spatial work.
    fn abort_work(&self, explanation: &str) {
        #[cfg(feature = "jobs")]
        self.cells.jobs.borrow_mut().fail(explanation.to_string());
        self.cells.spatial.borrow_mut().abort_tick(explanation.to_string());
    }

    /// Retires this frame's spatial work and reports `message`.
    #[cfg(any(feature = "jobs", all(feature = "preview-tools", not(feature = "phase-profile"))))]
    fn abort_spatial(&self, message: String) -> Box<Diagnostic> {
        self.cells.spatial.borrow_mut().abort_tick(message.clone());
        self.error(message)
    }

    /// Finishes this frame's jobs, then its spatial batches. A job failure
    /// retires the spatial work; a spatial failure fails the jobs.
    fn finish_work(&self) -> Result<(), Box<Diagnostic>> {
        #[cfg(feature = "jobs")]
        if self.systems.is_enabled("jobs") {
            self.cells.jobs.borrow_mut().finish().map_err(|message| self.abort_spatial(message))?;
        }
        let spatial_result = self.cells.spatial.borrow_mut().finish();
        if let Err(error) = spatial_result {
            #[cfg(feature = "jobs")]
            self.cells.jobs.borrow_mut().fail(error.clone());
            // finish already retired work and retained its detailed terminal
            // diagnostic. Do not overwrite it with a generic host failure.
            return Err(self.error(error));
        }
        Ok(())
    }

    /// Moves the world to the next frame.
    fn advance(&self) {
        let mut world = self.cells.world.borrow_mut();
        // Before the frame advances, so an attached source is observed at
        // the position its entity actually holds this frame.
        #[cfg(feature = "audio")]
        if self.systems.is_enabled("audio") {
            world.follow_audio_entities();
        }
        world.clock.advance();
        world.fx.advance(FIXED_DT);
        world.tweens.advance_clocks(FIXED_DT);
        let frame = world.clock.frame();
        self.cells.note_each(frame, "fx_dropped", world.fx.take_warnings());
        self.cells.note_each(frame, "shader_look_undeclared", world.shader_materials.take_warnings());
        #[cfg(feature = "audio")]
        if self.systems.is_enabled("audio") {
            world.audio.end_frame(frame);
        }
        #[cfg(feature = "particle")]
        if self.systems.is_enabled("particle") {
            world.particles.advance(frame);
        }
    }

    fn commit(&mut self) -> Result<(), Box<Diagnostic>> {
        self.scopes.commit().map_err(|e| self.error(e))
    }

    /// Closes the phase-profile frame of a committed tick.
    fn complete(self) {
        #[cfg(feature = "phase-profile")]
        {
            let mut frame = self;
            if let Some(scope) = frame.scopes.phase.take() {
                scope.complete();
            }
        }
    }
}

impl EngineRuntime {
    pub fn tick(&mut self) -> Result<WorldSnapshot, Box<Diagnostic>> {
        let data_tick = self.begin_pending_data()?;
        self.tick_admitted(data_tick)
    }

    pub(super) fn tick_admitted(
        &mut self,
        data_tick: Option<crate::data_assets::deferred::Tick>,
    ) -> Result<WorldSnapshot, Box<Diagnostic>> {
        self.cells
            .input
            .borrow()
            .physical()
            .healthy()
            .map_err(|e| Box::new(Diagnostic::error("INPUT_PHYSICAL_TERMINAL", "Physical input session faulted", e)))?;
        self.cells.host_time.borrow().healthy().map_err(|e| self.script_error(e))?;
        let started = Instant::now();
        let mut frame = Frame::begin(&self.cells, &self.script, &self.systems, &self.paths, data_tick)?;
        let heap_before = self.script.heap().bytes();
        let script = frame.update()?;
        let physics = frame.step_physics()?;
        frame.finish_work()?;
        frame.advance();
        let (mut snapshot, observe) = timed(|| self.observe());
        #[cfg(feature = "phase-profile")]
        frame.record(Phase::Observe, observe);
        self.measurements.count(&snapshot);
        self.measurements.record(&snapshot, &self.cells, &self.script, FrameParts { started, heap_before, script, physics, observe });
        frame.commit()?;
        snapshot.physical_input_receipt = self.cells.input.borrow().physical().receipt();
        frame.complete();
        Ok(snapshot)
    }

    pub fn observe(&self) -> WorldSnapshot {
        let mut snapshot = self.observe_part(ObservedPart::World, || self.cells.world.borrow().snapshot());
        self.observe_part(ObservedPart::HostState, || {
            snapshot.physical_input_receipt = self.cells.input.borrow().physical().receipt();
            snapshot.spatial = self.cells.spatial.borrow().snapshot();
            snapshot.recovered_errors = self.cells.errors.borrow().report();
            #[cfg(feature = "jobs")]
            if self.systems.is_enabled("jobs") {
                snapshot.jobs = Some(self.cells.jobs.borrow().snapshot());
            }
        });
        snapshot.observations = self.observe_part(ObservedPart::Observations, || self.cells.observations.borrow().clone());
        // The validated Rust tree has no authored/live Lua aliases. A snapshot
        // retains its immutable generation; writers detach with Arc::make_mut.
        snapshot.ui = self.observe_part(ObservedPart::Ui, || self.cells.ui.borrow().clone());
        snapshot
    }

    /// Runs `work`; a phase-profile build also measures it.
    #[cfg(feature = "phase-profile")]
    fn observe_part<T>(&self, part: ObservedPart, work: impl FnOnce() -> T) -> T {
        let phase = match part {
            ObservedPart::World => Phase::WorldSnapshot,
            ObservedPart::HostState => Phase::ObserveHostState,
            ObservedPart::Observations => Phase::ObservationsClone,
            ObservedPart::Ui => Phase::UiClone,
        };
        phases::measure(self.script.lua(), phase, work)
    }

    #[cfg(not(feature = "phase-profile"))]
    fn observe_part<T>(&self, _part: ObservedPart, work: impl FnOnce() -> T) -> T {
        work()
    }
}

enum ObservedPart {
    World,
    HostState,
    Observations,
    Ui,
}
