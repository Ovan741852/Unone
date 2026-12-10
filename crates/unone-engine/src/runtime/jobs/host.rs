//! The external executor protocol: a host such as a Web worker pool
//! configures the executor, drains submitted work and completes jobs.
use super::*;

#[derive(serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum HostRequest {
    Configure {
        workers: usize,
    },
    Drain {},
    Complete {
        id: String,
        output: Option<Vec<u8>>,
        error: Option<String>,
        run_ms: f64,
        #[serde(default)]
        profile: program_cache::Profile,
    },
}

impl Jobs {
    pub fn host(&mut self, request: serde_json::Value) -> Result<serde_json::Value, String> {
        self.alive()?;
        let request: HostRequest = serde_json::from_value(request)
            .map_err(|e| format!("JOB_HOST_REQUEST_INVALID: {e}"))?;
        match request {
            HostRequest::Configure { workers } => {
                if workers > 4 || !self.entries.is_empty() || self.updating {
                    return Err(err("JOB_EXECUTOR_CONFIGURATION_INVALID"));
                }
                self.external = workers > 0;
                self.inline = workers == 0;
                self.workers = workers;
                Ok(serde_json::json!({"workers":workers}))
            }
            HostRequest::Drain {} => {
                if !self.external || self.updating {
                    return Err(err("JOB_EXTERNAL_EXECUTOR_REQUIRED"));
                }
                let tasks: Vec<_> = self.entries.values_mut().filter_map(|e|e.work.take()).map(|w|
                    serde_json::json!({"id":w.id,"source":&*w.source,"path":w.path,"input":w.input})).collect();
                Ok(serde_json::json!({"tasks":tasks}))
            }
            HostRequest::Complete {
                id,
                output,
                error,
                run_ms,
                profile,
            } => {
                if output.is_some() == error.is_some() {
                    return Err(err("JOB_REPLY_INVALID"));
                }
                self.complete_external(Reply {
                    id,
                    output: output.ok_or_else(|| error.unwrap()),
                    run_ms,
                    profile,
                })?;
                Ok(serde_json::json!({"accepted":true}))
            }
        }
    }
    pub(super) fn complete_external(&mut self, reply: Reply) -> Result<(), String> {
        if !self.external
            || !reply.run_ms.is_finite()
            || reply.run_ms < 0.
            || !reply.profile.valid()
        {
            return Err(err("JOB_REPLY_INVALID"));
        }
        self.validate_id(&reply.id)?;
        let entry = &self.entries[&reply.id];
        if entry.work.is_some()
            || entry.reply.is_some()
            || reply.output.as_ref().is_ok_and(|b| b.len() > MAX_BYTES)
            || reply.output.as_ref().is_err_and(|e| e.len() > 4096)
        {
            return Err(err("JOB_REPLY_INVALID"));
        }
        self.accept(reply);
        Ok(())
    }
}
