use super::{indices::MAX_INDICES, turn::MAX_TICK_SUBMISSIONS, *};
use crate::spatial::{CpuSpatialExecutor, SpatialExecutionPhases};

fn body(id: u32, x: f32) -> SpatialBody {
    SpatialBody { id, position: [x, 0.0, 0.0], radius: 1.0, category: 1, previous_position: None }
}

fn nearest() -> SpatialQuery {
    SpatialQuery::Nearest { point: [0.0; 3], max_distance: 100.0, mask: u32::MAX, exclude_id: None }
}

#[test]
fn structured_input_facts_are_one_based_atomic_and_detached_from_state() {
    let mut jobs = SpatialBatches::new();
    let id = jobs.create(vec![body(3, 0.0)]).unwrap();
    let snapshot = jobs.snapshot();
    let profile = jobs.profile();
    let mut invalid = body(4, 0.0);
    invalid.radius = f32::NAN;
    assert_eq!(jobs.update(id, vec![invalid]).unwrap_err(), "bodies[1].radius must be finite and in 0..=1000000");
    let diagnostic = jobs.last_diagnostic().unwrap();
    assert_eq!(diagnostic.code, "SPATIAL_INPUT_INVALID");
    assert_eq!(diagnostic.operation, "spatial.update");
    assert_eq!(diagnostic.path.as_deref(), Some("bodies[1].radius"));
    assert_eq!(diagnostic.actual, Some(serde_json::json!("NaN")));
    assert_eq!(diagnostic.expected.as_ref().unwrap()["min"], 0);
    assert_eq!(diagnostic.context.index, Some(id));
    assert_eq!(diagnostic.recovery.retry, "after_correction");
    assert!(diagnostic.recoverable && !diagnostic.terminal);
    assert_eq!(snapshot, jobs.snapshot());
    assert_eq!(profile, jobs.profile());
    let mut detached = jobs.last_diagnostic().unwrap();
    detached.code = "caller mutation".into();
    assert_eq!(jobs.last_diagnostic().unwrap(), diagnostic);
    jobs.update(id, vec![body(5, 0.0)]).unwrap();
    assert_eq!(jobs.last_diagnostic().unwrap(), diagnostic);
}

#[test]
fn lifecycle_diagnostics_distinguish_next_tick_and_unknown_ticket() {
    let mut jobs = SpatialBatches::new();
    let index = jobs.create(vec![body(3, 0.0)]).unwrap();
    jobs.begin(10).unwrap();
    let ticket = jobs.submit(index, vec![nearest()]).unwrap();
    assert_eq!(jobs.take(ticket).unwrap_err(), "SPATIAL_RESULT_NEXT_TICK");
    let early = jobs.last_diagnostic().unwrap();
    assert_eq!(early.context.frame, 10);
    assert_eq!(early.context.ticket, Some(ticket));
    assert_eq!(early.recovery.retry, "next_tick");
    jobs.finish().unwrap();
    jobs.begin(11).unwrap();
    jobs.take(ticket).unwrap();
    assert_eq!(jobs.last_diagnostic().unwrap(), early);
    assert_eq!(jobs.take(ticket).unwrap_err(), "SPATIAL_TICKET_UNKNOWN");
    let consumed = jobs.last_diagnostic().unwrap();
    assert_eq!(consumed.path.as_deref(), Some("ticket"));
    assert_eq!(consumed.actual, Some(serde_json::json!(ticket)));
    assert_eq!(consumed.context.frame, 11);
    assert_eq!(consumed.recovery.retry, "after_correction");
}

#[test]
fn unrelated_tick_failure_keeps_unused_spatial_retryable_but_authored_state_is_terminal() {
    let mut jobs = SpatialBatches::new();
    jobs.loaded();
    jobs.begin(0).unwrap();
    jobs.abort_tick("unrelated script error".into());
    assert!(jobs.snapshot().is_none());
    assert!(jobs.last_diagnostic().is_none());
    jobs.begin(0).unwrap();
    jobs.finish().unwrap();
    jobs.begin(1).unwrap();
    jobs.abort_tick("later unrelated script error".into());
    jobs.begin(1).unwrap();
    jobs.create(Vec::new()).unwrap();
    jobs.abort_tick("error after spatial mutation".into());
    assert!(jobs.begin(1).unwrap_err().contains("SPATIAL_FAILED"));

    let mut host_failed = SpatialBatches::new();
    host_failed.fail("explicit host failure".into());
    assert!(host_failed.begin(0).unwrap_err().contains("SPATIAL_FAILED"));
}

#[test]
fn host_result_and_profile_diagnostics_preserve_the_pending_completion() {
    let mut jobs = SpatialBatches::new();
    jobs.set_external_backend("test-gpu".into()).unwrap();
    let index = jobs.create(vec![body(3, 0.0)]).unwrap();
    jobs.begin(10).unwrap();
    let ticket = jobs.submit(index, vec![nearest()]).unwrap();
    jobs.finish().unwrap();
    let task = jobs.drain_tasks().pop().unwrap();
    let result = CpuSpatialExecutor.execute(&task.batch).unwrap();
    let before = jobs.snapshot();
    let profile_before = jobs.profile();
    let mut invalid = result.clone();
    invalid.version += 1;
    assert_eq!(jobs.complete(ticket, invalid).unwrap_err(), "spatial result version does not match the batch");
    let diagnostic = jobs.last_diagnostic().unwrap();
    assert_eq!(diagnostic.code, "SPATIAL_RESULT_INVALID");
    assert_eq!(diagnostic.path.as_deref(), Some("result.version"));
    assert_eq!(diagnostic.actual, Some(serde_json::json!(task.batch.version + 1)));
    assert_eq!(diagnostic.expected, Some(serde_json::json!(task.batch.version)));
    let profile = SpatialExecutionProfile {
        clock: "host_monotonic".into(),
        total_ms: f64::INFINITY,
        phases_ms: SpatialExecutionPhases::default(),
        gpu_kernel_unavailable_reason: Some("unavailable in fixture".into()),
        upload_bytes: 0,
        readback_bytes: 0,
    };
    assert!(jobs.complete_with_profile(ticket, result.clone(), Some(profile)).unwrap_err().starts_with("SPATIAL_PROFILE_INVALID:"));
    let diagnostic = jobs.last_diagnostic().unwrap();
    assert_eq!(diagnostic.path.as_deref(), Some("profile.total_ms"));
    assert_eq!(diagnostic.actual, Some(serde_json::json!("inf")));
    assert!(diagnostic.recoverable && !diagnostic.terminal);
    assert_eq!(before, jobs.snapshot());
    assert_eq!(profile_before, jobs.profile());
    jobs.complete(ticket, result).unwrap();
    assert_eq!(jobs.last_diagnostic().unwrap(), diagnostic);
}

#[test]
fn terminal_failures_are_bounded_and_failed_reload_preserves_live_diagnostics() {
    struct Failing;
    impl SpatialExecutor for Failing {
        fn name(&self) -> &str {
            "failure-fixture"
        }
        fn execute(&mut self, _: &SpatialBatch) -> Result<SpatialBatchResult, String> {
            Err("測".repeat(10_000))
        }
    }
    let mut jobs = SpatialBatches::new();
    jobs.set_executor(Box::new(Failing)).unwrap();
    let index = jobs.create(vec![body(3, 0.0)]).unwrap();
    jobs.begin(1).unwrap();
    let ticket = jobs.submit(index, vec![nearest()]).unwrap();
    assert_eq!(jobs.finish().unwrap_err(), "測".repeat(10_000));
    let diagnostic = jobs.last_diagnostic().unwrap();
    assert_eq!(diagnostic.code, "SPATIAL_EXECUTOR_FAILED");
    assert_eq!(diagnostic.context.ticket, Some(ticket));
    assert!(!diagnostic.recoverable && diagnostic.terminal);
    assert_eq!(diagnostic.recovery.retry, "new_session");
    assert!(serde_json::to_vec(&diagnostic).unwrap().len() < 4096);
    let candidate = jobs.reload_candidate();
    assert!(candidate.last_diagnostic().is_none());
    assert_eq!(jobs.last_diagnostic().unwrap(), diagnostic);
    let mut candidate = candidate;
    candidate.destroy(index + 100).unwrap_err();
    assert_eq!(jobs.last_diagnostic().unwrap(), diagnostic);
    // A successful reload replaces observer state, just like its profile.
    jobs = jobs.reload_candidate();
    assert!(jobs.last_diagnostic().is_none());
}

#[test]
fn versions_are_frozen_and_tickets_deliver_once_on_next_tick() {
    let mut jobs = SpatialBatches::new();
    assert!(jobs.snapshot().is_none());
    let index = jobs.create(vec![body(5, 5.0)]).unwrap();
    assert!(jobs.submit(index, vec![nearest()]).unwrap_err().contains("OUTSIDE_UPDATE"));
    jobs.begin(0).unwrap();
    assert_eq!(jobs.update(index, vec![body(2, 2.0)]).unwrap(), 2);
    let ticket = jobs.submit(index, vec![nearest()]).unwrap();
    jobs.update(index, vec![body(8, 8.0)]).unwrap();
    jobs.destroy(index).unwrap();
    assert!(jobs.take(ticket).unwrap_err().contains("NEXT_TICK"));
    jobs.finish().unwrap();
    assert!(jobs.take(ticket).unwrap_err().contains("OUTSIDE_UPDATE"));
    assert!(jobs.create(Vec::new()).unwrap_err().contains("OUTSIDE_START_OR_UPDATE"));
    jobs.begin(1).unwrap();
    let result = jobs.take(ticket).unwrap();
    assert_eq!(result.version, 2);
    assert_eq!(result.results[0].hits[0].id, 2);
    assert!(jobs.take(ticket).unwrap_err().contains("UNKNOWN"));
    jobs.finish().unwrap();
}

#[test]
fn external_barrier_rejects_missing_duplicate_and_invalid_completions() {
    let mut jobs = SpatialBatches::new();
    jobs.set_external_backend("test-gpu".into()).unwrap();
    let index = jobs.create(vec![body(3, 1.0)]).unwrap();
    jobs.begin(10).unwrap();
    let ticket = jobs.submit(index, vec![nearest()]).unwrap();
    assert!(jobs.drain_tasks().is_empty());
    jobs.finish().unwrap();
    assert!(jobs.begin(11).unwrap_err().contains("SPATIAL_PENDING"));
    let guessed = CpuSpatialExecutor.execute(jobs.tickets.get(ticket).batch()).unwrap();
    assert!(jobs.complete(ticket, guessed).is_err());
    let task = jobs.drain_tasks().pop().unwrap();
    assert_eq!(task.id, ticket);
    assert!(jobs.drain_tasks().is_empty());
    let result = CpuSpatialExecutor.execute(&task.batch).unwrap();
    let mut invalid = result.clone();
    invalid.version += 1;
    assert!(jobs.complete(ticket, invalid).is_err());
    let mut invalid = result.clone();
    invalid.results[0].hits[0].id = 99;
    assert!(jobs.complete(ticket, invalid).is_err());
    assert!(jobs.complete(ticket + 1, result.clone()).is_err());
    jobs.complete(ticket, result.clone()).unwrap();
    assert!(jobs.complete(ticket, result.clone()).is_err());
    jobs.begin(11).unwrap();
    assert_eq!(jobs.take(ticket).unwrap(), result);
    jobs.finish().unwrap();
}

#[test]
fn cancelled_and_failed_ticks_never_dispatch_work() {
    let mut jobs = SpatialBatches::new();
    jobs.set_external_backend("test-gpu".into()).unwrap();
    let index = jobs.create(Vec::new()).unwrap();
    jobs.begin(0).unwrap();
    let cancelled = jobs.submit(index, Vec::new()).unwrap();
    jobs.cancel(cancelled).unwrap();
    let failed = jobs.submit(index, Vec::new()).unwrap();
    assert!(failed > cancelled);
    jobs.fail("script failed".into());
    assert!(jobs.drain_tasks().is_empty());
    assert!(jobs.finish().is_err());
    assert!(jobs.begin(1).is_err());
    assert!(jobs.create(Vec::new()).is_err());
}

#[test]
fn limits_and_invalid_updates_are_atomic() {
    let mut jobs = SpatialBatches::new();
    let first = jobs.create(vec![body(1, 0.0)]).unwrap();
    let snapshot = jobs.snapshot();
    assert!(jobs.update(first, vec![body(2, 0.0), body(2, 1.0)]).is_err());
    assert_eq!(jobs.snapshot(), snapshot);
    for _ in 1..MAX_INDICES {
        jobs.create(Vec::new()).unwrap();
    }
    assert!(jobs.create(Vec::new()).is_err());
    jobs.begin(0).unwrap();
    for _ in 0..MAX_TICK_SUBMISSIONS {
        let ticket = jobs.submit(first, Vec::new()).unwrap();
        jobs.cancel(ticket).unwrap();
    }
    assert!(jobs.submit(first, Vec::new()).is_err());
    jobs.finish().unwrap();
}

#[test]
fn startup_closes_before_first_update_and_outstanding_tickets_are_bounded() {
    let mut jobs = SpatialBatches::new();
    let index = jobs.create(Vec::new()).unwrap();
    jobs.loaded();
    assert!(jobs.create(Vec::new()).is_err());
    assert!(jobs.update(index, Vec::new()).is_err());
    assert!(jobs.destroy(index).is_err());
    let mut first_ticket = None;
    for frame in 0..4 {
        jobs.begin(frame).unwrap();
        for _ in 0..4 {
            let ticket = jobs.submit(index, Vec::new()).unwrap();
            first_ticket.get_or_insert(ticket);
        }
        jobs.finish().unwrap();
    }
    jobs.begin(4).unwrap();
    assert!(jobs.submit(index, Vec::new()).unwrap_err().contains("TICKET_LIMIT"));
    jobs.cancel(first_ticket.unwrap()).unwrap();
    jobs.submit(index, Vec::new()).unwrap();
    jobs.finish().unwrap();
}

#[test]
fn reload_preserves_indices_and_isolates_uncommitted_candidate_ids() {
    let mut jobs = SpatialBatches::new();
    let index = jobs.create(vec![body(7, 1.0)]).unwrap();
    jobs.begin(0).unwrap();
    let old_ticket = jobs.submit(index, vec![nearest()]).unwrap();
    jobs.finish().unwrap();
    let mut candidate = jobs.reload_candidate();
    assert_eq!(candidate.update(index, vec![body(9, 1.0)]).unwrap(), 2);
    let candidate_index = candidate.create(Vec::new()).unwrap();
    candidate.begin(1).unwrap();
    assert!(candidate.take(old_ticket).is_err());
    let candidate_ticket = candidate.submit(index, vec![nearest()]).unwrap();
    candidate.finish().unwrap();
    jobs.begin(1).unwrap();
    assert_eq!(jobs.take(old_ticket).unwrap().results[0].hits[0].id, 7);
    assert_eq!(jobs.create(Vec::new()).unwrap(), old_ticket + 1);
    assert!(candidate_index > old_ticket);
    candidate.begin(2).unwrap();
    assert!(candidate.create(Vec::new()).unwrap() > candidate_ticket);
    candidate.finish().unwrap();
}

#[test]
fn failed_reload_first_use_does_not_change_live_snapshot() {
    let jobs = SpatialBatches::new();
    let mut candidate = jobs.reload_candidate();
    candidate.create(Vec::new()).unwrap();
    assert!(jobs.snapshot().is_none());
    assert_eq!(jobs.handles.last, 0);
}

#[test]
fn canonical_snapshot_captures_future_handle_sequence() {
    let mut first = SpatialBatches::new();
    let mut second = SpatialBatches::new();
    let id = first.create(Vec::new()).unwrap();
    first.destroy(id).unwrap();
    for _ in 0..2 {
        let id = second.create(Vec::new()).unwrap();
        second.destroy(id).unwrap();
    }
    assert_ne!(first.snapshot(), second.snapshot());
}

#[test]
fn handle_and_version_exhaustion_do_not_wrap_or_mutate_data() {
    let mut jobs = SpatialBatches::new();
    jobs.handles.last = MAX_SAFE_INTEGER - 1;
    let index = jobs.create(vec![body(1, 1.0)]).unwrap();
    assert_eq!(index, MAX_SAFE_INTEGER);
    assert!(jobs.create(Vec::new()).unwrap_err().contains("HANDLE_EXHAUSTED"));
    jobs.indices.set_version(index, u32::MAX);
    let before = jobs.snapshot();
    assert!(jobs.update(index, vec![body(2, 2.0)]).unwrap_err().contains("VERSION_EXHAUSTED"));
    assert_eq!(jobs.snapshot(), before);
}

#[test]
fn snapshot_hides_host_completion_timing_and_backend() {
    let mut cpu = SpatialBatches::new();
    let mut external = SpatialBatches::new();
    external.set_external_backend("test-gpu".into()).unwrap();
    for jobs in [&mut cpu, &mut external] {
        let index = jobs.create(vec![body(1, 1.0)]).unwrap();
        jobs.begin(0).unwrap();
        jobs.submit(index, vec![nearest()]).unwrap();
        jobs.finish().unwrap();
    }
    assert_eq!(cpu.snapshot(), external.snapshot());
    let task = external.drain_tasks().pop().unwrap();
    external.complete(task.id, CpuSpatialExecutor.execute(&task.batch).unwrap()).unwrap();
    assert_eq!(cpu.snapshot(), external.snapshot());
    cpu.begin(1).unwrap();
    external.begin(1).unwrap();
    assert_eq!(cpu.snapshot(), external.snapshot());
}

#[test]
fn profiling_is_non_consuming_bounded_and_excluded_from_canonical_state() {
    let mut first = SpatialBatches::new();
    let mut second = SpatialBatches::new();
    for jobs in [&mut first, &mut second] {
        let index = jobs.create(vec![body(1, 1.0), body(2, 5.0)]).unwrap();
        jobs.begin(0).unwrap();
        jobs.submit(index, vec![nearest()]).unwrap();
        jobs.finish().unwrap();
    }
    let snapshot = first.snapshot();
    let profile = first.profile();
    assert_eq!(first.profile(), profile);
    assert_eq!(first.snapshot(), snapshot);
    assert_eq!(first.snapshot(), second.snapshot());
    assert_eq!(profile["totals"]["submitted_batches"], 1);
    assert_eq!(profile["totals"]["completed_batches"], 1);
    assert_eq!(profile["totals"]["pair_tests_upper_bound"], 2);
    assert_eq!(profile["totals"]["returned_hits"], 1);
    assert_eq!(profile["totals"]["input_body_bytes"], 88);
    assert_eq!(profile["last"]["executor"]["phases_ms"]["gpu_kernel"], serde_json::Value::Null);
    assert!(profile["last"]["executor"]["gpu_kernel_unavailable_reason"].is_string());
    first.begin(1).unwrap();
    second.begin(1).unwrap();
    assert_eq!(first.take(2).unwrap(), second.take(2).unwrap());
    assert_eq!(first.profile(), profile);
    first.finish().unwrap();
    second.finish().unwrap();
    first.set_executor(Box::new(CpuSpatialExecutor)).unwrap();
    assert_eq!(first.profile()["totals"]["completed_batches"], 0);
    assert!(first.profile()["last"].is_null());
    assert_eq!(first.snapshot(), second.snapshot());
}

#[test]
fn optional_external_profiles_are_validated_atomically_and_old_hosts_still_work() {
    let mut jobs = SpatialBatches::new();
    jobs.set_external_backend("old-host".into()).unwrap();
    let index = jobs.create(vec![body(1, 1.0)]).unwrap();
    jobs.begin(0).unwrap();
    let ticket = jobs.submit(index, vec![nearest()]).unwrap();
    jobs.finish().unwrap();
    let task = jobs.drain_tasks().pop().unwrap();
    let result = CpuSpatialExecutor.execute(&task.batch).unwrap();
    let mut sample = SpatialExecutionProfile {
        clock: "host_monotonic".into(),
        total_ms: 1.0,
        phases_ms: Default::default(),
        gpu_kernel_unavailable_reason: Some("No GPU timestamp support".into()),
        upload_bytes: 16,
        readback_bytes: 16,
    };
    let before = jobs.profile();
    let snapshot = jobs.snapshot();
    for invalid in [f64::NAN, f64::INFINITY, -1.0, 3_600_001.0] {
        sample.total_ms = invalid;
        assert!(jobs.complete_with_profile(ticket, result.clone(), Some(sample.clone())).unwrap_err().contains("PROFILE_INVALID"));
        assert_eq!(jobs.profile(), before);
        assert_eq!(jobs.snapshot(), snapshot);
    }
    sample.total_ms = 1.0;
    sample.phases_ms.upload = Some(-1.0);
    assert!(jobs.complete_with_profile(ticket, result.clone(), Some(sample.clone())).is_err());
    sample.phases_ms.upload = None;
    sample.upload_bytes = 1_073_741_825;
    assert!(jobs.complete_with_profile(ticket, result.clone(), Some(sample)).is_err());
    jobs.complete(ticket, result.clone()).unwrap();
    let profile = jobs.profile();
    assert!(profile["last"]["executor"].is_null());
    assert!(profile["last"]["executor_ms"].is_null());
    assert!(profile["last"]["executor_unavailable_reason"].is_string());
    assert_eq!(profile["totals"]["executor_wall_samples"], 0);
    jobs.begin(1).unwrap();
    assert_eq!(jobs.take(ticket).unwrap(), result);
    let ticket = jobs.submit(index, vec![nearest()]).unwrap();
    jobs.finish().unwrap();
    let task = jobs.drain_tasks().pop().unwrap();
    let result = CpuSpatialExecutor.execute(&task.batch).unwrap();
    let sample = SpatialExecutionProfile {
        clock: "host_monotonic".into(),
        total_ms: 3.0,
        phases_ms: SpatialExecutionPhases { readback_wait: Some(2.0), ..Default::default() },
        gpu_kernel_unavailable_reason: Some("GPU timestamp queries unavailable".into()),
        upload_bytes: 128,
        readback_bytes: 4096,
    };
    let snapshot = jobs.snapshot();
    jobs.complete_with_profile(ticket, result, Some(sample.clone())).unwrap();
    assert_eq!(jobs.snapshot(), snapshot);
    let profile = jobs.profile();
    assert_eq!(profile["totals"]["executor_wall_samples"], 1);
    assert_eq!(profile["totals"]["executor_samples"], 1);
    assert_eq!(profile["totals"]["executor_ms"], 3.0);
    assert_eq!(profile["totals"]["readback_bytes"], 4096);
    assert_eq!(profile["last"]["executor"], serde_json::to_value(sample).unwrap());
}

#[test]
fn diagnostic_counters_reset_on_committed_reload_and_failures_do_not_leak_from_candidates() {
    let mut jobs = SpatialBatches::new();
    let index = jobs.create(Vec::new()).unwrap();
    jobs.begin(0).unwrap();
    let ticket = jobs.submit(index, Vec::new()).unwrap();
    jobs.cancel(ticket).unwrap();
    jobs.finish().unwrap();
    let original = jobs.profile();
    let mut candidate = jobs.reload_candidate();
    assert_eq!(candidate.profile()["totals"]["submitted_batches"], 0);
    candidate.begin(1).unwrap();
    candidate.submit(index, Vec::new()).unwrap();
    candidate.fail("candidate failure".into());
    assert_eq!(candidate.profile()["totals"]["failed_batches"], 1);
    assert_eq!(jobs.profile(), original);
    assert_eq!(original["totals"]["cancelled_tickets"], 1);
    assert_eq!(original["totals"]["completed_batches"], 0);
    let committed = jobs.reload_candidate();
    assert_eq!(committed.profile()["totals"]["submitted_batches"], 0);
    assert!(committed.profile()["last"].is_null());
    let mut total = MAX_SAFE_INTEGER - 1;
    profile::add_count(&mut total, 10);
    assert_eq!(total, MAX_SAFE_INTEGER);
}
