//! Stateful, host-independent developer operations. Hosts own scheduling and transport.
//! Runtime edits are transient; authoring files and active bundles are never rewritten.
//!
//! [`DeveloperProtocol`] owns a connection's lifecycle: open, replay, and forwarding every
//! other command to the open [`DeveloperSession`] (`session.rs`), which selects the command's
//! handler in one match; the handlers are in `commands.rs`. `enact.rs` applies typed edits,
//! `replay.rs` reruns a recording, and `pointers.rs` resolves selectors and diffs snapshots.
//!
//! Adding a per-session command: add a [`DeveloperRequest`] variant (its doc comment is
//! schema text), return its session from `DeveloperRequest::session`, write the handler as a
//! `DeveloperSession` method in `commands.rs`, and add its arm to the session's dispatch
//! match. Every one of these matches is exhaustive, so a forgotten arm does not compile.
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Diagnostic, EngineResult, InputFrame};

mod commands;
mod enact;
mod pointers;
mod replay;
mod session;

pub(crate) use enact::apply_operations;
pub use enact::{Change, EnactOperation, Selector};
pub use session::DeveloperSession;

const JOURNAL_CAPACITY: usize = 1024;
const RECORDING_CAPACITY: usize = 4096;
const MAX_CHANGES: usize = 128;
const MAX_REQUEST_BYTES: usize = 64 * 1024;
const MAX_RECORDING_BYTES: usize = 16 * 1024 * 1024;

fn error(code: &str, detail: impl Into<String>) -> Box<Diagnostic> {
    Box::new(Diagnostic::error(
        code,
        "Developer operation rejected",
        detail,
    ))
}

fn engine_result(result: Result<Value, Box<Diagnostic>>) -> EngineResult<Value> {
    match result {
        Ok(value) => EngineResult::success(value),
        Err(diagnostic) => EngineResult::failure(*diagnostic),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(tag = "command", rename_all = "snake_case", deny_unknown_fields)]
pub enum DeveloperRequest {
    Open {
        #[serde(default = "default_seed")]
        seed: u64,
    },
    Close {
        session: String,
    },
    Snapshot {
        session: String,
        #[serde(default)]
        selector: Option<Selector>,
        #[serde(default)]
        paths: Vec<String>,
    },
    Journal {
        session: String,
        #[serde(default)]
        after: u64,
        #[serde(default = "default_limit")]
        limit: usize,
    },
    /// Incremental polling, never advances the runtime. Hosts can poll at their desired cadence.
    Watch {
        session: String,
        after: u64,
        #[serde(default = "default_limit")]
        limit: usize,
        #[serde(default)]
        selector: Option<Selector>,
        #[serde(default)]
        paths: Vec<String>,
    },
    Step {
        session: String,
        expected_revision: u64,
        #[serde(default = "default_frames")]
        frames: u64,
        #[serde(default)]
        input: Box<InputFrame>,
    },
    /// Apply a temporary debug patch to Rust-owned runtime state. This is not a
    /// gameplay command: no Lua callback runs, and the game may overwrite it next tick.
    Enact {
        session: String,
        expected_revision: u64,
        #[serde(default)]
        dry_run: bool,
        operations: Vec<EnactOperation>,
    },
    Perf {
        session: String,
    },
    /// Read a bounded evidence pack after a failed tick, without rerunning it.
    Diagnose {
        session: String,
        #[serde(default = "default_limit")]
        limit: usize,
    },
    Recording {
        session: String,
    },
    Replay {
        #[cfg_attr(feature = "dev-tools", schemars(with = "replay::Recording"))]
        recording: Value,
    },
}

impl DeveloperRequest {
    /// The session a per-session command addresses. Open and replay have none: the
    /// protocol dispatcher handles them.
    fn session(&self) -> Option<&str> {
        match self {
            DeveloperRequest::Open { .. } | DeveloperRequest::Replay { .. } => None,
            DeveloperRequest::Close { session }
            | DeveloperRequest::Snapshot { session, .. }
            | DeveloperRequest::Journal { session, .. }
            | DeveloperRequest::Watch { session, .. }
            | DeveloperRequest::Step { session, .. }
            | DeveloperRequest::Enact { session, .. }
            | DeveloperRequest::Perf { session }
            | DeveloperRequest::Diagnose { session, .. }
            | DeveloperRequest::Recording { session } => Some(session),
        }
    }
}

fn default_seed() -> u64 {
    42
}

fn default_limit() -> usize {
    100
}
fn default_frames() -> u64 {
    1
}

/// Shared CLI/MCP transport dispatcher; a connection owns at most one persistent runtime.
#[derive(Default)]
pub struct DeveloperProtocol {
    session: Option<DeveloperSession>,
}

impl DeveloperProtocol {
    pub fn execute(&mut self, project: &Path, request: DeveloperRequest) -> EngineResult<Value> {
        match request {
            DeveloperRequest::Replay { recording } => {
                engine_result(replay::replay(project, recording))
            }
            DeveloperRequest::Open { seed } => self.open(project, seed),
            request => self.forward(request),
        }
    }

    pub fn execute_json(&mut self, project: &Path, request: Value) -> EngineResult<Value> {
        match serde_json::from_value(request) {
            Ok(request) => self.execute(project, request),
            Err(detail) => {
                EngineResult::failure(*error("DEVELOPER_REQUEST_INVALID", detail.to_string()))
            }
        }
    }

    fn open(&mut self, project: &Path, seed: u64) -> EngineResult<Value> {
        if self.session.is_some() {
            return EngineResult::failure(*error(
                "SESSION_EXISTS",
                "Close the current session before opening another",
            ));
        }
        match crate::diff::load_record_runtime(project, seed) {
            Ok(runtime) => {
                let session = DeveloperSession::new(runtime, seed);
                let report = session
                    .snapshot_report(None, &[])
                    .expect("full snapshot selects");
                self.session = Some(session);
                EngineResult::success(report)
            }
            Err(diagnostic) => EngineResult::failure(*diagnostic),
        }
    }

    /// Every other command goes to the open session; a successful close releases it.
    fn forward(&mut self, request: DeveloperRequest) -> EngineResult<Value> {
        let Some(session) = self.session.as_mut() else {
            return EngineResult::failure(*error(
                "SESSION_REQUIRED",
                "Open a developer session first",
            ));
        };
        let close = matches!(request, DeveloperRequest::Close { .. });
        let result = session.execute(request);
        if close && result.ok {
            self.session = None;
        }
        result
    }
}

/// Generated from the exact request type used by both CLI and MCP.
pub fn developer_request_schema() -> Value {
    crate::contract_schema("developer").expect("developer schema is registered")
}

// Names developer_tests.rs reaches through `use super::*`.
#[cfg(test)]
use {crate::EngineRuntime, serde_json::json};

#[cfg(test)]
#[path = "developer_tests.rs"]
mod tests;
