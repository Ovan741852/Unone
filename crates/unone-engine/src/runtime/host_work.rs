//! Work hosts execute for the runtime: spatial batches and job requests.

#[cfg(feature = "jobs")]
use super::jobs;
use super::{EngineRuntime, SpatialTask};

/// The spatial batches as the host that runs them sees them.
pub struct SpatialHost<'a>(pub(super) &'a EngineRuntime);

impl SpatialHost<'_> {
    /// Host-owned executor selection. Configure before the first simulation tick.
    pub fn set_executor(&self, executor: Box<dyn crate::spatial::SpatialExecutor>) -> Result<(), String> {
        self.0.cells.spatial.borrow_mut().set_executor(executor)
    }

    /// The asynchronous host executes drained tasks before the following tick.
    pub fn set_external_backend(&self, name: String) -> Result<(), String> {
        self.0.cells.spatial.borrow_mut().set_external_backend(name)
    }

    pub fn drain_tasks(&self) -> Vec<SpatialTask> {
        self.0.cells.spatial.borrow_mut().drain_tasks()
    }

    pub fn complete(&self, id: u64, result: crate::spatial::SpatialBatchResult) -> Result<(), String> {
        self.0.cells.spatial.borrow_mut().complete(id, result)
    }

    /// Optional host diagnostics accompany completion without changing the
    /// result, ticket lifecycle, or canonical state. Older hosts may omit them.
    pub fn complete_with_profile(
        &self,
        id: u64,
        result: crate::spatial::SpatialBatchResult,
        profile: Option<crate::spatial::SpatialExecutionProfile>,
    ) -> Result<(), String> {
        self.0.cells.spatial.borrow_mut().complete_with_profile(id, result, profile)
    }

    pub fn profile(&self) -> serde_json::Value {
        self.0.cells.spatial.borrow().profile()
    }

    /// The latest detached diagnostic remains readable after a failed tick.
    pub fn last_diagnostic(&self) -> Option<crate::diagnostics::EngineDiagnostic> {
        self.0.cells.spatial.borrow().last_diagnostic()
    }

    pub fn report(&self) -> serde_json::Value {
        self.0.cells.spatial.borrow().info()
    }

    pub fn fail(&self, message: String) {
        self.0.cells.spatial.borrow_mut().fail(message);
    }
}

/// The jobs as the host that runs them sees them.
pub struct JobsHost<'a>(pub(super) &'a EngineRuntime);

impl JobsHost<'_> {
    /// UJB1 host transport; opaque payloads never pass through JSON values.
    pub fn binary_request(&self, bytes: &[u8]) -> Result<Vec<u8>, String> {
        #[cfg(feature = "jobs")]
        {
            self.0.cells.jobs.borrow_mut().binary(bytes)
        }
        #[cfg(not(feature = "jobs"))]
        {
            let _ = bytes;
            Err("JOBS_SYSTEM_NOT_COMPILED".into())
        }
    }

    /// Run one job here, for a host whose workers hold no runtime.
    pub fn execute_binary(bytes: &[u8]) -> Result<Vec<u8>, String> {
        #[cfg(feature = "jobs")]
        {
            jobs::execute_binary(bytes)
        }
        #[cfg(not(feature = "jobs"))]
        {
            let _ = bytes;
            Err("JOBS_SYSTEM_NOT_COMPILED".into())
        }
    }

    /// Host-only executor transport. Never exposed to game Lua.
    pub fn request(&self, request: serde_json::Value) -> Result<serde_json::Value, String> {
        #[cfg(feature = "jobs")]
        {
            self.0.cells.jobs.borrow_mut().host(request)
        }
        #[cfg(not(feature = "jobs"))]
        {
            let _ = request;
            Err("JOBS_SYSTEM_NOT_COMPILED".into())
        }
    }

    pub fn execute(request: serde_json::Value) -> Result<serde_json::Value, String> {
        #[cfg(feature = "jobs")]
        {
            jobs::execute_host(request)
        }
        #[cfg(not(feature = "jobs"))]
        {
            let _ = request;
            Err("JOBS_SYSTEM_NOT_COMPILED".into())
        }
    }

    /// Diagnostic-only executor capabilities and costs; never available to gameplay.
    pub fn report(&self) -> Option<serde_json::Value> {
        #[cfg(feature = "jobs")]
        {
            Some(self.0.cells.jobs.borrow().report())
        }
        #[cfg(not(feature = "jobs"))]
        {
            None
        }
    }
}
