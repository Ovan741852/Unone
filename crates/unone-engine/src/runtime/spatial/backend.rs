//! Who runs the batches: an executor in this process, or a host that fetches
//! them and hands the results back.
use std::{cell::RefCell, rc::Rc, time::Instant};

use super::{
    elapsed_ms,
    refusal::{Refusal, Stop},
};
use crate::spatial::{
    CpuSpatialExecutor, SpatialBatch, SpatialBatchResult, SpatialExecutionPhases, SpatialExecutionProfile, SpatialExecutor,
    validate_result_detailed,
};

/// A hot-reload candidate shares the executor.
#[derive(Clone)]
pub(super) enum Backend {
    Local(Rc<RefCell<Box<dyn SpatialExecutor>>>),
    External(String),
}

/// What the local executor returned for one batch, checked against it.
pub(super) struct Execution {
    pub result: SpatialBatchResult,
    pub profile: Option<SpatialExecutionProfile>,
    pub executor_ms: f64,
    pub validation_ms: f64,
}

impl Default for Backend {
    fn default() -> Self {
        Self::Local(Rc::new(RefCell::new(Box::new(CpuSpatialExecutor))))
    }
}

impl Backend {
    pub(super) fn local(executor: Box<dyn SpatialExecutor>) -> Result<Self, Refusal> {
        require_name(executor.name())?;
        Ok(Self::Local(Rc::new(RefCell::new(executor))))
    }

    pub(super) fn external(name: String) -> Result<Self, Refusal> {
        require_name(&name)?;
        Ok(Self::External(name))
    }

    pub(super) fn name(&self) -> String {
        match self {
            Self::Local(executor) => executor.borrow().name().to_string(),
            Self::External(name) => name.clone(),
        }
    }

    pub(super) fn is_external(&self) -> bool {
        matches!(self, Self::External(_))
    }
}

fn require_name(name: &str) -> Result<(), Refusal> {
    if name.is_empty() || name.len() > 64 { Err(Refusal::BackendInvalid) } else { Ok(()) }
}

/// Runs `batch` and checks the executor's profile and result.
pub(super) fn execute(executor: &RefCell<Box<dyn SpatialExecutor>>, batch: &SpatialBatch) -> Result<Execution, Stop> {
    let mut executor = executor.borrow_mut();
    let started = Instant::now();
    let returned = executor.execute(batch);
    let executor_ms = elapsed_ms(started);
    let measured = executor.take_profile();
    let result = returned.map_err(Refusal::ExecutorFailed)?;
    let profile = measured.or_else(|| (executor.name() == "cpu").then(|| cpu_profile(executor_ms)));
    if let Some(profile) = &profile {
        profile.validate_detailed().map_err(|issue| Stop::Execution { code: "SPATIAL_PROFILE_INVALID", issue: Box::new(issue) })?;
    }
    let started = Instant::now();
    validate_result_detailed(batch, &result).map_err(|issue| Stop::Execution { code: "SPATIAL_RESULT_INVALID", issue: Box::new(issue) })?;
    Ok(Execution { result, profile, executor_ms, validation_ms: elapsed_ms(started) })
}

fn cpu_profile(executor_ms: f64) -> SpatialExecutionProfile {
    SpatialExecutionProfile {
        clock: "host_monotonic".into(),
        total_ms: executor_ms,
        phases_ms: SpatialExecutionPhases { cpu_execute: Some(executor_ms), ..Default::default() },
        gpu_kernel_unavailable_reason: Some("CPU backend does not dispatch GPU work".into()),
        upload_bytes: 0,
        readback_bytes: 0,
    }
}
