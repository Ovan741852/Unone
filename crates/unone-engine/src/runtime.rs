//! The runtime: one game running, from its script to its observations.
//!
//! [`EngineRuntime`] holds the owners and brings them together; it keeps no
//! state of its own. What each owner does is in its file: the state the host
//! and the API share (cells.rs), the VM and the game's functions (script.rs),
//! where the script comes from (script_files.rs), one frame as a transaction
//! (frame.rs), and what is measured (measurements.rs).
use std::collections::BTreeMap;

#[cfg(feature = "dev-tools")]
use crate::world::WorldSnapshot;
use crate::{diagnostics::Diagnostic, project::ProjectConfig, project_paths::ProjectPaths, systems::SystemSettings};

const FIXED_DT: f64 = 1.0 / 60.0;

// Building a runtime and loading its script.
mod construct;
mod script;
mod script_error;
mod script_files;
mod script_load;
mod script_modules;
mod source_project;
// One frame: the input it admits, the transaction, rollback checkpoints, runs.
mod frame;
mod input;
mod rollback;
mod run;
// State the Engine API reads and writes, and the API itself.
mod bindings;
mod cells;
mod deferred_data;
mod host_time;
#[cfg(feature = "jobs")]
mod jobs;
mod random;
mod save_state;
mod spatial;
mod spatial_metrics;
mod sprite_resources;
mod ui_viewport;
// What hosts hand the runtime and what it reports back.
mod digest;
mod host_work;
mod measurements;
mod reports;
// Developer and preview tools.
#[cfg(feature = "dev-tools")]
mod analyzer;
#[cfg(feature = "preview-tools")]
mod memory;
#[cfg(feature = "preview-tools")]
mod preview;
#[cfg(feature = "preview-tools")]
mod profiling;
#[cfg(feature = "dev-tools")]
mod replay_adapter;
#[cfg(feature = "dev-tools")]
pub(crate) mod script_watchdog;
#[cfg(feature = "dev-tools")]
mod test_suite;
#[cfg(all(test, feature = "dev-tools"))]
mod tests;
#[cfg(feature = "preview-tools")]
mod ui_churn;
#[cfg(all(test, feature = "ui", feature = "preview-tools"))]
mod ui_reuse_tests;
#[cfg(all(test, feature = "ui"))]
mod ui_snapshot_tests;

pub use deferred_data::DataHost;
pub use digest::{encode_observation, observation_digest};
pub use host_time::HostTimeReading;
#[cfg(feature = "dev-tools")]
pub(crate) use host_time::require_replayable;
pub use host_work::{JobsHost, SpatialHost};
#[cfg(feature = "preview-tools")]
pub use preview::{DebugControl, DebugTab, PreviewRequest};
#[cfg(feature = "dev-tools")]
pub use replay_adapter::ReplayAdapter;
pub use reports::{CheckReport, RunReport, TestCaseReport, TestFailure, TestSuiteReport, TraceEvent, TypeCheckReport};
pub use rollback::Checkpoint;
#[cfg(feature = "dev-tools")]
pub use script_modules::read_from_disk as read_script_modules;
pub use script_modules::{MAX_SCRIPT_MODULES, ScriptModuleSources};
pub use source_project::SourceProject;
pub use spatial::SpatialTask;
#[cfg(feature = "dev-tools")]
pub use test_suite::{SelectedTest, TestSelection, test_suite_diagnostics};

use script_error::{recoverable_update_error, script_diagnostic};

pub struct EngineRuntime {
    /// The state the host and the Luau API share.
    cells: cells::ApiState,
    config: ProjectConfig,
    paths: ProjectPaths,
    systems: SystemSettings,
    script: script::Script,
    #[cfg(feature = "dev-tools")]
    files: script_files::ScriptFiles,
    measurements: measurements::Measurements,
}

impl EngineRuntime {
    /// UI-only work: no Game.update, input consumption or world-frame advance.
    /// renderItem is a pure view callback, never a gameplay callback.
    pub fn ui_request(&mut self, request: serde_json::Value) -> Result<(), String> {
        if !self.systems.is_enabled("ui") {
            return Err("UI_SYSTEM_DISABLED".into());
        }
        self.script.view_ui(request).map_err(|e| e.to_string())
    }

    /// The spatial batches, for the host that runs them.
    pub fn spatial(&self) -> SpatialHost<'_> {
        SpatialHost(self)
    }

    /// The jobs, for the host that runs them.
    pub fn jobs(&self) -> JobsHost<'_> {
        JobsHost(self)
    }

    /// On-demand data, for the host that reads it.
    pub fn data_assets(&self) -> DataHost<'_> {
        DataHost(self)
    }

    /// Host time, for the host that records or replays it.
    pub fn host_time(&self) -> HostTimeReading<'_> {
        HostTimeReading(self)
    }

    /// Game.replay, for the tool that reproduces a recording.
    #[cfg(feature = "dev-tools")]
    pub fn replay_adapter(&self) -> ReplayAdapter<'_> {
        ReplayAdapter(self)
    }

    fn script_error(&self, message: impl ToString) -> Box<Diagnostic> {
        Box::new(script_diagnostic(&self.paths, message.to_string()))
    }

    /// The policy in force; strict unless the host's load payload chose one.
    pub fn error_policy(&self) -> crate::ErrorPolicy {
        self.cells.errors.borrow().policy()
    }

    /// Change how later ticks and publishes answer recoverable errors.
    /// Counts already recovered stay, but the consecutive run starts over.
    pub fn set_error_policy(&mut self, policy: crate::ErrorPolicy) -> Result<(), Box<Diagnostic>> {
        policy.validate().map_err(|e| Box::new(Diagnostic::error("ERROR_POLICY_INVALID", "Invalid error policy", e)))?;
        self.cells.errors.borrow_mut().set_policy(policy);
        Ok(())
    }

    /// What a lenient policy has recovered from; None until the first recovery.
    pub fn recovered_errors(&self) -> Option<crate::RecoveredErrors> {
        self.cells.errors.borrow().report()
    }

    /// The image groups the game wants held, outside World. `groups` is
    /// present only when they changed since revision `after`.
    pub fn image_group_plan_since(&self, after: Option<u64>) -> crate::ImageGroupPlanUpdate {
        self.cells.image_groups.borrow().plan_since(after)
    }

    /// Changes only when the game records an `api.profile.mark`, so a host can
    /// poll it every frame and read the marks themselves only then.
    pub fn profile_marks_revision(&self) -> u64 {
        self.cells.script_profile.borrow().marks_revision()
    }

    /// The game's `api.profile.mark` milestones after sequence `after` (0 for all),
    /// with their world frames. Outside World: never part of a snapshot or digest.
    pub fn profile_marks_since(&self, after: u64) -> crate::ProfileMarksUpdate {
        self.cells.script_profile.borrow().marks_since(after)
    }

    /// Bytes the main Luau VM holds right now, garbage not yet collected
    /// included. Reading it never collects, so a host may read it every frame.
    pub fn luau_heap_bytes(&self) -> usize {
        self.script.heap_bytes()
    }

    /// Every object the main Luau VM holds, as JSON, after its garbage was collected (scripts/heap-dump.mjs reads it).
    /// None when the system has no room for it. It takes seconds for a large heap: for tools only.
    pub fn heap_dump(&self) -> Option<String> {
        self.script.lua().gc_collect().ok()?;
        Some(self.script.lua().heap_dump().ok()?.to_json().to_owned())
    }

    /// Name this project reports itself as.
    pub fn project_name(&self) -> &str {
        &self.config.name
    }

    /// The screen the project declares it is designed for, if it does.
    pub fn display(&self) -> Option<crate::DisplayConfig> {
        self.config.display
    }

    /// Return only the semantic observations used by host-side agents.
    ///
    /// Unlike `observe`, this avoids cloning the complete world snapshot
    /// (entities, particles, UI, and jobs) for frequent polling requests.
    pub fn semantic_observations(&self) -> BTreeMap<String, serde_json::Value> {
        self.cells.observations.borrow().to_owned_map()
    }

    /// Current simulation frame without constructing a world snapshot.
    pub fn current_frame(&self) -> u64 {
        self.cells.frame()
    }

    #[cfg(feature = "dev-tools")]
    pub(crate) fn developer_generation(&self) -> u64 {
        self.files.generation()
    }

    #[cfg(feature = "dev-tools")]
    pub(crate) fn developer_script_digest(&self) -> &str {
        self.files.digest()
    }

    #[cfg(feature = "dev-tools")]
    pub(crate) fn take_developer_trace(&mut self) -> Vec<serde_json::Value> {
        std::mem::take(&mut *self.cells.trace.borrow_mut())
            .into_iter()
            .map(|event| serde_json::to_value(event).expect("trace serializes"))
            .collect()
    }

    /// A developer batch, whole or not at all; the caller serializes this between simulation ticks.
    #[cfg(feature = "dev-tools")]
    pub(crate) fn enact_developer(
        &mut self,
        operations: &[crate::world_edits::EnactOperation],
        dry_run: bool,
    ) -> Result<(WorldSnapshot, Vec<serde_json::Value>), Box<Diagnostic>> {
        self.cells.enact(operations, &self.systems, dry_run)
    }
}
