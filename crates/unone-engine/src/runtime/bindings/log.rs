//! `api.log`: a message in the host's trace.
use super::super::TraceEvent;
use super::namespace::{Namespace, Ungated};

/// The trace keeps the last 512 messages.
const TRACE_LIMIT: usize = 512;

pub(super) fn log(ns: &Namespace<'_, Ungated>) -> mlua::Result<()> {
    ns.note("log", |host, message: String| {
        if message.len() > 8192 {
            return Err(mlua::Error::RuntimeError("LOG_MESSAGE_LIMIT: maximum 8192 UTF-8 bytes".into()));
        }
        let mut trace = host.trace_mut();
        if trace.len() >= TRACE_LIMIT {
            trace.remove(0);
        }
        trace.push(TraceEvent {
            frame: host.world().clock.frame(),
            event: "script_log".to_string(),
            details: serde_json::json!({"message": message}),
        });
        Ok(())
    })
}
