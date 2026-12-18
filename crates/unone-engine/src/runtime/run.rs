//! Headless runs: a fixed number of frames, optionally fed an input sequence,
//! reported with the final observation, save, trace and timings.

#[cfg(feature = "dev-tools")]
use std::{fs, rc::Rc};

#[cfg(feature = "dev-tools")]
use super::analyzer::project_scripts;
use super::{EngineRuntime, FIXED_DT, RunReport, observation_digest};
use crate::{
    diagnostics::{Diagnostic, EngineResult},
    performance::PerformanceReport,
    project::InputFrame,
};

impl EngineRuntime {
    pub fn run(&mut self, frames: u64, seed: u64) -> EngineResult<RunReport> {
        self.run_internal(frames, seed, None)
    }

    pub fn run_with_input_sequence(&mut self, frames: u64, seed: u64, input_sequence: &[InputFrame]) -> EngineResult<RunReport> {
        self.run_internal(frames, seed, Some(input_sequence))
    }

    fn run_internal(&mut self, frames: u64, seed: u64, input_sequence: Option<&[InputFrame]>) -> EngineResult<RunReport> {
        // A headless run is a measurement, so it counts what its UI republishes.
        #[cfg(feature = "dev-tools")]
        self.cells.ui_churn.borrow_mut().measure_run();
        #[cfg(feature = "dev-tools")]
        let mut actions = crate::input_actions::RunActions::new(self.cells.input.borrow().down.keys(), input_sequence);
        // A sequence shorter than the run feeds empty frames after its end.
        let idle = InputFrame::default();
        for frame_index in 0..frames {
            let tick = match input_sequence {
                Some(sequence) => self.tick_with_input(sequence.get(frame_index as usize).unwrap_or(&idle)),
                None => self.tick(),
            };
            if let Err(err) = tick {
                return EngineResult::failure(*err);
            }
            #[cfg(feature = "dev-tools")]
            actions.note_ui(self.cells.ui.borrow().as_ref());
        }
        let world = self.observe();
        let digest = match observation_digest(&world) {
            Ok(digest) => digest,
            Err(error) => {
                return EngineResult::failure(Diagnostic::error(
                    "OBSERVATION_SERIALIZATION_FAILED",
                    "Unable to serialize observation snapshot",
                    format!("WorldSnapshot could not be serialized, so the observation digest cannot be computed: {error}"),
                ));
            }
        };
        #[allow(unused_mut)]
        let mut result = EngineResult::success(RunReport {
            jobs: self.jobs_report(),
            project: self.config.name.clone(),
            seed,
            status: "completed".to_string(),
            frames,
            observation_digest: digest,
            world,
            save_payload: self.save_payload(),
            trace: self.cells.trace.borrow().clone(),
            performance: self.performance_report(),
        });
        #[cfg(feature = "dev-tools")]
        if let Some(diagnostic) = self.input_action_diagnostic(&actions) {
            result.ok = !crate::input_actions::is_error(&diagnostic);
            result.diagnostics.push(diagnostic);
        }
        result
    }

    /// Action names this run read or fed that nothing can produce; the
    /// project's scripts are read only when the run's UI did not publish them.
    #[cfg(feature = "dev-tools")]
    fn input_action_diagnostic(&self, actions: &crate::input_actions::RunActions) -> Option<Diagnostic> {
        let reads = Rc::clone(&self.cells.input.borrow().action_reads);
        let reads = reads.borrow();
        actions.diagnostic(&self.config, &reads, || {
            let mut scripts = crate::input_actions::ScriptActions::default();
            let entry = fs::read_to_string(&self.paths.entry_script).unwrap_or_default();
            for (path, text) in project_scripts(&self.paths, &entry) {
                scripts.scan(path.strip_prefix(&self.paths.root).unwrap_or(&path), &text);
            }
            scripts
        })
    }

    /// Time what a host pays to receive each observation.
    ///
    /// Opt-in canonical JSON serialization probe for CLI profiling. This adds
    /// work to the measured tick. It is not the Web bridge's presentation or
    /// decode cost; use its publication and host-window metrics for those.
    pub fn measure_serialization(&mut self, measure: bool) {
        self.measure_serialization = measure;
    }

    /// A measurement of this runtime compared with the project's performance targets.
    #[cfg(feature = "dev-tools")]
    pub fn performance_review(&self, report: &PerformanceReport, asked: crate::PerformanceReview) -> Vec<Diagnostic> {
        crate::performance_targets::review(report, self.config.performance.as_ref(), asked)
    }

    /// A run's result with the project's performance targets compared, as the
    /// `run` commands report it.
    #[cfg(feature = "dev-tools")]
    pub fn reviewed(&self, mut result: EngineResult<RunReport>) -> EngineResult<RunReport> {
        if let Some(report) = result.value.as_ref() {
            let found = self.performance_review(&report.performance, crate::PerformanceReview::Run);
            result.diagnostics.extend(found);
        }
        result
    }

    /// Cached counters: profiling must not clone/serialize the full scene.
    pub(super) fn performance_report(&self) -> PerformanceReport {
        let mut report =
            self.performance.report(self.performance_counts, self.script.lua.used_memory(), std::time::Duration::from_secs_f64(FIXED_DT));
        report.startup = Some(self.startup);
        self.cells.script_profile.borrow().apply(&mut report);
        #[cfg(feature = "preview-tools")]
        {
            report.presentation = self.cells.ui_churn.borrow().report();
        }
        report
    }

    #[cfg(feature = "dev-tools")]
    pub(crate) fn developer_performance(&self) -> PerformanceReport {
        self.performance_report()
    }
}
