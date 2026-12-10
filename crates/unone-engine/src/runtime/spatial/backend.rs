//! Which executor runs the batches, and taking results back from an
//! external host.
use super::*;

impl SpatialBatches {
    pub fn set_executor(&mut self, executor: Box<dyn SpatialExecutor>) -> Result<(), String> {
        self.can_switch_backend()?;
        if executor.name().is_empty() || executor.name().len() > 64 {
            return Err(self.reject(
                "spatial.setBackend",
                "SPATIAL_BACKEND_INVALID",
                "SPATIAL_BACKEND_INVALID",
                ("after_correction", "Supply a nonempty backend name of at most 64 bytes."),
                None,
                None,
            ));
        }
        self.backend = Backend::Local(Rc::new(RefCell::new(executor)));
        self.profile = Profile::default();
        Ok(())
    }

    pub fn set_external_backend(&mut self, name: String) -> Result<(), String> {
        self.can_switch_backend()?;
        if name.is_empty() || name.len() > 64 {
            return Err(self.reject(
                "spatial.setBackend",
                "SPATIAL_BACKEND_INVALID",
                "SPATIAL_BACKEND_INVALID",
                ("after_correction", "Supply a nonempty backend name of at most 64 bytes."),
                None,
                None,
            ));
        }
        self.backend = Backend::External(name);
        self.profile = Profile::default();
        Ok(())
    }

    pub(super) fn can_switch_backend(&self) -> Result<(), String> {
        self.alive("spatial.setBackend", None, None)?;
        if self.active || !self.tickets.is_empty() {
            return Err(self.reject(
                "spatial.setBackend",
                "SPATIAL_BACKEND_BUSY",
                "SPATIAL_BACKEND_BUSY",
                ("after_release", "Take or cancel all tickets and finish the update before changing backends."),
                None,
                None,
            ));
        }
        Ok(())
    }

    pub fn drain_tasks(&mut self) -> Vec<SpatialTask> {
        self.outbound
            .drain(..)
            .filter_map(|id| {
                let entry = self.tickets.get_mut(&id)?;
                entry.drained = true;
                Some(SpatialTask { id, batch: entry.batch.clone() })
            })
            .collect()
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
        self.alive("spatial.complete", None, Some(id))?;
        if !matches!(self.backend, Backend::External(_)) || self.active {
            return Err(self.reject(
                "spatial.complete",
                "SPATIAL_COMPLETION_OUTSIDE_HOST_PHASE",
                "SPATIAL_COMPLETION_OUTSIDE_HOST_PHASE",
                ("after_correction", "Complete external work after finish and before the next begin."),
                None,
                Some(id),
            ));
        }
        let entry = self.tickets.get(&id).ok_or_else(|| {
            self.reject(
                "spatial.complete",
                "SPATIAL_TICKET_UNKNOWN",
                "SPATIAL_TICKET_UNKNOWN",
                ("after_correction", "Complete only a drained, live external ticket; discard stale host replies."),
                None,
                Some(id),
            )
        })?;
        if !entry.dispatched || !entry.drained || entry.result.is_some() {
            return Err(self.reject(
                "spatial.complete",
                "SPATIAL_COMPLETION_INVALID",
                "SPATIAL_COMPLETION_INVALID",
                ("after_correction", "Complete each drained external ticket exactly once."),
                None,
                Some(id),
            ));
        }
        if let Some(profile) = &profile {
            profile
                .validate_detailed()
                .map_err(|issue| self.validation_failure("spatial.complete", "SPATIAL_PROFILE_INVALID", issue, false, id))?;
        }
        let started = Instant::now();
        validate_result_detailed(&entry.batch, &result)
            .map_err(|issue| self.validation_failure("spatial.complete", "SPATIAL_RESULT_INVALID", issue, false, id))?;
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
}
