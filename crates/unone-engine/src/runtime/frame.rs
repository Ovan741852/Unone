//! One frame as a transaction. `admit_frame` begins every per-frame scope
//! once each retryable host barrier has passed; the frame then runs the
//! script, physics and pending work, advances, observes and records; and only
//! a frame that got that far commits. Anything left uncommitted rolls back.

use std::time::{Duration, Instant};

#[cfg(feature = "jobs")]
use super::jobs;
#[cfg(feature = "phase-profile")]
use super::phase_profile;
#[cfg(feature = "preview-tools")]
use super::profiling;
#[cfg(feature = "dev-tools")]
use super::script_watchdog;
#[cfg(all(feature = "preview-tools", not(feature = "phase-profile")))]
use super::vm_metrics;
use super::{EngineRuntime, FIXED_DT, InputTick, host_time, recoverable_update_error, script_diagnostic, sprite_resources};
use crate::{
    diagnostics::Diagnostic,
    performance::{FrameCounts, FrameTiming, timed},
    world::WorldSnapshot,
};

/// The scopes a frame has begun. `commit` takes them one by one; whatever is
/// still here when the frame ends early rolls back in the order `drop` states.
struct FrameScopes {
    #[cfg(feature = "phase-profile")]
    phase: Option<phase_profile::TickScope>,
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
    #[cfg(feature = "phase-profile")]
    fn record(&self, phase: phase_profile::Phase, time: Duration) {
        if let Some(scope) = &self.phase {
            scope.record(phase, time);
        }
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

    /// Closes the phase-profile frame of a committed tick.
    fn complete(self) {
        #[cfg(feature = "phase-profile")]
        {
            let mut scopes = self;
            if let Some(scope) = scopes.phase.take() {
                scope.complete();
            }
        }
    }
}

impl EngineRuntime {
    pub(super) fn tick_admitted(
        &mut self,
        data_tick: Option<crate::data_assets::deferred::Tick>,
    ) -> Result<WorldSnapshot, Box<Diagnostic>> {
        self.cells
            .input
            .borrow()
            .physical
            .healthy()
            .map_err(|e| Box::new(Diagnostic::error("INPUT_PHYSICAL_TERMINAL", "Physical input session faulted", e)))?;
        self.cells.host_time.borrow().healthy().map_err(|e| Box::new(script_diagnostic(&self.paths, e)))?;
        let started = Instant::now();
        let mut scopes = self.admit_frame(data_tick)?;
        let allocated_before = self.script.lua.used_memory();
        let script_time = self.run_update(&scopes)?;
        let physics_time = self.step_physics(&scopes)?;
        self.finish_frame_work()?;
        self.advance_frame();
        let (mut snapshot, observe_time) = timed(|| self.observe());
        #[cfg(feature = "phase-profile")]
        scopes.record(phase_profile::Phase::Observe, observe_time);
        self.cache_performance_counts(&snapshot);
        self.record_frame(&snapshot, (script_time, physics_time, observe_time), started, allocated_before);
        scopes.commit().map_err(|e| Box::new(script_diagnostic(&self.paths, e)))?;
        snapshot.physical_input_receipt = self.cells.input.borrow().physical.receipt.clone();
        scopes.complete();
        Ok(snapshot)
    }

    /// Passes the retryable host barriers, then begins the frame's scopes.
    fn admit_frame(&self, data_tick: Option<crate::data_assets::deferred::Tick>) -> Result<FrameScopes, Box<Diagnostic>> {
        let mut scopes = FrameScopes {
            #[cfg(feature = "phase-profile")]
            phase: None,
            image_group: None,
            sprite: None,
            input: None,
            host_time: None,
            data: data_tick,
        };
        // External jobs may still be pending. Keep that preflight retryable
        // before activating the spatial update phase.
        #[cfg(feature = "jobs")]
        if self.systems.is_enabled("jobs") {
            self.cells.jobs.borrow_mut().begin(self.cells.world.borrow().frame).map_err(|e| Box::new(script_diagnostic(&self.paths, e)))?;
        }
        self.cells.spatial.borrow_mut().begin(self.cells.world.borrow().frame).map_err(|e| Box::new(script_diagnostic(&self.paths, e)))?;
        scopes.host_time = Some(
            host_time::TimeScope::begin(&self.cells.host_time, "tick", self.cells.world.borrow().frame)
                .map_err(|e| Box::new(script_diagnostic(&self.paths, e)))?,
        );
        // Input becomes accepted execution only after every retryable host
        // barrier has passed. A pending spatial/job result is not a failed
        // physical-input execution and must leave the staged batch intact.
        scopes.input = Some(InputTick::begin(&self.cells.input));
        scopes.sprite = Some(
            sprite_resources::Tick::begin(&self.cells.sprite_resources, &self.cells.world, &self.cells.input.borrow().pending_presentation)
                .map_err(|e| Box::new(script_diagnostic(&self.paths, e)))?,
        );
        scopes.image_group =
            Some(crate::image_groups::Tick::begin(&self.cells.image_groups, &self.cells.input.borrow().pending_presentation.image_groups));
        #[cfg(feature = "phase-profile")]
        {
            scopes.phase = phase_profile::TickScope::begin(&self.script.lua, self.cells.world.borrow().frame + 1);
        }
        Ok(scopes)
    }

    /// Runs `Game.update` (and due job schedules) under the error policy.
    #[cfg_attr(not(feature = "phase-profile"), allow(unused_variables))]
    fn run_update(&self, scopes: &FrameScopes) -> Result<Duration, Box<Diagnostic>> {
        {
            let mut world = self.cells.world.borrow_mut();
            world.ticking = true;
            let frame = world.frame;
            self.cells.script_profile.borrow_mut().begin_update(frame + 1);
            #[cfg(feature = "audio")]
            if self.systems.is_enabled("audio") {
                world.audio.begin_frame(frame);
            }
        }
        self.step_tweens();
        #[cfg(all(feature = "preview-tools", not(feature = "phase-profile")))]
        let vm_probe = if profiling::state(&self.script.lua).borrow().active {
            Some(
                // SAFETY: this scope ends immediately after update.call, before
                // removing/changing sampler callbacks, including on Lua errors.
                unsafe { vm_metrics::Probe::begin(&self.script.lua) }.map_err(|err| self.abort_spatial(err.to_string()))?,
            )
        } else {
            None
        };
        // The outer error is a host failure (job schedules); the inner one is
        // what escaped Game.update itself.
        let (script, script_time) = timed(|| -> Result<mlua::Result<()>, Box<Diagnostic>> {
            // Dropped before vm_probe finishes, which restores the same slot.
            #[cfg(feature = "dev-tools")]
            let _watch = script_watchdog::watch(&self.script.lua, "Game.update", script_watchdog::limit(&self.config));
            #[cfg(feature = "jobs")]
            if self.systems.is_enabled("jobs") {
                jobs::pump_schedules(&self.script.lua, &self.cells.jobs, &self.script.api)
                    .map_err(|e| Box::new(script_diagnostic(&self.paths, e.to_string())))?;
            }
            Ok(self.script.update_fn.call::<()>((self.script.api.clone(), FIXED_DT)))
        });
        #[cfg(feature = "preview-tools")]
        let update_returned = matches!(script, Ok(Ok(())));
        #[cfg(feature = "phase-profile")]
        scopes.record(phase_profile::Phase::Script, script_time);
        #[cfg(all(feature = "preview-tools", not(feature = "phase-profile")))]
        if let Some(probe) = vm_probe {
            let frame = probe.finish(self.cells.world.borrow().frame + 1, update_returned);
            profiling::state(&self.script.lua).borrow_mut().record_vm(frame);
        }
        #[cfg(feature = "preview-tools")]
        if !update_returned {
            self.script.lua.remove_interrupt();
            profiling::state(&self.script.lua).borrow_mut().active = false;
            self.cells.ui_churn.borrow_mut().stop_window();
        }
        let script = self.apply_error_policy(script);
        if let Err(error) = &script {
            self.abort_frame_work(&error.explanation);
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
        let frame = world.frame + 1;
        for message in world.tweens.take_warnings() {
            self.cells.trace.borrow_mut().push(super::TraceEvent {
                frame,
                event: "tween_warning".into(),
                details: serde_json::json!({"message": message}),
            });
        }
    }

    /// Strict policy: any update error fails the tick. Under
    /// script_errors=continue the rest of that update is skipped and the
    /// frame completes as if it had returned, until too many fail in a row.
    fn apply_error_policy(&self, script: Result<mlua::Result<()>, Box<Diagnostic>>) -> Result<(), Box<Diagnostic>> {
        match script {
            Err(host) => Err(host),
            Ok(Ok(())) => {
                self.cells.errors.borrow_mut().recovered.consecutive_script_errors = 0;
                Ok(())
            }
            Ok(Err(error)) => {
                let diagnostic = Box::new(script_diagnostic(&self.paths, error.to_string()));
                let recoverable = recoverable_update_error(&error, &diagnostic);
                let frame = self.cells.world.borrow().frame + 1;
                self.cells.errors.borrow_mut().recover_script_error(frame, diagnostic, recoverable)
            }
        }
    }

    #[cfg_attr(not(feature = "phase-profile"), allow(unused_variables))]
    fn step_physics(&self, scopes: &FrameScopes) -> Result<Duration, Box<Diagnostic>> {
        let (physics_result, physics_time) = timed(|| -> Result<(), Box<Diagnostic>> {
            #[cfg(feature = "physics2d")]
            if self.systems.is_enabled("physics2d") {
                self.cells.world.borrow_mut().step_physics(FIXED_DT);
            }
            #[cfg(feature = "physics3d")]
            if self.systems.is_enabled("physics3d") {
                let mut world = self.cells.world.borrow_mut();
                let world = &mut *world;
                if let Some(physics) = &mut world.physics3d {
                    physics.step(FIXED_DT, &mut world.entities).map_err(|message| {
                        Box::new(Diagnostic::error("PHYSICS3D_STATE_INVALID", "3D simulation exceeded its numeric bounds", message))
                    })?;
                }
            }
            Ok(())
        });
        #[cfg(feature = "phase-profile")]
        scopes.record(phase_profile::Phase::Physics, physics_time);
        if let Err(error) = &physics_result {
            self.abort_frame_work(&error.explanation);
        }
        physics_result?;
        Ok(physics_time)
    }

    /// A failed update or physics step retires this frame's jobs and spatial work.
    fn abort_frame_work(&self, explanation: &str) {
        #[cfg(feature = "jobs")]
        self.cells.jobs.borrow_mut().fail(explanation.to_string());
        self.cells.spatial.borrow_mut().abort_tick(explanation.to_string());
    }

    /// Retires this frame's spatial work and reports `message`.
    #[cfg(any(feature = "jobs", all(feature = "preview-tools", not(feature = "phase-profile"))))]
    fn abort_spatial(&self, message: String) -> Box<Diagnostic> {
        self.cells.spatial.borrow_mut().abort_tick(message.clone());
        Box::new(script_diagnostic(&self.paths, message))
    }

    /// Finishes this frame's jobs, then its spatial batches. A job failure
    /// retires the spatial work; a spatial failure fails the jobs.
    fn finish_frame_work(&self) -> Result<(), Box<Diagnostic>> {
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
            return Err(Box::new(script_diagnostic(&self.paths, error)));
        }
        Ok(())
    }

    fn advance_frame(&self) {
        {
            let mut world = self.cells.world.borrow_mut();
            // Before the frame advances, so an attached source is observed at
            // the position its entity actually holds this frame.
            #[cfg(feature = "audio")]
            if self.systems.is_enabled("audio") {
                world.follow_audio_entities();
            }
            world.frame += 1;
            world.ticking = false;
            world.time_seconds = world.frame as f64 / 60.0;
            world.fx.advance(FIXED_DT);
            world.tweens.advance_clocks(FIXED_DT);
            let dropped = world.fx.take_warnings();
            if !dropped.is_empty() {
                let frame = world.frame;
                drop(world);
                let mut trace = self.cells.trace.borrow_mut();
                for message in dropped {
                    trace.push(super::TraceEvent { frame, event: "fx_dropped".into(), details: serde_json::json!({"message": message}) });
                }
            }
        }
        {
            let mut world = self.cells.world.borrow_mut();
            let frame = world.frame;
            #[cfg(feature = "audio")]
            if self.systems.is_enabled("audio") {
                world.audio.end_frame(frame);
            }
            #[cfg(feature = "particle")]
            if self.systems.is_enabled("particle") {
                world.particles.advance(frame);
            }
        }
    }

    /// Records the frame's heap, serialization and phase timings, unless an
    /// active profile capture excludes this frame.
    fn record_frame(
        &mut self,
        snapshot: &WorldSnapshot,
        (script, physics, observe): (Duration, Duration, Duration),
        started: Instant,
        allocated_before: usize,
    ) {
        #[cfg(feature = "preview-tools")]
        self.cells.ui_churn.borrow_mut().tick(&snapshot.geometry3d);
        #[cfg(feature = "preview-tools")]
        let record = {
            let p = profiling::state(&self.script.lua);
            let mut p = p.borrow_mut();
            if p.active {
                p.last_frame = snapshot.frame;
            }
            p.id == 0 || p.active
        };
        #[cfg(not(feature = "preview-tools"))]
        let record = true;
        if !record {
            return;
        }
        // Freeze heap and serialization counters with the same frame window.
        self.performance.record_heap_delta(self.script.lua.used_memory().saturating_sub(allocated_before));
        if self.measure_serialization {
            let (bytes, serialize_time) = timed(|| serde_json::to_vec(snapshot).map(|bytes| bytes.len()).unwrap_or(0));
            self.performance.record_serialization(serialize_time, bytes);
        }
        let (total, spans) = {
            let mut profile = self.cells.script_profile.borrow_mut();
            profile.end_frame();
            let total = started.elapsed();
            (total, profile.frame_spans(self.performance.keeps(total)))
        };
        self.performance.record(snapshot.frame, FrameTiming { script, physics, observe, total }, spans);
    }
}

impl EngineRuntime {
    pub fn tick(&mut self) -> Result<WorldSnapshot, Box<Diagnostic>> {
        let data_tick = self.begin_data_tick(self.cells.input.borrow().pending_data_assets.as_deref())?;
        self.tick_admitted(data_tick)
    }

    pub(super) fn cache_performance_counts(&mut self, snapshot: &WorldSnapshot) {
        let instances: usize = snapshot.instances3d.values().map(|b| b.count).sum();
        self.performance_counts = FrameCounts {
            entities: snapshot.entities.len(),
            rigidbodies: snapshot.entities.values().filter(|e| e.rigidbody.is_some()).count()
                + snapshot.physics3d.as_ref().map_or(0, |p| p.bodies.len()),
            ui_nodes: snapshot.ui.as_ref().map_or(0, |t| t.children.len()),
            effects: snapshot.effects.len(),
            particles: snapshot.particles.len(),
            observations: snapshot.observations.len(),
            tweens: snapshot.tweens.as_ref().map_or(0, |tweens| tweens.playing),
            instances,
            instance_bytes: instances * 40,
        };
    }

    pub fn observe(&self) -> WorldSnapshot {
        #[cfg(feature = "phase-profile")]
        let mut snapshot =
            phase_profile::measure(&self.script.lua, phase_profile::Phase::WorldSnapshot, || self.cells.world.borrow().snapshot());
        #[cfg(not(feature = "phase-profile"))]
        let mut snapshot = self.cells.world.borrow().snapshot();
        let host_state = || {
            snapshot.physical_input_receipt = self.cells.input.borrow().physical.receipt.clone();
            snapshot.spatial = self.cells.spatial.borrow().snapshot();
            snapshot.recovered_errors = self.cells.errors.borrow().report();
            #[cfg(feature = "jobs")]
            if self.systems.is_enabled("jobs") {
                snapshot.jobs = Some(self.cells.jobs.borrow().snapshot());
            }
        };
        #[cfg(feature = "phase-profile")]
        phase_profile::measure(&self.script.lua, phase_profile::Phase::ObserveHostState, host_state);
        #[cfg(not(feature = "phase-profile"))]
        {
            let mut host_state = host_state;
            host_state();
        }
        #[cfg(feature = "phase-profile")]
        {
            snapshot.observations = phase_profile::measure(&self.script.lua, phase_profile::Phase::ObservationsClone, || {
                self.cells.observations.borrow().clone()
            });
            snapshot.ui = phase_profile::measure(&self.script.lua, phase_profile::Phase::UiClone, || self.cells.ui.borrow().clone());
        }
        #[cfg(not(feature = "phase-profile"))]
        {
            snapshot.observations = self.cells.observations.borrow().clone();
            // The validated Rust tree has no authored/live Lua aliases. A snapshot
            // retains its immutable generation; writers detach with Arc::make_mut.
            snapshot.ui = self.cells.ui.borrow().clone();
        }
        snapshot
    }
}
