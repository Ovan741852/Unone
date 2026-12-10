//! Work hosts execute for the runtime: spatial batches and job requests.

#[cfg(feature = "jobs")]
use super::jobs;
use super::{EngineRuntime, SpatialTask};

impl EngineRuntime {
    /// Host-owned executor selection. Configure before the first simulation tick.
    pub fn set_spatial_executor(&mut self, executor: Box<dyn crate::spatial::SpatialExecutor>) -> Result<(), String> {
        self.cells.spatial.borrow_mut().set_executor(executor)
    }

    /// The asynchronous host executes drained tasks before the following tick.
    pub fn set_spatial_external_backend(&mut self, name: String) -> Result<(), String> {
        self.cells.spatial.borrow_mut().set_external_backend(name)
    }

    pub fn drain_spatial_tasks(&mut self) -> Vec<SpatialTask> {
        self.cells.spatial.borrow_mut().drain_tasks()
    }

    pub fn complete_spatial_task(&mut self, id: u64, result: crate::spatial::SpatialBatchResult) -> Result<(), String> {
        self.cells.spatial.borrow_mut().complete(id, result)
    }

    /// Optional host diagnostics accompany completion without changing the
    /// result, ticket lifecycle, or canonical state. Older hosts may omit them.
    pub fn complete_spatial_task_with_profile(
        &mut self,
        id: u64,
        result: crate::spatial::SpatialBatchResult,
        profile: Option<crate::spatial::SpatialExecutionProfile>,
    ) -> Result<(), String> {
        self.cells.spatial.borrow_mut().complete_with_profile(id, result, profile)
    }

    pub fn spatial_profile(&self) -> serde_json::Value {
        self.cells.spatial.borrow().profile()
    }

    /// The latest detached diagnostic remains readable after a failed tick.
    pub fn spatial_diagnostic(&self) -> Option<crate::diagnostics::EngineDiagnostic> {
        self.cells.spatial.borrow().last_diagnostic()
    }

    pub fn spatial_report(&self) -> serde_json::Value {
        self.cells.spatial.borrow().info()
    }

    pub fn fail_spatial(&mut self, message: String) {
        self.cells.spatial.borrow_mut().fail(message);
    }

    /// UJB1 host transport; opaque payloads never pass through JSON values.
    pub fn jobs_binary_request(&mut self, bytes: &[u8]) -> Result<Vec<u8>, String> {
        #[cfg(feature = "jobs")]
        if self.systems.is_enabled("jobs") {
            return self.cells.jobs.borrow_mut().binary(bytes);
        }
        let _ = bytes;
        Err("JOBS_SYSTEM_DISABLED".into())
    }

    pub fn execute_job_binary(bytes: &[u8]) -> Result<Vec<u8>, String> {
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
    pub fn jobs_host_request(&mut self, request: serde_json::Value) -> Result<serde_json::Value, String> {
        #[cfg(feature = "jobs")]
        if self.systems.is_enabled("jobs") {
            return self.cells.jobs.borrow_mut().host(request);
        }
        let _ = request;
        Err("JOBS_SYSTEM_DISABLED".into())
    }

    pub fn execute_job_host(request: serde_json::Value) -> Result<serde_json::Value, String> {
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
    pub fn jobs_report(&self) -> Option<serde_json::Value> {
        #[cfg(feature = "jobs")]
        if self.systems.is_enabled("jobs") {
            return Some(self.cells.jobs.borrow().report());
        }
        None
    }
}
