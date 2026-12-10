//! The guards every operation passes: the runtime is alive, the phase
//! allows it, and a rejected input is recorded as a diagnostic.
use super::*;

impl SpatialBatches {
    pub(crate) fn record_input(&self, operation: &str, issue: InputDiagnostic, index: Option<u64>, ticket: Option<u64>) -> String {
        let message = issue.message.clone();
        self.record(EngineDiagnostic::input(operation, issue), index, ticket);
        message
    }

    pub(super) fn validation_failure(&self, operation: &str, code: &str, issue: InputDiagnostic, terminal: bool, ticket: u64) -> String {
        let message = issue.message.clone();
        let mut diagnostic = EngineDiagnostic::input(operation, issue);
        diagnostic.code = code.into();
        if terminal {
            diagnostic.recovery.retry = "new_session".into();
            diagnostic.recovery.action = "Repair the executor contract and create a new runtime or successfully reload.".into();
            diagnostic.terminal = true;
            diagnostic.recoverable = false;
        } else {
            diagnostic.recovery.action = "Correct the host completion and resubmit this pending ticket; its state is unchanged.".into();
        }
        self.record(diagnostic, None, Some(ticket));
        message
    }

    pub(super) fn record(&self, mut diagnostic: EngineDiagnostic, index: Option<u64>, ticket: Option<u64>) {
        diagnostic.context.frame = self.frame;
        diagnostic.context.index = index;
        diagnostic.context.ticket = ticket;
        *self.last_diagnostic.borrow_mut() = Some(diagnostic);
    }

    pub(super) fn reject(
        &self,
        operation: &str,
        code: &str,
        message: &str,
        (retry, action): (&str, &str),
        index: Option<u64>,
        ticket: Option<u64>,
    ) -> String {
        let mut diagnostic = EngineDiagnostic::new(code, operation, message, retry, action);
        if code == "SPATIAL_INDEX_UNKNOWN" || code == "SPATIAL_TICKET_UNKNOWN" {
            diagnostic.path = Some(if index.is_some() { "index" } else { "ticket" }.into());
            diagnostic.actual = Some(serde_json::json!(index.or(ticket)));
            diagnostic.expected = Some(serde_json::json!("a currently live handle owned by this runtime"));
        }
        self.record(diagnostic, index, ticket);
        message.into()
    }

    pub(super) fn alive(&self, operation: &str, index: Option<u64>, ticket: Option<u64>) -> Result<(), String> {
        match &self.fault {
            Some(error) => Err(self.reject(
                operation,
                "SPATIAL_FAILED",
                &format!("SPATIAL_FAILED: {error}"),
                ("new_session", "Create a new runtime or successfully reload before issuing spatial work."),
                index,
                ticket,
            )),
            None => Ok(()),
        }
    }

    pub(super) fn write_phase(&self, operation: &str, index: Option<u64>) -> Result<(), String> {
        self.alive(operation, index, None)?;
        if !self.startup && !self.active {
            return Err(self.reject(
                operation,
                "SPATIAL_WRITE_OUTSIDE_START_OR_UPDATE",
                "SPATIAL_WRITE_OUTSIDE_START_OR_UPDATE",
                ("next_tick", "Call this operation in start/onReload or a later update callback."),
                index,
                None,
            ));
        }
        Ok(())
    }

    pub(super) fn update_phase(&self, operation: &str, ticket: Option<u64>) -> Result<(), String> {
        self.alive(operation, None, ticket)?;
        if !self.active {
            return Err(self.reject(
                operation,
                "SPATIAL_OUTSIDE_UPDATE",
                "SPATIAL_OUTSIDE_UPDATE",
                ("next_tick", "Call this operation from a later update callback."),
                None,
                ticket,
            ));
        }
        Ok(())
    }

    pub(super) fn allocate(&self, operation: &str) -> Result<u64, String> {
        let next = self.sequence.get().checked_add(1).filter(|id| *id <= MAX_SAFE_INTEGER).ok_or_else(|| {
            self.reject(
                operation,
                "SPATIAL_HANDLE_EXHAUSTED",
                "SPATIAL_HANDLE_EXHAUSTED",
                ("new_session", "Create a new runtime; handle identifiers cannot wrap or be reused."),
                None,
                None,
            )
        })?;
        self.sequence.set(next);
        Ok(next)
    }
}
