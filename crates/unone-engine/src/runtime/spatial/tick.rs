//! One fixed tick: begin, finish with every ticket delivered, or fail.
use super::*;

/// One ticket the local executor ran and whose result passed validation.
struct LocalCompletion {
    id: u64,
    result: SpatialBatchResult,
    measured: Option<SpatialExecutionProfile>,
    executor_ms: f64,
    result_validation_ms: f64,
}

impl SpatialBatches {
    pub fn begin(&mut self, frame: u64) -> Result<(), String> {
        self.alive("spatial.begin", None, None)?;
        if self.active || (self.begun && frame <= self.frame) {
            return Err(self.reject(
                "spatial.begin",
                "SPATIAL_FRAME_INVALID",
                "SPATIAL_FRAME_INVALID",
                ("after_correction", "Complete the active tick and provide a strictly increasing frame number."),
                None,
                None,
            ));
        }
        if self.tickets.values().any(|entry| entry.result.is_none()) {
            return Err(self.reject(
                "spatial.begin",
                "SPATIAL_PENDING",
                "SPATIAL_PENDING: host must complete all previous batches before the next tick",
                ("after_correction", "The host must complete all previous batches before advancing the fixed tick."),
                None,
                None,
            ));
        }
        for entry in self.tickets.values_mut() {
            if entry.submitted < frame {
                entry.delivered = true;
            }
        }
        self.frame = frame;
        self.begun = true;
        self.startup = false;
        self.active = true;
        self.submitted = 0;
        Ok(())
    }

    /// Close the initialization/onReload phase before the first update or view.
    pub fn loaded(&mut self) {
        self.startup = false;
    }

    pub fn finish(&mut self) -> Result<(), String> {
        self.update_phase("spatial.finish", None)?;
        self.active = false;
        let result = self.finish_inner();
        if let Err(error) = &result {
            self.fail_state(error.clone());
        }
        result
    }

    pub(super) fn finish_inner(&mut self) -> Result<(), String> {
        let ids: Vec<u64> = self.tickets.iter().filter(|(_, entry)| !entry.dispatched).map(|(id, _)| *id).collect();
        match &self.backend {
            Backend::Local(executor) => {
                let executor = Rc::clone(executor);
                let mut completed = Vec::with_capacity(ids.len());
                for id in ids {
                    completed.push(self.execute_local(&executor, id)?);
                }
                for completion in completed {
                    self.apply_local(completion);
                }
            }
            Backend::External(_) => {
                for id in ids {
                    self.tickets.get_mut(&id).expect("ticket checked above").dispatched = true;
                    self.outbound.push(id);
                }
            }
        }
        Ok(())
    }

    /// Run one ticket on the local executor and validate its profile and
    /// result. Nothing is applied: one failure leaves every ticket undispatched.
    fn execute_local(&self, executor: &RefCell<Box<dyn SpatialExecutor>>, id: u64) -> Result<LocalCompletion, String> {
        let batch = &self.tickets[&id].batch;
        let mut executor = executor.borrow_mut();
        let started = Instant::now();
        let execution = executor.execute(batch);
        let executor_ms = elapsed_ms(started);
        let measured = executor.take_profile();
        let result = execution.map_err(|message| {
            self.reject(
                "spatial.finish",
                "SPATIAL_EXECUTOR_FAILED",
                &message,
                ("new_session", "Inspect the executor failure and create a new runtime or successfully reload."),
                None,
                Some(id),
            )
        })?;
        let measured = measured.or_else(|| {
            (executor.name() == "cpu").then(|| SpatialExecutionProfile {
                clock: "host_monotonic".into(),
                total_ms: executor_ms,
                phases_ms: SpatialExecutionPhases { cpu_execute: Some(executor_ms), ..Default::default() },
                gpu_kernel_unavailable_reason: Some("CPU backend does not dispatch GPU work".into()),
                upload_bytes: 0,
                readback_bytes: 0,
            })
        });
        if let Some(profile) = &measured {
            profile
                .validate_detailed()
                .map_err(|issue| self.validation_failure("spatial.finish", "SPATIAL_PROFILE_INVALID", issue, true, id))?;
        }
        let started = Instant::now();
        validate_result_detailed(batch, &result)
            .map_err(|issue| self.validation_failure("spatial.finish", "SPATIAL_RESULT_INVALID", issue, true, id))?;
        Ok(LocalCompletion { id, result, measured, executor_ms, result_validation_ms: elapsed_ms(started) })
    }

    fn apply_local(&mut self, completion: LocalCompletion) {
        let LocalCompletion { id, result, measured, executor_ms, result_validation_ms } = completion;
        let started = Instant::now();
        let entry = self.tickets.get_mut(&id).expect("ticket cannot change during execution");
        entry.dispatched = true;
        entry.result = Some(result);
        entry.manager_ms.result_validation = result_validation_ms;
        entry.manager_ms.result_apply = elapsed_ms(started);
        self.record_completion(id, measured, executor_ms);
    }

    /// A generic failed game tick must not make an unused spatial subsystem
    /// terminal. Once spatial state has been authored, partial Lua/World state
    /// cannot be rolled back and the established fail-closed rule still applies.
    pub fn abort_tick(&mut self, error: String) {
        if self.used {
            self.fail(error);
        } else {
            self.active = false;
            self.begun = false;
        }
    }

    pub fn fail(&mut self, error: String) {
        self.record(
            EngineDiagnostic::new(
                "SPATIAL_HOST_FAILED",
                "spatial.fail",
                &error,
                "new_session",
                "Inspect the host failure and create a new runtime or successfully reload.",
            ),
            None,
            None,
        );
        self.fail_state(error);
    }

    pub(super) fn fail_state(&mut self, error: String) {
        add_count(&mut self.profile.totals.failed_batches, self.tickets.values().filter(|entry| entry.result.is_none()).count() as u64);
        self.active = false;
        self.fault = Some(error);
        self.tickets.clear();
        self.outbound.clear();
    }
}
