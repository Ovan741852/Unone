//! Fixed-tick ownership and delivery for reusable batched geometry work.
//!
//! The game keeps bodies in indices and submits queries against them; each
//! batch gets a ticket whose result it may take from the next tick on, however
//! early the backend had it. [`SpatialBatches`] says what each operation does
//! in terms of its parts: the indices, the tickets, the turn (which part of a
//! tick it is), the backend, the profile, and the refusals.
use std::time::Instant;

use serde::Serialize;

use super::spatial_metrics::SpatialBindingSample;
use crate::diagnostics::{EngineDiagnostic, InputDiagnostic};
use crate::spatial::{
    SpatialBatch, SpatialBatchResult, SpatialBody, SpatialExecutionProfile, SpatialExecutor, SpatialQuery, validate_batch_detailed,
    validate_bodies_detailed, validate_result_detailed,
};

mod backend;
mod indices;
mod profile;
mod refusal;
#[cfg(test)]
mod tests;
mod tickets;
mod turn;

use backend::Backend;
use indices::Indices;
use profile::Profile;
use refusal::{About, Refusal, Stop};
use tickets::{ManagerTimings, Ticket, Tickets};
use turn::Turn;

const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;

fn elapsed_ms(started: Instant) -> f64 {
    started.elapsed().as_secs_f64() * 1000.0
}

/// One immutable, validated batch for an official host's compute backend.
#[derive(Debug, Clone, Serialize)]
pub struct SpatialTask {
    pub id: u64,
    pub batch: SpatialBatch,
}

/// Numbers indices and tickets, never twice.
#[derive(Clone, Default)]
struct Handles {
    last: u64,
}

impl Handles {
    fn allocate(&mut self) -> Result<u64, Refusal> {
        self.last = self.last.checked_add(1).filter(|id| *id <= MAX_SAFE_INTEGER).ok_or(Refusal::HandleExhausted)?;
        Ok(self.last)
    }
}

/// The game's spatial work: the indices and batch tickets it submits, the
/// backend that runs them between fixed ticks, and the profile.
pub struct SpatialBatches {
    indices: Indices,
    tickets: Tickets,
    handles: Handles,
    turn: Turn,
    backend: Backend,
    profile: Profile,
    /// Whether the game ever used spatial work.
    used: bool,
    /// Observer state: never part of a snapshot or replay digest.
    last_diagnostic: Option<EngineDiagnostic>,
}

impl Default for SpatialBatches {
    fn default() -> Self {
        Self::new()
    }
}

impl SpatialBatches {
    pub fn new() -> Self {
        Self {
            indices: Indices::default(),
            tickets: Tickets::default(),
            handles: Handles::default(),
            turn: Turn::new(),
            backend: Backend::default(),
            profile: Profile::default(),
            used: false,
            last_diagnostic: None,
        }
    }

    /// Reload is transactional: old indices survive, old tickets do not.
    /// Candidates cannot submit work during onReload; their handles commit
    /// only with the candidate, so failed reloads preserve future live handles.
    #[cfg(any(feature = "dev-tools", test))]
    pub fn reload_candidate(&self) -> Self {
        Self {
            indices: self.indices.clone(),
            handles: self.handles.clone(),
            turn: Turn::at_startup(self.turn.frame()),
            backend: self.backend.clone(),
            used: self.used,
            ..Self::new()
        }
    }

    /// Runs an operation; when something stops it, that becomes the last
    /// diagnostic and the caller's message.
    fn attempt<T>(&mut self, operation: &str, about: About, work: impl FnOnce(&mut Self) -> Result<T, Stop>) -> Result<T, String> {
        work(self).map_err(|stop| self.note(operation, about, stop))
    }

    fn note(&mut self, operation: &str, about: About, stop: Stop) -> String {
        let (message, diagnostic) = stop.explain(operation, self.turn.frame(), about);
        self.last_diagnostic = Some(diagnostic);
        message
    }

    /// Notes game data that the API could not read as input.
    pub(crate) fn record_input(&mut self, operation: &str, issue: InputDiagnostic, index: Option<u64>, ticket: Option<u64>) -> String {
        self.note(operation, About::either(index, ticket), issue.into())
    }

    pub(crate) fn record_binding(&mut self, sample: SpatialBindingSample) {
        self.profile.record_binding(sample);
    }
}

/// What the game does.
impl SpatialBatches {
    pub fn create(&mut self, bodies: Vec<SpatialBody>) -> Result<u64, String> {
        self.attempt("spatial.create", About::nothing(), |this| {
            this.turn.require_write()?;
            validate_bodies_detailed(&bodies)?;
            this.indices.require_room(bodies.len())?;
            let id = this.handles.allocate()?;
            this.used = true;
            this.indices.add(id, bodies);
            Ok(id)
        })
    }

    pub fn update(&mut self, id: u64, bodies: Vec<SpatialBody>) -> Result<u64, String> {
        self.attempt("spatial.update", About::index(id), |this| {
            this.turn.require_write()?;
            this.indices.get(id)?;
            validate_bodies_detailed(&bodies)?;
            Ok(u64::from(this.indices.replace(id, bodies)?))
        })
    }

    pub fn destroy(&mut self, id: u64) -> Result<(), String> {
        self.attempt("spatial.destroy", About::index(id), |this| {
            this.turn.require_write()?;
            Ok(this.indices.remove(id)?)
        })
    }

    pub fn submit(&mut self, id: u64, queries: Vec<SpatialQuery>) -> Result<u64, String> {
        self.attempt("spatial.submit", About::nothing(), |this| Ok(this.turn.require_update()?))?;
        self.attempt("spatial.submit", About::index(id), |this| {
            this.turn.require_submission()?;
            this.tickets.require_room()?;
            let index = this.indices.get(id)?;
            let started = Instant::now();
            let batch = index.freeze(queries);
            let snapshot = elapsed_ms(started);
            let started = Instant::now();
            validate_batch_detailed(&batch)?;
            let manager_ms = ManagerTimings { snapshot, validation: elapsed_ms(started), ..Default::default() };
            let digest = index.batch_digest(&batch);
            let id = this.handles.allocate()?;
            let ticket = Ticket::new(this.turn.frame(), batch, digest, manager_ms);
            this.used = true;
            this.profile.record_submission(&ticket);
            this.tickets.add(id, ticket);
            this.turn.submitted();
            Ok(id)
        })
    }

    pub fn take(&mut self, id: u64) -> Result<SpatialBatchResult, String> {
        self.attempt("spatial.take", About::ticket(id), |this| {
            this.turn.require_update()?;
            Ok(this.tickets.take(id)?)
        })
    }

    pub fn cancel(&mut self, id: u64) -> Result<(), String> {
        self.attempt("spatial.cancel", About::ticket(id), |this| {
            this.turn.require_update()?;
            this.tickets.cancel(id)?;
            this.profile.record_cancellation();
            Ok(())
        })
    }
}

/// One fixed tick: begin, finish with every ticket on its way, or fail.
impl SpatialBatches {
    /// Closes the start or onReload phase before the first update or view.
    pub fn loaded(&mut self) {
        self.turn.loaded();
    }

    pub fn begin(&mut self, frame: u64) -> Result<(), String> {
        self.attempt("spatial.begin", About::nothing(), |this| {
            this.turn.require_next(frame)?;
            if this.tickets.pending() > 0 {
                return Err(Refusal::Pending.into());
            }
            this.tickets.deliver(frame);
            this.turn.begin(frame);
            Ok(())
        })
    }

    pub fn finish(&mut self) -> Result<(), String> {
        self.attempt("spatial.finish", About::nothing(), |this| Ok(this.turn.require_update()?))?;
        self.turn.end();
        let dispatched = self.dispatch();
        if let Err(error) = &dispatched {
            self.stop_for_good(error.clone());
        }
        dispatched
    }

    /// Runs what the update submitted, or queues it for the external host.
    /// One failed batch leaves every result unapplied.
    fn dispatch(&mut self) -> Result<(), String> {
        let Backend::Local(executor) = self.backend.clone() else {
            self.tickets.queue_submitted();
            return Ok(());
        };
        let mut done = Vec::new();
        for id in self.tickets.submitted() {
            let run = |this: &mut Self| backend::execute(&executor, this.tickets.get(id).batch());
            done.push((id, self.attempt("spatial.finish", About::ticket(id), run)?));
        }
        for (id, execution) in done {
            self.tickets.complete(id, execution.result, execution.validation_ms);
            self.profile.record_completion(id, self.tickets.get(id), execution.profile, Some(execution.executor_ms));
        }
        Ok(())
    }

    /// A generic failed game tick must not make an unused spatial subsystem
    /// terminal. Once spatial state has been authored, partial Lua/World state
    /// cannot be rolled back and the established fail-closed rule still applies.
    pub fn abort_tick(&mut self, error: String) {
        if self.used {
            self.fail(error);
        } else {
            self.turn.undo();
        }
    }

    pub fn fail(&mut self, error: String) {
        let action = "Inspect the host failure and create a new runtime or successfully reload.";
        let mut diagnostic = EngineDiagnostic::new("SPATIAL_HOST_FAILED", "spatial.fail", &error, "new_session", action);
        diagnostic.context.frame = self.turn.frame();
        self.last_diagnostic = Some(diagnostic);
        self.stop_for_good(error);
    }

    fn stop_for_good(&mut self, error: String) {
        self.profile.record_failure(self.tickets.pending());
        self.turn.fail(error);
        self.tickets.clear();
    }
}

/// What a host does: choose the backend, and complete external work.
impl SpatialBatches {
    pub fn set_executor(&mut self, executor: Box<dyn SpatialExecutor>) -> Result<(), String> {
        self.switch_backend(|| Backend::local(executor))
    }

    pub fn set_external_backend(&mut self, name: String) -> Result<(), String> {
        self.switch_backend(|| Backend::external(name))
    }

    fn switch_backend(&mut self, backend: impl FnOnce() -> Result<Backend, Refusal>) -> Result<(), String> {
        self.attempt("spatial.setBackend", About::nothing(), |this| {
            this.turn.require_alive()?;
            if this.turn.is_updating() || !this.tickets.is_empty() {
                return Err(Refusal::BackendBusy.into());
            }
            this.backend = backend()?;
            this.profile = Profile::default();
            Ok(())
        })
    }

    pub fn drain_tasks(&mut self) -> Vec<SpatialTask> {
        self.tickets.fetch()
    }

    pub fn complete(&mut self, id: u64, result: SpatialBatchResult) -> Result<(), String> {
        self.complete_with_profile(id, result, None)
    }

    pub fn complete_with_profile(
        &mut self,
        id: u64,
        result: SpatialBatchResult,
        profile: Option<SpatialExecutionProfile>,
    ) -> Result<(), String> {
        self.attempt("spatial.complete", About::ticket(id), |this| {
            this.turn.require_alive()?;
            if !this.backend.is_external() || this.turn.is_updating() {
                return Err(Refusal::CompletionOutsideHostPhase.into());
            }
            let batch = this.tickets.awaiting(id)?.batch();
            if let Some(profile) = &profile {
                profile
                    .validate_detailed()
                    .map_err(|issue| Stop::Completion { code: "SPATIAL_PROFILE_INVALID", issue: Box::new(issue) })?;
            }
            let started = Instant::now();
            validate_result_detailed(batch, &result)
                .map_err(|issue| Stop::Completion { code: "SPATIAL_RESULT_INVALID", issue: Box::new(issue) })?;
            this.tickets.complete(id, result, elapsed_ms(started));
            let executor_ms = profile.as_ref().map(|profile| profile.total_ms);
            this.profile.record_completion(id, this.tickets.get(id), profile, executor_ms);
            Ok(())
        })
    }
}

/// Rollback.
impl SpatialBatches {
    /// Spatial work finishes on later ticks, so a game that used it cannot be
    /// checkpointed for rollback yet.
    pub(crate) fn rollback_blocked(&self) -> bool {
        self.used
    }

    /// The last frame begun, which a tick must exceed; a rollback restore puts
    /// it back so the re-simulated ticks may begin those frames again.
    pub(crate) fn frame_mark(&self) -> (u64, bool) {
        self.turn.mark()
    }

    pub(crate) fn restore_frame_mark(&mut self, mark: (u64, bool)) {
        self.turn.restore(mark);
    }
}

/// What the host and tools read.
impl SpatialBatches {
    /// Diagnostics are observer state: never part of a snapshot or replay digest.
    pub fn last_diagnostic(&self) -> Option<EngineDiagnostic> {
        self.last_diagnostic.clone()
    }

    /// Detached, bounded diagnostics. Reading never consumes tickets or changes
    /// execution policy. Timings are intentionally excluded from `snapshot`.
    pub fn profile(&self) -> serde_json::Value {
        self.profile.report(&self.backend)
    }

    /// Canonical inputs describe future observable work without exposing host
    /// scheduling, backend identity, or the timing of an early completion.
    pub fn snapshot(&self) -> Option<serde_json::Value> {
        self.used.then(|| {
            serde_json::json!({
                "sequence": self.handles.last,
                "indices": self.indices.snapshot(),
                "tickets": self.tickets.snapshot(),
            })
        })
    }

    pub fn info(&self) -> serde_json::Value {
        serde_json::json!({
            "api_version": 1,
            "backend": self.backend.name(),
            "external": self.backend.is_external(),
            "delivery": "next_tick",
            "packed_format": "USB1",
            "operations": ["nearest", "overlap_sphere", "sweep_sphere"],
            "indices": self.indices.len(),
            "bodies": self.indices.body_count(),
            "tickets": self.tickets.len(),
            "pending": self.tickets.pending(),
            "fault": self.turn.fault(),
            "limits": {
                "indices": indices::MAX_INDICES,
                "bodies": indices::MAX_BODIES,
                "bodies_per_index": crate::spatial::MAX_BODIES,
                "queries_per_batch": crate::spatial::MAX_QUERIES,
                "hits_per_query": crate::spatial::MAX_HITS,
                "coordinate_abs": crate::spatial::MAX_COORDINATE,
                "submissions_per_tick": turn::MAX_TICK_SUBMISSIONS,
                "tickets": tickets::MAX_TICKETS,
                "safe_integer": MAX_SAFE_INTEGER,
            },
        })
    }
}
