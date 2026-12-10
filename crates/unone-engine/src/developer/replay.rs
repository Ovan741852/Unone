//! Independent replay of an exported recording in a fresh runtime, reporting the first
//! command/tick whose digest or failure differs.
//!
//! [`replay`] runs the named steps in a fixed order: parse and bound the recording,
//! validate every command, load the runtime, check the initial digest, then replay.
use std::path::Path;

use serde::Deserialize;
use serde_json::{Value, json};

use super::session::DeveloperSession;
use super::{EnactOperation, MAX_RECORDING_BYTES, RECORDING_CAPACITY, error};
use crate::{DataAssetReceipt, Diagnostic, EngineRuntime, InputFrame};

#[derive(Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub(super) struct Recording {
    schema_version: u32,
    seed: u64,
    initial_digest: String,
    commands: Vec<RecordedCommand>,
    scope: String,
    script_digest: String,
    engine_version: String,
    #[serde(default, deserialize_with = "crate::physical_input::present")]
    physical_input_profile: Option<String>,
    #[serde(default)]
    host_time: Option<crate::HostTimeTape>,
}

#[derive(Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
struct RecordedFailure {
    code: String,
}

#[derive(Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(tag = "command", rename_all = "snake_case", deny_unknown_fields)]
enum RecordedCommand {
    Step {
        frames: u64,
        input: Box<InputFrame>,
        #[serde(default, deserialize_with = "crate::physical_input::present")]
        data_assets: Option<Vec<Vec<crate::DataAssetReceipt>>>,
        digests: Vec<String>,
        failure: Option<RecordedFailure>,
    },
    Enact {
        operations: Vec<EnactOperation>,
        digest: String,
    },
}

pub(super) fn replay(project: &Path, value: Value) -> Result<Value, Box<Diagnostic>> {
    let recording = parse_recording(value)?;
    validate_commands(&recording.commands)?;
    let runtime = load_runtime(project, recording.seed, recording.host_time)?;
    let mut session = DeveloperSession::new(runtime, recording.seed);
    let source_changed = recording.script_digest != session.runtime.developer_script_digest();
    let engine_changed = recording.engine_version != env!("CARGO_PKG_VERSION");
    if session.initial_digest != recording.initial_digest {
        return Err(error(
            "REPLAY_DIVERGED",
            "Initial state differs; use the recorded project sources and engine version",
        ));
    }
    for (index, command) in recording.commands.into_iter().enumerate() {
        match command {
            RecordedCommand::Enact { operations, digest } => {
                replay_enact(&mut session, index, &operations, &digest)?
            }
            RecordedCommand::Step {
                input,
                digests,
                failure,
                data_assets,
                ..
            } => replay_step(
                &mut session,
                index,
                *input,
                &digests,
                failure.as_ref(),
                data_assets.as_deref(),
            )?,
        }
        session.runtime.take_developer_trace();
    }
    session
        .runtime
        .host_time_replay_complete()
        .map_err(|detail| error("HOST_TIME_REPLAY_MISMATCH", detail))?;
    Ok(
        json!({"identical": true, "reproduced_failure": session.faulted,
        "script_changed": source_changed, "engine_version_changed": engine_changed,
        "world": session.runtime.observe(), "performance": session.runtime.developer_performance(),
        "measurement_scope": "runtime only; timing is excluded from replay equality"}),
    )
}

/// Size, shape, physical-input profile and schema checks, in that order; the profile is
/// checked before the schema version and the command-count bound.
fn parse_recording(value: Value) -> Result<Recording, Box<Diagnostic>> {
    if serde_json::to_vec(&value).expect("JSON serializes").len() > MAX_RECORDING_BYTES + 4096 {
        return Err(error("RECORDING_INVALID", "Recording exceeds 16 MiB"));
    }
    let recording: Recording = serde_json::from_value(value)
        .map_err(|detail| error("RECORDING_INVALID", detail.to_string()))?;
    let physical = recording.commands.iter().any(
        |command| matches!(command,RecordedCommand::Step{input,..} if input.physical.is_some()),
    );
    if physical.then_some(crate::physical_input::PROFILE)
        != recording.physical_input_profile.as_deref()
    {
        return Err(error(
            "INPUT_PHYSICAL_RECORDING_PROFILE",
            "Physical replay requires matching explicit profile",
        ));
    }
    if recording.schema_version != 1
        || recording.commands.len() > RECORDING_CAPACITY
        || recording.scope.is_empty()
    {
        return Err(error(
            "RECORDING_INVALID",
            "Unsupported schema or recording bounds",
        ));
    }
    Ok(recording)
}

/// Every command's own checks, in command order, then the total tick bound.
fn validate_commands(commands: &[RecordedCommand]) -> Result<(), Box<Diagnostic>> {
    let mut tick_budget = 0;
    for (index, command) in commands.iter().enumerate() {
        tick_budget += command.validate(index + 1 == commands.len())?;
    }
    if tick_budget > 60_000 {
        return Err(error(
            "RECORDING_INVALID",
            "Replay is limited to 60,000 ticks",
        ));
    }
    Ok(())
}

impl RecordedCommand {
    /// Checks one command and returns the ticks it replays. A step checks its physical
    /// batch (validated before its single-tick rule), then its data tape, then its
    /// frame/digest counts, then that no command follows a failure.
    fn validate(&self, is_last: bool) -> Result<u64, Box<Diagnostic>> {
        match self {
            RecordedCommand::Step {
                frames,
                digests,
                failure,
                input,
                data_assets,
            } => {
                if input.physical.is_some() {
                    input.validate()?;
                    if *frames != 1 {
                        return Err(error(
                            "INPUT_PHYSICAL_STEP_SINGLE_TICK",
                            "Physical batch cannot repeat across ticks",
                        ));
                    }
                }
                if let Some(tape) = data_assets {
                    if tape.len() != digests.len() || input.data_assets.is_some() {
                        return Err(error(
                            "RECORDING_INVALID",
                            "On-demand data requires exactly one receipt list per attempted tick",
                        ));
                    }
                    for rows in tape {
                        crate::DataAssetReceipt::validate(rows)
                            .map_err(|e| error("RECORDING_INVALID", e))?;
                    }
                }
                if !(1..=600).contains(frames)
                    || digests.is_empty()
                    || digests.len() as u64 > *frames
                    || (failure.is_none() && digests.len() as u64 != *frames)
                {
                    return Err(error(
                        "RECORDING_INVALID",
                        "Invalid step frame/digest count",
                    ));
                }
                if failure.is_some() && !is_last {
                    return Err(error(
                        "RECORDING_INVALID",
                        "No commands may follow a failed tick",
                    ));
                }
                Ok(*frames)
            }
            RecordedCommand::Enact { operations, .. }
                if operations.is_empty() || operations.len() > 64 =>
            {
                Err(error("RECORDING_INVALID", "Invalid enact operation count"))
            }
            RecordedCommand::Enact { .. } => Ok(0),
        }
    }
}

/// A recording with host time replays only its tape; without one, a project that enables
/// host time is rejected rather than sampling the live clock.
fn load_runtime(
    project: &Path,
    seed: u64,
    host_time: Option<crate::HostTimeTape>,
) -> Result<EngineRuntime, Box<Diagnostic>> {
    if let Some(tape) = host_time {
        return EngineRuntime::load_with_host_time(
            project,
            seed,
            crate::HostTimeConfig::Replay { tape },
        );
    }
    let (config, _) = crate::ProjectPaths::discover(project)?;
    if config.host_time.is_some() {
        return Err(error(
            "HOST_TIME_REPLAY_TAPE_MISSING",
            "Enabled host time requires recorded inputs; replay must not sample the live clock",
        ));
    }
    EngineRuntime::load_with_seed(project, seed)
}

fn replay_enact(
    session: &mut DeveloperSession,
    index: usize,
    operations: &[EnactOperation],
    digest: &str,
) -> Result<(), Box<Diagnostic>> {
    if let Err(failure) = session.runtime.enact_developer(operations, false) {
        let mut diagnostic = error(
            "REPLAY_DIVERGED",
            "A recorded Enact batch is no longer accepted",
        );
        diagnostic.facts = json!({"command_index": index, "actual_failure": failure});
        return Err(diagnostic);
    }
    let actual =
        crate::observation_digest(&session.runtime.observe()).expect("snapshot serializes");
    if actual != digest {
        return Err(replay_divergence(index, None, digest, &actual));
    }
    Ok(())
}

/// Replays one recorded step tick by tick; the recorded failure belongs to its last tick.
fn replay_step(
    session: &mut DeveloperSession,
    index: usize,
    mut input: InputFrame,
    digests: &[String],
    failure: Option<&RecordedFailure>,
    data_assets: Option<&[Vec<DataAssetReceipt>]>,
) -> Result<(), Box<Diagnostic>> {
    for (tick, expected) in digests.iter().enumerate() {
        if let Some(tape) = data_assets {
            input.data_assets = Some(tape[tick].clone());
        }
        if input.data_assets.is_none() && session.runtime.last_data_receipts().is_some() {
            return Err(error(
                "DEFERRED_DATA_TAPE_MISSING",
                "Replay needs recorded data receipts on each tick",
            ));
        }
        let result = session.runtime.tick_with_input(&input);
        let actual =
            crate::observation_digest(&session.runtime.observe()).expect("snapshot serializes");
        let expected_failure = if tick + 1 == digests.len() {
            failure.map(|diagnostic| diagnostic.code.as_str())
        } else {
            None
        };
        let actual_failure = result
            .as_ref()
            .err()
            .map(|diagnostic| diagnostic.code.as_str());
        if actual != *expected || expected_failure != actual_failure {
            let mut diagnostic = replay_divergence(index, Some(tick), expected, &actual);
            diagnostic.facts["expected_failure"] = json!(expected_failure);
            diagnostic.facts["actual_failure"] = json!(actual_failure);
            return Err(diagnostic);
        }
    }
    if failure.is_some() {
        session.faulted = true;
    }
    Ok(())
}

fn replay_divergence(
    command: usize,
    tick: Option<usize>,
    expected: &str,
    actual: &str,
) -> Box<Diagnostic> {
    let mut diagnostic = error(
        "REPLAY_DIVERGED",
        "The first differing command/tick is reported in facts (zero-based)",
    );
    diagnostic.facts = json!({"command_index": command, "tick_index": tick, "expected_digest": expected, "actual_digest": actual});
    diagnostic
}
