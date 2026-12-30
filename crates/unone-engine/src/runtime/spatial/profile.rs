//! What spatial work cost, since the backend was chosen or the script reloaded.
use serde::Serialize;
use serde_json::json;

use super::{
    MAX_SAFE_INTEGER,
    backend::Backend,
    tickets::{ManagerTimings, Ticket},
};
use crate::runtime::spatial_metrics::{SpatialBindingProfile, SpatialBindingSample};
use crate::spatial::{SpatialExecutionPhases, SpatialExecutionProfile};

#[derive(Default, Serialize)]
struct Totals {
    submitted_batches: u64,
    completed_batches: u64,
    cancelled_tickets: u64,
    failed_batches: u64,
    bodies: u64,
    queries: u64,
    pair_tests_upper_bound: u64,
    returned_hits: u64,
    input_body_bytes: u64,
    upload_bytes: u64,
    readback_bytes: u64,
    manager_ms: ManagerTimings,
    executor_ms: f64,
    executor_phases_ms: SpatialExecutionPhases,
    executor_samples: u64,
    executor_wall_samples: u64,
}

#[derive(Default)]
pub(super) struct Profile {
    totals: Totals,
    last: Option<serde_json::Value>,
    bindings: SpatialBindingProfile,
}

pub(super) fn add_count(total: &mut u64, value: u64) {
    *total = total.saturating_add(value).min(MAX_SAFE_INTEGER);
}

fn add_time(total: &mut f64, value: f64) {
    *total = (*total + value).min(MAX_SAFE_INTEGER as f64);
}

fn add_phase(total: &mut Option<f64>, value: Option<f64>) {
    if let Some(value) = value {
        *total = Some((total.unwrap_or(0.0) + value).min(MAX_SAFE_INTEGER as f64));
    }
}

fn add_phases(totals: &mut SpatialExecutionPhases, phases: &SpatialExecutionPhases) {
    add_phase(&mut totals.preparation, phases.preparation);
    add_phase(&mut totals.queue_wait, phases.queue_wait);
    add_phase(&mut totals.validation, phases.validation);
    add_phase(&mut totals.packing, phases.packing);
    add_phase(&mut totals.upload, phases.upload);
    add_phase(&mut totals.encode_submit, phases.encode_submit);
    add_phase(&mut totals.readback_wait, phases.readback_wait);
    add_phase(&mut totals.decode, phases.decode);
    add_phase(&mut totals.cpu_execute, phases.cpu_execute);
    add_phase(&mut totals.gpu_kernel, phases.gpu_kernel);
}

impl Profile {
    pub(super) fn record_binding(&mut self, sample: SpatialBindingSample) {
        self.bindings.record(sample);
    }

    pub(super) fn record_submission(&mut self, ticket: &Ticket) {
        let (batch, spent) = (ticket.batch(), ticket.manager_ms());
        let totals = &mut self.totals;
        add_count(&mut totals.submitted_batches, 1);
        add_count(&mut totals.bodies, batch.bodies.len() as u64);
        add_count(&mut totals.queries, batch.queries.len() as u64);
        add_count(&mut totals.pair_tests_upper_bound, (batch.bodies.len() * batch.queries.len()) as u64);
        add_count(&mut totals.input_body_bytes, (8 + crate::spatial::PACKED_BODY_BYTES * batch.bodies.len()) as u64);
        add_time(&mut totals.manager_ms.snapshot, spent.snapshot);
        add_time(&mut totals.manager_ms.validation, spent.validation);
    }

    pub(super) fn record_cancellation(&mut self) {
        add_count(&mut self.totals.cancelled_tickets, 1);
    }

    pub(super) fn record_failure(&mut self, batches: usize) {
        add_count(&mut self.totals.failed_batches, batches as u64);
    }

    /// Adds a completed batch and makes it the last. `executor_ms` is `None`
    /// when nobody measured how long it ran.
    pub(super) fn record_completion(
        &mut self,
        id: u64,
        ticket: &Ticket,
        executor: Option<SpatialExecutionProfile>,
        executor_ms: Option<f64>,
    ) {
        let (batch, spent) = (ticket.batch(), ticket.manager_ms());
        let hits = ticket.result().expect("a completion has a result").results.iter().map(|result| result.hits.len() as u64).sum();
        let totals = &mut self.totals;
        add_count(&mut totals.completed_batches, 1);
        add_count(&mut totals.returned_hits, hits);
        add_time(&mut totals.manager_ms.result_validation, spent.result_validation);
        add_time(&mut totals.manager_ms.result_apply, spent.result_apply);
        if let Some(executor_ms) = executor_ms {
            add_time(&mut totals.executor_ms, executor_ms);
            add_count(&mut totals.executor_wall_samples, 1);
        }
        if let Some(sample) = &executor {
            add_count(&mut totals.executor_samples, 1);
            add_count(&mut totals.upload_bytes, sample.upload_bytes);
            add_count(&mut totals.readback_bytes, sample.readback_bytes);
            add_phases(&mut totals.executor_phases_ms, &sample.phases_ms);
        }
        self.last = Some(json!({
            "ticket": id, "version": batch.version,
            "bodies": batch.bodies.len(), "queries": batch.queries.len(),
            "pair_tests_upper_bound": batch.bodies.len() * batch.queries.len(),
            "returned_hits": hits, "manager_ms": spent,
            "executor_ms": executor_ms,
            "executor": executor,
            "executor_unavailable_reason": if executor.is_none() { Some("This executor did not provide phase diagnostics; local executor_ms remains measured when available") } else { None },
        }));
    }

    pub(super) fn report(&self, backend: &Backend) -> serde_json::Value {
        json!({
            "api_version": 1, "backend": backend.name(), "clock": "host_monotonic",
            "scope": "Successful submissions and completed batches since backend selection or successful reload; invalid API attempts excluded. Manager timings exclude Luau conversion. Executor phases are host wall time, may overlap, and are not GPU kernel time. Pair tests are an upper bound, not measured visits. input_body_bytes is equivalent USB1 payload size, not allocation traffic.",
            "limits": { "retained_completed_batches": 1, "counter_max": MAX_SAFE_INTEGER },
            "totals": self.totals, "last": self.last,
            "bindings": self.bindings,
        })
    }
}
