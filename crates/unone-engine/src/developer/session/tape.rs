//! What a session keeps of its past: a journal of what changed, which rotates,
//! and a recording of what was asked, which refuses to grow past its bounds so
//! that it always replays whole.
use std::collections::VecDeque;

use serde::Serialize;
use serde_json::{Value, json};

use super::super::{JOURNAL_CAPACITY, MAX_RECORDING_BYTES, MAX_REQUEST_BYTES, RECORDING_CAPACITY, error};
use crate::Diagnostic;

#[derive(Debug, Clone, Serialize)]
struct JournalEntry {
    sequence: u64,
    revision: u64,
    frame: u64,
    kind: String,
    data: Value,
}

/// The newest entries, each with a number that only goes up.
#[derive(Default)]
pub(super) struct Journal {
    entries: VecDeque<JournalEntry>,
    sequence: u64,
}

impl Journal {
    pub(super) fn push(&mut self, kind: &str, revision: u64, frame: u64, data: Value) {
        let bytes = serde_json::to_vec(&data).expect("journal serializes").len();
        let data = if bytes > 16 * 1024 {
            json!({"truncated": true, "original_bytes": bytes, "omitted_changes": 1,
                "reason": "Journal entry exceeds 16 KiB; inspect the current snapshot or export the recording"})
        } else {
            data
        };
        self.sequence += 1;
        if self.entries.len() == JOURNAL_CAPACITY {
            self.entries.pop_front();
        }
        self.entries.push_back(JournalEntry { sequence: self.sequence, revision, frame, kind: kind.into(), data });
    }

    /// The number of the newest entry.
    pub(super) fn cursor(&self) -> u64 {
        self.sequence
    }

    /// Adds to `report` the entries after `after`, at most `limit`, and what was lost before them.
    pub(super) fn report(&self, after: u64, limit: usize, report: &mut Value) -> Result<(), Box<Diagnostic>> {
        if after > self.sequence {
            return Err(error("CURSOR_INVALID", "Cursor is ahead of this session"));
        }
        if !(1..=256).contains(&limit) {
            return Err(error("LIMIT_INVALID", "limit must be 1..256"));
        }
        let oldest = self.entries.front().map_or(self.sequence + 1, |entry| entry.sequence);
        let entries: Vec<_> = self.entries.iter().filter(|entry| entry.sequence > after).take(limit).collect();
        let next = entries.last().map_or(after, |entry| entry.sequence);
        report["entries"] = json!(entries);
        report["next_cursor"] = json!(next);
        report["has_more"] = json!(next < self.sequence);
        report["oldest_cursor"] = json!(oldest);
        report["lost_events"] = json!(after < oldest.saturating_sub(1));
        report["dropped_count"] = json!(oldest.saturating_sub(after.saturating_add(1)));
        Ok(())
    }
}

/// Every command since the session opened, for an independent replay.
#[derive(Default)]
pub(super) struct Recording {
    commands: Vec<Value>,
    bytes: usize,
    ticks: u64,
}

impl Recording {
    pub(super) fn commands(&self) -> &[Value] {
        &self.commands
    }

    pub(super) fn ticks(&self) -> u64 {
        self.ticks
    }

    pub(super) fn has_room(&self) -> Result<(), Box<Diagnostic>> {
        if self.commands.len() >= RECORDING_CAPACITY {
            return Err(error("RECORDING_FULL", "Export the recording and open a new session; no unrecorded mutation was applied"));
        }
        Ok(())
    }

    /// Fails unless `request` and what its ticks will add still fit.
    pub(super) fn reserve(&self, request: &impl Serialize, tick_count: u64, receipt_bytes_per_tick: usize) -> Result<(), Box<Diagnostic>> {
        if self.ticks + tick_count > 60_000 {
            return Err(error("RECORDING_FULL", "Export the recording and open a new session; recording is limited to 60,000 ticks"));
        }
        let size = serde_json::to_vec(request).map_err(|detail| error("DEVELOPER_REQUEST_INVALID", detail.to_string()))?.len();
        if size > MAX_REQUEST_BYTES {
            return Err(error("DEVELOPER_REQUEST_TOO_LARGE", "Input/operations must fit within 64 KiB"));
        }
        let per_tick = 96usize.saturating_add(receipt_bytes_per_tick);
        let reserved = (tick_count as usize).saturating_mul(per_tick);
        if (self.bytes + size + 1024).saturating_add(reserved) > MAX_RECORDING_BYTES {
            return Err(error("RECORDING_FULL", "Export the recording and open a new session; recording is limited to 16 MiB"));
        }
        Ok(())
    }

    pub(super) fn add(&mut self, command: Value) {
        self.ticks += command["frames"].as_u64().unwrap_or(0);
        self.bytes += serde_json::to_vec(&command).expect("recording serializes").len();
        self.commands.push(command);
    }
}
