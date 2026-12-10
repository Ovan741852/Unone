//! One developer session: a runtime plus its revision, bounded journal and recording.
//!
//! This file owns the session state and the bookkeeping every command shares (journal,
//! revisions, recording budget, snapshot and journal reports). [`DeveloperSession::execute`]
//! selects the command handler in one match; the handlers live in `commands.rs`.
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::Serialize;
use serde_json::{Value, json};

use super::pointers::{differences, select, validate_paths};
use super::{
    DeveloperRequest, JOURNAL_CAPACITY, MAX_RECORDING_BYTES, MAX_REQUEST_BYTES, RECORDING_CAPACITY,
    Selector, engine_result, error,
};
use crate::{Diagnostic, EngineResult, EngineRuntime};

static NEXT_SESSION: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Serialize)]
struct JournalEntry {
    sequence: u64,
    revision: u64,
    frame: u64,
    kind: String,
    data: Value,
}

/// A runtime and its bounded observation history. All mutations are serialized by its host.
/// Wrapping an existing runtime lets a host expose its real game, rather than a second simulation.
pub struct DeveloperSession {
    pub(super) runtime: EngineRuntime,
    pub(super) id: String,
    revision: u64,
    pub(super) sequence: u64,
    journal: VecDeque<JournalEntry>,
    pub(super) recording: Vec<Value>,
    recording_bytes: usize,
    pub(super) recorded_ticks: u64,
    pub(super) initial_digest: String,
    pub(super) seed: u64,
    pub(super) faulted: bool,
    pub(super) failure_evidence: Option<Value>,
    pub(super) snapshot: Value,
}

impl DeveloperSession {
    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn new(mut runtime: EngineRuntime, seed: u64) -> Self {
        let snapshot = serde_json::to_value(runtime.observe()).expect("snapshot serializes");
        let initial_digest =
            crate::observation_digest(&runtime.observe()).expect("snapshot serializes");
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let id = format!("{nonce:x}-{}", NEXT_SESSION.fetch_add(1, Ordering::Relaxed));
        let traces = runtime.take_developer_trace();
        let mut session = Self {
            runtime,
            id,
            revision: 0,
            sequence: 0,
            journal: VecDeque::new(),
            recording: Vec::new(),
            recording_bytes: 0,
            recorded_ticks: 0,
            initial_digest,
            seed,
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
            return Err(error(
                "SESSION_MISMATCH",
                "Use the session id returned by open; cursors and revisions belong to that session",
            ));
        }
        match request {
            DeveloperRequest::Snapshot {
                selector, paths, ..
            } => self.snapshot_report(selector.as_ref(), &paths),
            DeveloperRequest::Journal { after, limit, .. } => self.journal_report(after, limit),
            DeveloperRequest::Watch {
                after,
                limit,
                selector,
                paths,
                ..
            } => self.watch(after, limit, selector.as_ref(), &paths),
            DeveloperRequest::Step {
                expected_revision,
                frames,
                input,
                ..
            } => self.step(expected_revision, frames, *input),
            DeveloperRequest::Enact {
                expected_revision,
                dry_run,
                operations,
                ..
            } => self.enact(expected_revision, dry_run, operations),
            DeveloperRequest::Perf { .. } => Ok(self.perf()),
            DeveloperRequest::Diagnose { limit, .. } => self.diagnose(limit),
            DeveloperRequest::Recording { .. } => self.recording(),
            DeveloperRequest::Close { .. } => Ok(json!({"session": self.id, "closed": true})),
            DeveloperRequest::Open { .. } | DeveloperRequest::Replay { .. } => unreachable!(),
        }
    }

    pub(super) fn push(&mut self, kind: &str, data: Value) {
        let bytes = serde_json::to_vec(&data).expect("journal serializes").len();
        let data = if bytes > 16 * 1024 {
            json!({"truncated": true, "original_bytes": bytes, "omitted_changes": 1,
                "reason": "Journal entry exceeds 16 KiB; inspect the current snapshot or export the recording"})
        } else {
            data
        };
        self.sequence += 1;
        if self.journal.len() == JOURNAL_CAPACITY {
            self.journal.pop_front();
        }
        self.journal.push_back(JournalEntry {
            sequence: self.sequence,
            revision: self.revision,
            frame: self.snapshot["frame"].as_u64().unwrap_or(0),
            kind: kind.into(),
            data,
        });
    }

    pub(super) fn metadata(&self) -> Value {
        json!({"session": self.id, "revision": self.revision, "cursor": self.sequence,
            "frame": self.snapshot["frame"], "faulted": self.faulted,
            "script_generation": self.runtime.developer_generation(),
            "script_digest": self.runtime.developer_script_digest(),
            "engine_version": env!("CARGO_PKG_VERSION"),
            "execution": crate::execution_mode(),
            "scope": "runtime", "host": "headless", "seed": self.seed,
            "mutation_policy": "temporary_debug_state_patch", "gameplay_authority": "luau_and_input",
            "supported_dimensions": ["3d", "2d"]})
    }

    pub(super) fn check_revision(&self, revision: u64) -> Result<(), Box<Diagnostic>> {
        if self.faulted {
            return Err(error(
                "SESSION_FAULTED",
                "A script failed; inspect the snapshot/journal and open a new session before mutating",
            ));
        }
        if revision != self.revision {
            let mut diagnostic = error(
                "REVISION_CONFLICT",
                format!("Expected {revision}; current revision is {}", self.revision),
            );
            diagnostic.facts = json!({"session": self.id, "expected_revision": revision, "actual_revision": self.revision});
            return Err(diagnostic);
        }
        if self.recording.len() >= RECORDING_CAPACITY {
            return Err(error(
                "RECORDING_FULL",
                "Export the recording and open a new session; no unrecorded mutation was applied",
            ));
        }
        Ok(())
    }

    pub(super) fn capture(&mut self, kind: &str, before: &Value, extra: Value) {
        self.revision += 1;
        self.snapshot = serde_json::to_value(self.runtime.observe()).expect("snapshot serializes");
        let (mut changes, omitted) = differences(before, &self.snapshot);
        if kind == "tick" {
            changes
                .retain(|change| change["path"] != "/frame" && change["path"] != "/time_seconds");
        }
        if kind != "tick" || !changes.is_empty() || omitted > 0 {
            self.push(
                kind,
                json!({"changes": changes, "omitted_changes": omitted, "detail": extra}),
            );
        }
        for event in self.runtime.take_developer_trace() {
            self.push("trace", event);
        }
        // Contacts and one-shot audio events must remain visible even if successive snapshots match.
        for field in ["contacts", "ground_contacts", "audio_events"] {
            if self
                .snapshot
                .get(field)
                .and_then(Value::as_array)
                .is_some_and(|items| !items.is_empty())
            {
                self.push(field, self.snapshot[field].clone());
            }
        }
    }

    pub(super) fn reserve_recording(
        &self,
        request: &impl Serialize,
        tick_count: u64,
        receipt_bytes_per_tick: usize,
    ) -> Result<(), Box<Diagnostic>> {
        if self.recorded_ticks + tick_count > 60_000 {
            return Err(error(
                "RECORDING_FULL",
                "Export the recording and open a new session; recording is limited to 60,000 ticks",
            ));
        }
        let size = serde_json::to_vec(request)
            .map_err(|detail| error("DEVELOPER_REQUEST_INVALID", detail.to_string()))?
            .len();
        if size > MAX_REQUEST_BYTES {
            return Err(error(
                "DEVELOPER_REQUEST_TOO_LARGE",
                "Input/operations must fit within 64 KiB",
            ));
        }
        let per_tick = 96usize.saturating_add(receipt_bytes_per_tick);
        let reserved = (tick_count as usize).saturating_mul(per_tick);
        if (self.recording_bytes + size + 1024).saturating_add(reserved) > MAX_RECORDING_BYTES {
            return Err(error(
                "RECORDING_FULL",
                "Export the recording and open a new session; recording is limited to 16 MiB",
            ));
        }
        Ok(())
    }

    pub(super) fn record(&mut self, command: Value) {
        self.recorded_ticks += command["frames"].as_u64().unwrap_or(0);
        self.recording_bytes += serde_json::to_vec(&command)
            .expect("recording serializes")
            .len();
        self.recording.push(command);
    }

    pub(super) fn snapshot_report(
        &self,
        selector: Option<&Selector>,
        paths: &[String],
    ) -> Result<Value, Box<Diagnostic>> {
        validate_paths(paths)?;
        let value = select(&self.snapshot, selector)?;
        let mut report = self.metadata();
        report["snapshot"] = if paths.is_empty() {
            value
        } else {
            let mut fields = serde_json::Map::new();
            for path in paths {
                let selected = value.pointer(path).ok_or_else(|| {
                    error(
                        "SELECTOR_NOT_FOUND",
                        format!("JSON pointer '{path}' does not exist in the selection"),
                    )
                })?;
                fields.insert(path.clone(), selected.clone());
            }
            Value::Object(fields)
        };
        report["observation_digest"] =
            json!(crate::observation_digest(&self.runtime.observe()).expect("snapshot serializes"));
        Ok(report)
    }

    pub(super) fn journal_report(
        &self,
        after: u64,
        limit: usize,
    ) -> Result<Value, Box<Diagnostic>> {
        if after > self.sequence {
            return Err(error("CURSOR_INVALID", "Cursor is ahead of this session"));
        }
        if !(1..=256).contains(&limit) {
            return Err(error("LIMIT_INVALID", "limit must be 1..256"));
        }
        let oldest = self
            .journal
            .front()
            .map_or(self.sequence + 1, |entry| entry.sequence);
        let entries: Vec<_> = self
            .journal
            .iter()
            .filter(|entry| entry.sequence > after)
            .take(limit)
            .collect();
        let next = entries.last().map_or(after, |entry| entry.sequence);
        let mut report = self.metadata();
        report["entries"] = json!(entries);
        report["next_cursor"] = json!(next);
        report["has_more"] = json!(next < self.sequence);
        report["oldest_cursor"] = json!(oldest);
        report["lost_events"] = json!(after < oldest.saturating_sub(1));
        report["dropped_count"] = json!(oldest.saturating_sub(after.saturating_add(1)));
        Ok(report)
    }
}
