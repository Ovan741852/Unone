//! The per-session developer commands that do more than read one report: watch, step,
//! enact, perf, diagnose and recording. `DeveloperSession::execute` selects them.
use serde_json::{Value, json};

use super::pointers::{differences, paths_overlap, selector_prefix};
use super::session::DeveloperSession;
use super::{EnactOperation, MAX_RECORDING_BYTES, Selector, error};
use crate::{DataAssetReceipt, Diagnostic, InputFrame};

/// What a step's ticks produced, for its recording entry and its report.
struct StepTape {
    digests: Vec<String>,
    data_assets: Vec<Vec<DataAssetReceipt>>,
    failure: Option<Diagnostic>,
}

impl DeveloperSession {
    /// Incremental polling: journal entries after a cursor, filtered to the selection,
    /// plus the selection's current value. Never advances the runtime.
    pub(super) fn watch(
        &self,
        after: u64,
        limit: usize,
        selector: Option<&Selector>,
        paths: &[String],
    ) -> Result<Value, Box<Diagnostic>> {
        let mut report = self.journal_report(after, limit)?;
        report["current"] = self.watched_selection(selector, paths)?;
        report["mode"] = json!("poll");
        // Filter state deltas by selected source paths. Semantic events remain explicit.
        // Array indices are not stable identities; retain the full parent delta for UI/effects.
        let prefix = match selector {
            Some(Selector::Ui { .. }) => "/ui/children".into(),
            Some(Selector::Effect { .. }) => "/effects".into(),
            _ => selector_prefix(&self.snapshot, selector)?,
        };
        let prefixes: Vec<String> = if paths.is_empty() {
            vec![prefix.clone()]
        } else {
            paths.iter().map(|path| format!("{prefix}{path}")).collect()
        };
        if let Some(entries) = report["entries"].as_array_mut() {
            retain_watched_changes(entries, &prefixes);
        }
        Ok(report)
    }

    /// The selection's current report, or the session metadata with a null snapshot when
    /// the selector or one of the pointers no longer resolves.
    fn watched_selection(
        &self,
        selector: Option<&Selector>,
        paths: &[String],
    ) -> Result<Value, Box<Diagnostic>> {
        match self.snapshot_report(selector, paths) {
            Ok(mut current) => {
                current["selection_exists"] = json!(true);
                Ok(current)
            }
            Err(diagnostic) if diagnostic.code == "SELECTOR_NOT_FOUND" => {
                let mut current = self.metadata();
                current["snapshot"] = Value::Null;
                current["selection_exists"] = json!(false);
                Ok(current)
            }
            Err(diagnostic) => Err(diagnostic),
        }
    }

    /// Runs 1..600 ticks with the same input, recording each tick's digest. A failed tick
    /// faults the session, is still recorded, and is returned as the error with the
    /// session report in its facts.
    pub(super) fn step(
        &mut self,
        expected_revision: u64,
        frames: u64,
        input: InputFrame,
    ) -> Result<Value, Box<Diagnostic>> {
        let data_budget = self.admit_step(expected_revision, frames, &input)?;
        let tape = self.run_ticks(frames, &input, data_budget);
        self.finish_step(frames, &input, data_budget, tape)
    }

    /// Every check that can reject a step before it ticks, in the order they run. Returns
    /// the per-tick data-receipt bytes the recording must reserve.
    fn admit_step(
        &self,
        expected_revision: u64,
        frames: u64,
        input: &InputFrame,
    ) -> Result<usize, Box<Diagnostic>> {
        self.check_revision(expected_revision)?;
        if !(1..=600).contains(&frames) {
            return Err(error(
                "STEP_INVALID",
                "frames must be 1..600; input repeats each tick, use separate steps for press/release",
            ));
        }
        if input.physical.is_some() {
            if frames != 1 {
                return Err(error(
                    "INPUT_PHYSICAL_STEP_SINGLE_TICK",
                    "One ordered physical batch belongs to exactly one tick; submit distinct batches in separate steps",
                ));
            }
            input.validate()?;
        }
        let data_budget = if input.data_assets.is_none() {
            self.runtime.data_receipt_recording_bound()
        } else {
            0
        };
        if data_budget > 0 || input.data_assets.is_some() {
            input.validate()?;
        }
        self.reserve_recording(input, frames, data_budget)?;
        if let Some(pointer) = &input.pointer {
            crate::world::validate_vec2(pointer.position, "Pointer position")?;
            if let Some(screen) = pointer.screen_position {
                crate::world::validate_vec2(screen, "Pointer screen position")?;
            }
        }
        Ok(data_budget)
    }

    fn run_ticks(&mut self, frames: u64, input: &InputFrame, data_budget: usize) -> StepTape {
        let mut tape = StepTape {
            digests: Vec::new(),
            data_assets: Vec::new(),
            failure: None,
        };
        for _ in 0..frames {
            let before = self.snapshot.clone();
            match self.runtime.tick_with_input(input) {
                Ok(_) => self.capture("tick", &before, json!({})),
                Err(diagnostic) => {
                    self.record_tick_failure(&before, input, &diagnostic, tape.digests.len());
                    tape.failure = Some(*diagnostic);
                }
            }
            tape.digests.push(
                crate::observation_digest(&self.runtime.observe()).expect("snapshot serializes"),
            );
            if data_budget > 0 {
                tape.data_assets
                    .push(self.runtime.last_data_receipts().unwrap_or_default());
            }
            if tape.failure.is_some() {
                break;
            }
        }
        tape
    }

    /// Faults the session, journals the failed tick and keeps bounded failure evidence.
    fn record_tick_failure(
        &mut self,
        before: &Value,
        input: &InputFrame,
        diagnostic: &Diagnostic,
        tick_index: usize,
    ) {
        self.faulted = true;
        let attempted_frame = before["frame"].as_u64().unwrap_or(0) + 1;
        self.capture("runtime_failed", before, json!({"diagnostic": diagnostic}));
        let (changes, omitted) = differences(before, &self.snapshot);
        let evidence = json!({"diagnostic":diagnostic,
            "attempted_frame":attempted_frame,"completed_frame":before["frame"],
            "command_index":self.recording.len(),"tick_index":tick_index,
            "input":input,"partial_changes":changes,"omitted_changes":omitted,
            "after_digest":crate::observation_digest(&self.runtime.observe()).ok()});
        // Keep a separate bounded failure record even if journal traces rotate.
        self.failure_evidence = Some(
            if serde_json::to_vec(&evidence)
                .expect("evidence serializes")
                .len()
                <= 64 * 1024
            {
                evidence
            } else {
                json!({"truncated":true,"code":diagnostic.code,"attempted_frame":attempted_frame,
                "command_index":self.recording.len(),"tick_index":tick_index,
                "reason":"Failure evidence exceeds 64 KiB; export recording and inspect snapshot separately"})
            },
        );
    }

    /// Records the step (including a failed one), then reports the session.
    fn finish_step(
        &mut self,
        frames: u64,
        input: &InputFrame,
        data_budget: usize,
        tape: StepTape,
    ) -> Result<Value, Box<Diagnostic>> {
        let StepTape {
            digests,
            data_assets,
            failure,
        } = tape;
        let mut command = json!({"command": "step", "frames": frames, "input": input,
            "digests": digests, "failure": failure.as_ref().map(|diagnostic| json!({"code": diagnostic.code}))});
        if data_budget > 0 {
            command["data_assets"] = json!(data_assets);
        }
        self.record(command);
        let mut report = self.snapshot_report(None, &[])?;
        report["completed_frames"] = json!(digests.len() - usize::from(failure.is_some()));
        if let Some(mut diagnostic) = failure {
            report["runtime_facts"] = diagnostic.facts;
            diagnostic.facts = report;
            return Err(Box::new(diagnostic));
        }
        Ok(report)
    }

    /// Previews (dry run) or applies one atomic batch of transient edits.
    pub(super) fn enact(
        &mut self,
        expected_revision: u64,
        dry_run: bool,
        operations: Vec<EnactOperation>,
    ) -> Result<Value, Box<Diagnostic>> {
        self.check_revision(expected_revision)?;
        self.reserve_recording(&operations, 0, 0)?;
        let before = self.snapshot.clone();
        let (candidate, results) = self.runtime.enact_developer(&operations, dry_run)?;
        let candidate = serde_json::to_value(candidate).expect("snapshot serializes");
        let (changes, omitted) = differences(&before, &candidate);
        if !dry_run {
            self.capture(
                "enacted",
                &before,
                json!({"operations": operations, "results": results}),
            );
            self.record(json!({"command": "enact", "operations": operations,
                "digest": crate::observation_digest(&self.runtime.observe()).expect("snapshot serializes")}));
        }
        let mut report = self.metadata();
        report["dry_run"] = json!(dry_run);
        report["changes"] = json!(changes);
        report["omitted_changes"] = json!(omitted);
        report["results"] = json!(results);
        Ok(report)
    }

    pub(super) fn perf(&self) -> Value {
        let mut report = self.metadata();
        report["performance"] = json!(self.runtime.developer_performance());
        report["jobs"] = json!(self.runtime.jobs_report());
        report["measurement_scope"] = json!(
            "runtime script/physics/observe; excludes rendering, transport and developer diff overhead"
        );
        report
    }

    /// A bounded evidence pack after a failed tick, read without rerunning anything.
    pub(super) fn diagnose(&self, limit: usize) -> Result<Value, Box<Diagnostic>> {
        if !(1..=256).contains(&limit) {
            return Err(error("LIMIT_INVALID", "limit must be 1..256"));
        }
        let mut report = self.metadata();
        report["schema_version"] = json!(1);
        report["failure"] = json!(self.failure_evidence);
        report["journal"] =
            self.journal_report(self.sequence.saturating_sub(limit as u64), limit)?;
        report["recording"] = json!({"commands":self.recording.len(),"requested_ticks":self.recorded_ticks,
            "export_request":{"command":"recording","session":self.id},"automatic_replay":false,
            "limitation":"Recording is not a source/asset archive. Replay is an explicit independent runtime."});
        report["next_requests"] = json!([
            {"command":"snapshot","session":self.id,"paths":["/observations"]},
            {"command":"perf","session":self.id},
            {"command":"recording","session":self.id}
        ]);
        report["capabilities"] = json!({"read_only":true,"tick_stepping":true,"post_failure_inspection":true,
            "line_breakpoints":false,"all_luau_locals":false,"attach_external_preview":false,
            "automatic_fix":false,"paired_production_validation_required":true});
        Ok(report)
    }

    /// The exported recording: inputs, edits and expected digests for an independent replay.
    pub(super) fn recording(&self) -> Result<Value, Box<Diagnostic>> {
        if self.runtime.host_time_report()["fault"].is_string() {
            return Err(error(
                "HOST_TIME_FAILED_RECORDING_UNSUPPORTED",
                "A failed clock transaction is not a replayable committed tape; preserve diagnosis and open a fresh session",
            ));
        }
        let mut value = json!({"schema_version": 1, "seed": self.seed,
        "initial_digest": self.initial_digest, "commands": self.recording,
        "script_digest": self.runtime.developer_script_digest(), "engine_version": env!("CARGO_PKG_VERSION"),
        "scope": "runtime commands; replay against the same project sources and engine version"});
        if self
            .recording
            .iter()
            .any(|command| command["input"].get("physical").is_some())
        {
            value["physical_input_profile"] = json!(crate::physical_input::PROFILE);
        }
        if let Some(tape) = self.runtime.host_time_recorded_prefix() {
            value["host_time"] = json!(tape);
        }
        if serde_json::to_vec(&value)
            .expect("recording serializes")
            .len()
            > MAX_RECORDING_BYTES
        {
            return Err(error(
                "RECORDING_FULL",
                "Recording including host-time inputs exceeds 16 MiB",
            ));
        }
        Ok(value)
    }
}

/// Drops changes outside the watched prefixes, then tick entries left with no change.
fn retain_watched_changes(entries: &mut Vec<Value>, prefixes: &[String]) {
    for entry in entries.iter_mut() {
        if let Some(changes) = entry
            .get_mut("data")
            .and_then(|data| data.get_mut("changes"))
            .and_then(Value::as_array_mut)
        {
            changes.retain(|change| {
                prefixes
                    .iter()
                    .any(|prefix| paths_overlap(prefix, change["path"].as_str().unwrap_or("")))
            });
        }
    }
    entries.retain(|entry| {
        entry["data"].get("changes").is_none()
            || entry["data"]["changes"]
                .as_array()
                .is_some_and(|changes| !changes.is_empty())
            || entry["data"]["omitted_changes"].as_u64().unwrap_or(0) > 0
            || entry["kind"] != "tick"
    });
}
