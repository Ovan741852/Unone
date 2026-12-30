//! Lifecycle boundary for demand-sampled time, independent of World rollback.
use std::{cell::RefCell, rc::Rc};

use super::EngineRuntime;
#[cfg(feature = "dev-tools")]
use crate::diagnostics::Diagnostic;

pub(super) struct TimeScope {
    clock: Rc<RefCell<crate::host_time::HostTime>>,
    committed: bool,
}
impl TimeScope {
    pub(super) fn begin(clock: &Rc<RefCell<crate::host_time::HostTime>>, phase: &str, frame: u64) -> Result<Self, String> {
        clock.borrow_mut().begin(phase, frame)?;
        Ok(Self { clock: Rc::clone(clock), committed: false })
    }
    pub(super) fn commit(mut self) -> Result<(), String> {
        self.clock.borrow_mut().finish()?;
        self.committed = true;
        Ok(())
    }
}
impl Drop for TimeScope {
    fn drop(&mut self) {
        if !self.committed {
            self.clock.borrow_mut().abort("lifecycle transaction did not commit");
        }
    }
}

/// The host time a run sampled or replays, for the host that records it.
pub struct HostTimeReading<'a>(pub(super) &'a EngineRuntime);

impl HostTimeReading<'_> {
    /// Detached diagnostics. Reading does not sample time or advance replay.
    pub fn report(&self) -> serde_json::Value {
        self.0.cells.host_time.borrow().report()
    }
    pub fn tape(&self) -> Option<crate::HostTimeTape> {
        self.0.cells.host_time.borrow().tape()
    }
    #[cfg(feature = "dev-tools")]
    pub(crate) fn recorded_prefix(&self) -> Option<crate::HostTimeTape> {
        self.0.cells.host_time.borrow().recorded_prefix()
    }
    pub fn replay_complete(&self) -> Result<(), String> {
        self.0.cells.host_time.borrow().replay_complete()
    }
}

/// Tests and previews replay recorded time; they refuse a project that would sample it live.
#[cfg(feature = "dev-tools")]
pub(crate) fn require_replayable(config: &crate::ProjectConfig) -> Result<(), Box<Diagnostic>> {
    if matches!(config.host_time, Some(crate::HostTimeConfig::Live | crate::HostTimeConfig::Record { .. })) {
        return Err(Box::new(Diagnostic::error(
            "HOST_TIME_REPLAY_TAPE_MISSING",
            "Deterministic authoring requires recorded host-time inputs",
            "Set project.host_time to replay with a recorded tape for tests and UI preview, or give the test case its own host_time tape (game replay record saves one); live resampling cannot verify deterministic behavior.",
        )));
    }
    Ok(())
}
