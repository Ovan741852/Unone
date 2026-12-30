//! What can stop a spatial operation, and the diagnostic it leaves behind.
//!
//! The parts only say what is wrong ([`Stop`]); `SpatialBatches::attempt`
//! turns that into the host's message and the last diagnostic in one place.
use serde_json::json;

use crate::diagnostics::{EngineDiagnostic, InputDiagnostic};

/// A rule of this system that an operation broke. Nothing changed.
#[derive(Clone)]
pub(super) enum Refusal {
    /// Spatial work failed earlier; the message says how.
    Failed(String),
    OutsideUpdate,
    WriteOutsideStartOrUpdate,
    FrameInvalid,
    /// The host has not completed the batches of an earlier tick.
    Pending,
    IndexLimit,
    IndexUnknown,
    VersionExhausted,
    HandleExhausted,
    /// This tick already submitted as much as it may.
    TickSubmissions,
    /// Too many tickets wait to be taken.
    HeldTickets,
    TicketUnknown,
    ResultNextTick,
    BackendInvalid,
    BackendBusy,
    CompletionOutsideHostPhase,
    CompletionInvalid,
    /// A completion for a ticket this runtime does not hold.
    CompletionUnknown,
    /// The local executor returned an error.
    ExecutorFailed(String),
}

impl Refusal {
    /// Its code, when to try again, and what to do about it.
    fn words(&self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Failed(_) => {
                ("SPATIAL_FAILED", "new_session", "Create a new runtime or successfully reload before issuing spatial work.")
            }
            Self::OutsideUpdate => ("SPATIAL_OUTSIDE_UPDATE", "next_tick", "Call this operation from a later update callback."),
            Self::WriteOutsideStartOrUpdate => {
                ("SPATIAL_WRITE_OUTSIDE_START_OR_UPDATE", "next_tick", "Call this operation in start/onReload or a later update callback.")
            }
            Self::FrameInvalid => {
                ("SPATIAL_FRAME_INVALID", "after_correction", "Complete the active tick and provide a strictly increasing frame number.")
            }
            Self::Pending => {
                ("SPATIAL_PENDING", "after_correction", "The host must complete all previous batches before advancing the fixed tick.")
            }
            Self::IndexLimit => {
                ("SPATIAL_INDEX_LIMIT", "after_release", "Destroy an unused index or reduce the total body count, then retry.")
            }
            Self::IndexUnknown => ("SPATIAL_INDEX_UNKNOWN", "after_correction", "Use a live index from spatial.create."),
            Self::VersionExhausted => {
                ("SPATIAL_VERSION_EXHAUSTED", "after_release", "Destroy and recreate the index; versions cannot wrap.")
            }
            Self::HandleExhausted => {
                ("SPATIAL_HANDLE_EXHAUSTED", "new_session", "Create a new runtime; handle identifiers cannot wrap or be reused.")
            }
            Self::TickSubmissions => (
                "SPATIAL_TICKET_LIMIT",
                "next_tick",
                "Submit in the next update; cancelling tickets does not restore this tick's submission budget.",
            ),
            Self::HeldTickets => ("SPATIAL_TICKET_LIMIT", "after_release", "Take or cancel retained tickets before submitting more work."),
            Self::TicketUnknown => ("SPATIAL_TICKET_UNKNOWN", "after_correction", "Use an unconsumed live ticket from spatial.submit."),
            Self::ResultNextTick => {
                ("SPATIAL_RESULT_NEXT_TICK", "next_tick", "Take this ticket in the next update; do not branch gameplay on host readiness.")
            }
            Self::BackendInvalid => ("SPATIAL_BACKEND_INVALID", "after_correction", "Supply a nonempty backend name of at most 64 bytes."),
            Self::BackendBusy => {
                ("SPATIAL_BACKEND_BUSY", "after_release", "Take or cancel all tickets and finish the update before changing backends.")
            }
            Self::CompletionOutsideHostPhase => (
                "SPATIAL_COMPLETION_OUTSIDE_HOST_PHASE",
                "after_correction",
                "Complete external work after finish and before the next begin.",
            ),
            Self::CompletionInvalid => {
                ("SPATIAL_COMPLETION_INVALID", "after_correction", "Complete each drained external ticket exactly once.")
            }
            Self::CompletionUnknown => {
                ("SPATIAL_TICKET_UNKNOWN", "after_correction", "Complete only a drained, live external ticket; discard stale host replies.")
            }
            Self::ExecutorFailed(_) => {
                ("SPATIAL_EXECUTOR_FAILED", "new_session", "Inspect the executor failure and create a new runtime or successfully reload.")
            }
        }
    }

    /// What the caller reads: the code, unless there is more to say.
    fn message(&self) -> String {
        match self {
            Self::Failed(error) => format!("SPATIAL_FAILED: {error}"),
            Self::Pending => "SPATIAL_PENDING: host must complete all previous batches before the next tick".into(),
            Self::ExecutorFailed(error) => error.clone(),
            _ => self.words().0.into(),
        }
    }
}

/// Which of the caller's handles an operation is about.
#[derive(Clone, Copy, Default)]
pub(super) struct About {
    index: Option<u64>,
    ticket: Option<u64>,
}

impl About {
    pub(super) fn nothing() -> Self {
        Self::default()
    }

    pub(super) fn index(id: u64) -> Self {
        Self { index: Some(id), ticket: None }
    }

    pub(super) fn ticket(id: u64) -> Self {
        Self { index: None, ticket: Some(id) }
    }

    pub(super) fn either(index: Option<u64>, ticket: Option<u64>) -> Self {
        Self { index, ticket }
    }
}

/// Why an operation did not happen.
pub(super) enum Stop {
    Refused(Refusal),
    /// The game's own data is not valid.
    Input(Box<InputDiagnostic>),
    /// What a host handed back for a ticket does not fit it. The ticket waits
    /// for another completion.
    Completion {
        code: &'static str,
        issue: Box<InputDiagnostic>,
    },
    /// What the local executor returned does not fit its batch.
    Execution {
        code: &'static str,
        issue: Box<InputDiagnostic>,
    },
}

impl From<Refusal> for Stop {
    fn from(refusal: Refusal) -> Self {
        Self::Refused(refusal)
    }
}

impl From<InputDiagnostic> for Stop {
    fn from(issue: InputDiagnostic) -> Self {
        Self::Input(Box::new(issue))
    }
}

impl Stop {
    /// The caller's message, and the diagnostic that explains it.
    pub(super) fn explain(self, operation: &str, frame: u64, about: About) -> (String, EngineDiagnostic) {
        let (message, mut diagnostic) = match self {
            Self::Refused(refusal) => explain_refusal(&refusal, operation, about),
            Self::Input(issue) => (issue.message.clone(), EngineDiagnostic::input(operation, *issue)),
            Self::Completion { code, issue } => {
                let message = issue.message.clone();
                let mut diagnostic = EngineDiagnostic::input(operation, *issue);
                diagnostic.code = code.into();
                diagnostic.recovery.action = "Correct the host completion and resubmit this pending ticket; its state is unchanged.".into();
                (message, diagnostic)
            }
            Self::Execution { code, issue } => {
                let message = issue.message.clone();
                let mut diagnostic = EngineDiagnostic::input(operation, *issue);
                diagnostic.code = code.into();
                diagnostic.recovery.retry = "new_session".into();
                diagnostic.recovery.action = "Repair the executor contract and create a new runtime or successfully reload.".into();
                diagnostic.terminal = true;
                diagnostic.recoverable = false;
                (message, diagnostic)
            }
        };
        diagnostic.context.frame = frame;
        diagnostic.context.index = about.index;
        diagnostic.context.ticket = about.ticket;
        (message, diagnostic)
    }
}

fn explain_refusal(refusal: &Refusal, operation: &str, about: About) -> (String, EngineDiagnostic) {
    let (code, retry, action) = refusal.words();
    let message = refusal.message();
    let mut diagnostic = EngineDiagnostic::new(code, operation, &message, retry, action);
    if matches!(refusal, Refusal::IndexUnknown | Refusal::TicketUnknown | Refusal::CompletionUnknown) {
        diagnostic.path = Some(if about.index.is_some() { "index" } else { "ticket" }.into());
        diagnostic.actual = Some(json!(about.index.or(about.ticket)));
        diagnostic.expected = Some(json!("a currently live handle owned by this runtime"));
    }
    (message, diagnostic)
}
