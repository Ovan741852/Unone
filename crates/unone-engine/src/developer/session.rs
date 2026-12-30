//! One developer session: a runtime plus its revision, bounded journal and recording.
//!
//! This file owns the session state and the bookkeeping every command shares (revisions,
//! snapshot and journal reports). [`DeveloperSession::execute`] selects the command handler
//! in one match; the handlers live in `commands.rs`, the journal and recording in `tape.rs`.
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};

use super::pointers::{differences, select, validate_paths};
use super::{DeveloperRequest, Selector, engine_result, error};
use crate::{Diagnostic, EngineResult, EngineRuntime};

mod commands;
mod tape;

use tape::{Journal, Recording};

static NEXT_SESSION: AtomicU64 = AtomicU64::new(1);

/// A runtime and its bounded observation history. All mutations are serialized by its host.
/// Wrapping an existing runtime lets a host expose its real game, rather than a second simulation.
pub struct DeveloperSession {
    runtime: EngineRuntime,
    id: String,
    seed: u64,
    initial_digest: String,
    revision: u64,
    journal: Journal,
    recording: Recording,
    faulted: bool,
    failure_evidence: Option<Value>,
    snapshot: Value,
}

impl DeveloperSession {
    pub fn id(&self) -> &str {
        &self.id
    }

    #[cfg(test)]
    pub(super) fn runtime(&self) -> &EngineRuntime {
        &self.runtime
    }

    /// As many ticks as a recording holds, without running them.
    #[cfg(test)]
    pub(super) fn fill_recording(&mut self) {
        self.recording.add(json!({"frames": 60_000}));
    }

    pub fn new(mut runtime: EngineRuntime, seed: u64) -> Self {
        let snapshot = serde_json::to_value(runtime.observe()).expect("snapshot serializes");
        let initial_digest = crate::observation_digest(&runtime.observe()).expect("snapshot serializes");
        let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
        let id = format!("{nonce:x}-{}", NEXT_SESSION.fetch_add(1, Ordering::Relaxed));
        let traces = runtime.take_developer_trace();
        let mut session = Self {
            runtime,
            id,
            seed,
            initial_digest,
            revision: 0,
            journal: Journal::default(),
            recording: Recording::default(),
            faulted: false,
            failure_evidence: None,
            snapshot,
        };
        session.push("session_opened", json!({"seed": seed}));
        for event in traces {
            session.push("trace", event);
        }
        session
    }

    pub fn execute(&mut self, request: DeveloperRequest) -> EngineResult<Value> {
        engine_result(self.execute_inner(request))
    }

    fn execute_inner(&mut self, request: DeveloperRequest) -> Result<Value, Box<Diagnostic>> {
        // Open and replay carry no session: they belong to `DeveloperProtocol`.
        let Some(session) = request.session() else {
            return Err(error(
                "SESSION_COMMAND_UNSUPPORTED",
                "open and replay are not session commands; send them to DeveloperProtocol::execute",
            ));
        };
        if session != self.id {
            return Err(error("SESSION_MISMATCH", "Use the session id returned by open; cursors and revisions belong to that session"));
        }
        match request {
            DeveloperRequest::Snapshot { selector, paths, .. } => self.snapshot_report(selector.as_ref(), &paths),
            DeveloperRequest::Journal { after, limit, .. } => self.journal_report(after, limit),
            DeveloperRequest::Watch { after, limit, selector, paths, .. } => self.watch(after, limit, selector.as_ref(), &paths),
            DeveloperRequest::Step { expected_revision, frames, input, .. } => self.step(expected_revision, frames, *input),
            DeveloperRequest::Enact { expected_revision, dry_run, operations, .. } => self.enact(expected_revision, dry_run, operations),
            DeveloperRequest::Perf { .. } => Ok(self.perf()),
            DeveloperRequest::Diagnose { limit, .. } => self.diagnose(limit),
            DeveloperRequest::Recording { .. } => self.recording(),
            DeveloperRequest::Close { .. } => Ok(json!({"session": self.id, "closed": true})),
            DeveloperRequest::Open { .. } | DeveloperRequest::Replay { .. } => unreachable!(),
        }
    }

    fn push(&mut self, kind: &str, data: Value) {
        self.journal.push(kind, self.revision, self.snapshot["frame"].as_u64().unwrap_or(0), data);
    }

    fn metadata(&self) -> Value {
        json!({"session": self.id, "revision": self.revision, "cursor": self.journal.cursor(),
            "frame": self.snapshot["frame"], "faulted": self.faulted,
            "script_generation": self.runtime.developer_generation(),
            "script_digest": self.runtime.developer_script_digest(),
            "engine_version": env!("CARGO_PKG_VERSION"),
            "execution": crate::execution_mode(),
            "scope": "runtime", "host": "headless", "seed": self.seed,
            "mutation_policy": "temporary_debug_state_patch", "gameplay_authority": "luau_and_input",
            "supported_dimensions": ["3d", "2d"]})
    }

    fn check_revision(&self, revision: u64) -> Result<(), Box<Diagnostic>> {
        if self.faulted {
            return Err(error("SESSION_FAULTED", "A script failed; inspect the snapshot/journal and open a new session before mutating"));
        }
        if revision != self.revision {
            let mut diagnostic = error("REVISION_CONFLICT", format!("Expected {revision}; current revision is {}", self.revision));
            diagnostic.facts = json!({"session": self.id, "expected_revision": revision, "actual_revision": self.revision});
            return Err(diagnostic);
        }
        self.recording.has_room()
    }

    fn capture(&mut self, kind: &str, before: &Value, extra: Value) {
        self.revision += 1;
        self.snapshot = serde_json::to_value(self.runtime.observe()).expect("snapshot serializes");
        let (mut changes, omitted) = differences(before, &self.snapshot);
        if kind == "tick" {
            changes.retain(|change| change["path"] != "/frame" && change["path"] != "/time_seconds");
        }
        if kind != "tick" || !changes.is_empty() || omitted > 0 {
            self.push(kind, json!({"changes": changes, "omitted_changes": omitted, "detail": extra}));
        }
        for event in self.runtime.take_developer_trace() {
            self.push("trace", event);
        }
        // Contacts and one-shot audio events must remain visible even if successive snapshots match.
        for field in ["contacts", "ground_contacts", "audio_events"] {
            if self.snapshot.get(field).and_then(Value::as_array).is_some_and(|items| !items.is_empty()) {
                self.push(field, self.snapshot[field].clone());
            }
        }
    }

    pub(super) fn snapshot_report(&self, selector: Option<&Selector>, paths: &[String]) -> Result<Value, Box<Diagnostic>> {
        validate_paths(paths)?;
        let value = select(&self.snapshot, selector)?;
        let mut report = self.metadata();
        report["snapshot"] = if paths.is_empty() {
            value
        } else {
            let mut fields = serde_json::Map::new();
            for path in paths {
                let selected = value
                    .pointer(path)
                    .ok_or_else(|| error("SELECTOR_NOT_FOUND", format!("JSON pointer '{path}' does not exist in the selection")))?;
                fields.insert(path.clone(), selected.clone());
            }
            Value::Object(fields)
        };
        report["observation_digest"] = json!(crate::observation_digest(&self.runtime.observe()).expect("snapshot serializes"));
        Ok(report)
    }

    fn journal_report(&self, after: u64, limit: usize) -> Result<Value, Box<Diagnostic>> {
        let mut report = self.metadata();
        self.journal.report(after, limit, &mut report)?;
        Ok(report)
    }
}
