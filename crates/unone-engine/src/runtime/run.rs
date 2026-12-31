//! Headless runs: a fixed number of frames, optionally fed an input sequence,
//! reported with the final observation, save, trace and timings.

#[cfg(feature = "dev-tools")]
use std::fs;

#[cfg(feature = "dev-tools")]
use super::analyzer::project_scripts;
use super::{EngineRuntime, RunReport, observation_digest};
use crate::{
    diagnostics::{Diagnostic, EngineResult},
    performance::PerformanceReport,
    project::InputFrame,
};

impl EngineRuntime {
    pub fn run(&mut self, frames: u64, seed: u64) -> EngineResult<RunReport> {
        run(self, frames, seed, None)
    }

    pub fn run_with_input_sequence(&mut self, frames: u64, seed: u64, input_sequence: &[InputFrame]) -> EngineResult<RunReport> {
        run(self, frames, seed, Some(input_sequence))
    }

    /// Time what a host pays to receive each observation.
    ///
    /// Opt-in canonical JSON serialization probe for CLI profiling. This adds
    /// work to the measured tick. It is not the Web bridge's presentation or
    /// decode cost; use its publication and host-window metrics for those.
    pub fn measure_serialization(&mut self, measure: bool) {
        self.measurements.measure_serialization(measure);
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

    pub(super) fn performance_report(&self) -> PerformanceReport {
        self.measurements.report(&self.cells, &self.script)
    }

    #[cfg(feature = "dev-tools")]
    pub(crate) fn developer_performance(&self) -> PerformanceReport {
        self.performance_report()
    }
}

fn run(runtime: &mut EngineRuntime, frames: u64, seed: u64, input_sequence: Option<&[InputFrame]>) -> EngineResult<RunReport> {
    // A headless run is a measurement, so it counts what its UI republishes.
    #[cfg(feature = "dev-tools")]
    runtime.cells.ui_churn.borrow_mut().measure_run();
    #[cfg(feature = "dev-tools")]
    let mut actions = crate::input_actions::RunActions::new(runtime.cells.input.borrow().sent_actions(), input_sequence);
    // A sequence shorter than the run feeds empty frames after its end.
    let idle = InputFrame::default();
    for frame_index in 0..frames {
        let tick = match input_sequence {
            Some(sequence) => runtime.tick_with_input(sequence.get(frame_index as usize).unwrap_or(&idle)),
            None => runtime.tick(),
        };
        if let Err(err) = tick {
            return EngineResult::failure(*err);
        }
        #[cfg(feature = "dev-tools")]
        actions.note_ui(runtime.cells.ui.borrow().as_ref());
    }
    let world = runtime.observe();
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
        jobs: runtime.jobs().report(),
        project: runtime.config.name.clone(),
        seed,
        status: "completed".to_string(),
        frames,
        observation_digest: digest,
        world,
        save_payload: runtime.save_payload(),
        trace: runtime.cells.trace.borrow().clone(),
        performance: runtime.performance_report(),
    });
    #[cfg(feature = "dev-tools")]
    if let Some(diagnostic) = input_action_diagnostic(runtime, &actions) {
        result.ok = !crate::input_actions::is_error(&diagnostic);
        result.diagnostics.push(diagnostic);
    }
    #[cfg(feature = "dev-tools")]
    result.diagnostics.extend(super::shader_looks::warning(&runtime.undeclared_shader_looks()));
    result
}

/// Action names this run read or fed that nothing can produce; the
/// project's scripts are read only when the run's UI did not publish them.
#[cfg(feature = "dev-tools")]
fn input_action_diagnostic(runtime: &EngineRuntime, actions: &crate::input_actions::RunActions) -> Option<Diagnostic> {
    let reads = runtime.cells.input.borrow().action_reads();
    actions.diagnostic(&runtime.config, &reads, || {
        let mut scripts = crate::input_actions::ScriptActions::default();
        let entry = fs::read_to_string(&runtime.paths.entry_script).unwrap_or_default();
        for (path, text) in project_scripts(&runtime.paths, &entry) {
            scripts.scan(path.strip_prefix(&runtime.paths.root).unwrap_or(&path), &text);
        }
        scripts
    })
}
