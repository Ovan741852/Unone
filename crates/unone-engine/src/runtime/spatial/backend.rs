//! Which executor runs the batches, and taking results back from an
//! external host.
use super::*;

impl SpatialJobs {
    pub fn set_executor(&mut self, executor: Box<dyn SpatialExecutor>) -> Result<(), String> {
        self.can_switch_backend()?;
        if executor.name().is_empty() || executor.name().len() > 64 {
            return Err(self.reject("spatial.setBackend", "SPATIAL_BACKEND_INVALID", "SPATIAL_BACKEND_INVALID", "after_correction", "Supply a nonempty backend name of at most 64 bytes.", None, None));
        }
        self.backend = Backend::Local(Rc::new(RefCell::new(executor)));
        self.profile = Profile::default();
        Ok(())
    }

    pub fn set_external_backend(&mut self, name: String) -> Result<(), String> {
        self.can_switch_backend()?;
        if name.is_empty() || name.len() > 64 {
            return Err(self.reject("spatial.setBackend", "SPATIAL_BACKEND_INVALID", "SPATIAL_BACKEND_INVALID", "after_correction", "Supply a nonempty backend name of at most 64 bytes.", None, None));
        }
        self.backend = Backend::External(name);
        self.profile = Profile::default();
        Ok(())
    }

    pub(super) fn can_switch_backend(&self) -> Result<(), String> {
        self.alive("spatial.setBackend", None, None)?;
        if self.active || !self.tickets.is_empty() {
            return Err(self.reject("spatial.setBackend", "SPATIAL_BACKEND_BUSY", "SPATIAL_BACKEND_BUSY", "after_release", "Take or cancel all tickets and finish the update before changing backends.", None, None));
        }
        Ok(())
    }

    pub fn drain_tasks(&mut self) -> Vec<SpatialTask> {
        self.outbound.drain(..).filter_map(|id| {
            let entry = self.tickets.get_mut(&id)?;
            entry.drained = true;
            Some(SpatialTask { id, batch: entry.batch.clone() })
        }).collect()
    }

    pub fn complete(&mut self, id: u64, result: SpatialBatchResult) -> Result<(), String> {
        self.complete_with_profile(id, result, None)
    }

    pub fn complete_with_profile(&mut self, id: u64, result: SpatialBatchResult, profile: Option<SpatialExecutionProfile>) -> Result<(), String> {
        self.alive("spatial.complete", None, Some(id))?;
        if !matches!(self.backend, Backend::External(_)) || self.active {
            return Err(self.reject("spatial.complete", "SPATIAL_COMPLETION_OUTSIDE_HOST_PHASE", "SPATIAL_COMPLETION_OUTSIDE_HOST_PHASE", "after_correction", "Complete external work after finish and before the next begin.", None, Some(id)));
        }
        let entry = self.tickets.get(&id).ok_or_else(|| self.reject("spatial.complete", "SPATIAL_TICKET_UNKNOWN", "SPATIAL_TICKET_UNKNOWN", "after_correction", "Complete only a drained, live external ticket; discard stale host replies.", None, Some(id)))?;
        if !entry.dispatched || !entry.drained || entry.result.is_some() {
            return Err(self.reject("spatial.complete", "SPATIAL_COMPLETION_INVALID", "SPATIAL_COMPLETION_INVALID", "after_correction", "Complete each drained external ticket exactly once.", None, Some(id)));
        }
        if let Some(profile) = &profile { profile.validate_detailed().map_err(|issue| self.validation_failure("spatial.complete", "SPATIAL_PROFILE_INVALID", issue, false, id))?; }
        let started = Instant::now();
        validate_result_detailed(&entry.batch, &result).map_err(|issue| self.validation_failure("spatial.complete", "SPATIAL_RESULT_INVALID", issue, false, id))?;
        let result_validation_ms = elapsed_ms(started);
        let started = Instant::now();
        let entry = self.tickets.get_mut(&id).expect("validated ticket remains live");
        entry.result = Some(result);
        entry.manager_ms.result_validation = result_validation_ms;
        entry.manager_ms.result_apply = elapsed_ms(started);
        let executor_ms = profile.as_ref().map_or(0.0, |profile| profile.total_ms);
        self.record_completion(id, profile, executor_ms);
        Ok(())
    }

    pub(super) fn record_completion(&mut self, id: u64, executor: Option<SpatialExecutionProfile>, executor_ms: f64) {
        let entry = &self.tickets[&id];
        let hits = entry.result.as_ref().expect("completion owns a result").results.iter().map(|result| result.hits.len() as u64).sum();
        let totals = &mut self.profile.totals;
        add_count(&mut totals.completed_batches, 1);
        add_count(&mut totals.returned_hits, hits);
        add_time(&mut totals.manager_ms.result_validation, entry.manager_ms.result_validation);
        add_time(&mut totals.manager_ms.result_apply, entry.manager_ms.result_apply);
        add_time(&mut totals.executor_ms, executor_ms);
        if executor.is_some() || matches!(self.backend, Backend::Local(_)) {
            add_count(&mut totals.executor_wall_samples, 1);
        }
        if let Some(sample) = &executor {
            add_count(&mut totals.executor_samples, 1);
            add_count(&mut totals.upload_bytes, sample.upload_bytes);
            add_count(&mut totals.readback_bytes, sample.readback_bytes);
            let target = &mut totals.executor_phases_ms;
            let source = &sample.phases_ms;
            add_phase(&mut target.preparation, source.preparation);
            add_phase(&mut target.queue_wait, source.queue_wait);
            add_phase(&mut target.validation, source.validation);
            add_phase(&mut target.packing, source.packing);
            add_phase(&mut target.upload, source.upload);
            add_phase(&mut target.encode_submit, source.encode_submit);
            add_phase(&mut target.readback_wait, source.readback_wait);
            add_phase(&mut target.decode, source.decode);
            add_phase(&mut target.cpu_execute, source.cpu_execute);
            add_phase(&mut target.gpu_kernel, source.gpu_kernel);
        }
        self.profile.last = Some(serde_json::json!({
            "ticket": id, "version": entry.batch.version,
            "bodies": entry.batch.bodies.len(), "queries": entry.batch.queries.len(),
            "pair_tests_upper_bound": entry.batch.bodies.len() * entry.batch.queries.len(),
            "returned_hits": hits, "manager_ms": entry.manager_ms,
            "executor_ms": if executor.is_some() || matches!(self.backend, Backend::Local(_)) { Some(executor_ms) } else { None },
            "executor": executor,
            "executor_unavailable_reason": if executor.is_none() { Some("This executor did not provide phase diagnostics; local executor_ms remains measured when available") } else { None },
        }));
    }
}
