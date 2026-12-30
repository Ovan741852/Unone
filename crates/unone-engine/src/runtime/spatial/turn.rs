//! Which part of a tick it is, and what that allows.
use super::refusal::Refusal;

pub(super) const MAX_TICK_SUBMISSIONS: usize = 4;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// `Game.start` or `Game.onReload` runs: indices may change, nothing may be submitted.
    Startup,
    Update,
    Between,
}

pub(super) struct Turn {
    phase: Phase,
    frame: u64,
    /// Whether `frame` was begun, so the next one must exceed it.
    begun: bool,
    submissions: usize,
    /// Why no more spatial work is accepted.
    fault: Option<String>,
}

pub(super) struct Submission<'a>(&'a mut usize);

impl Submission<'_> {
    pub(super) fn made(self) {
        *self.0 += 1;
    }
}

impl Turn {
    pub(super) fn new() -> Self {
        Self::at_startup(0)
    }

    pub(super) fn at_startup(frame: u64) -> Self {
        Self { phase: Phase::Startup, frame, begun: false, submissions: 0, fault: None }
    }

    pub(super) fn frame(&self) -> u64 {
        self.frame
    }

    pub(super) fn fault(&self) -> Option<&str> {
        self.fault.as_deref()
    }

    pub(super) fn is_updating(&self) -> bool {
        self.phase == Phase::Update
    }

    pub(super) fn require_alive(&self) -> Result<(), Refusal> {
        match &self.fault {
            Some(error) => Err(Refusal::Failed(error.clone())),
            None => Ok(()),
        }
    }

    /// Indices may change in start, onReload and update.
    pub(super) fn require_write(&self) -> Result<(), Refusal> {
        self.require_alive()?;
        match self.phase {
            Phase::Between => Err(Refusal::WriteOutsideStartOrUpdate),
            Phase::Startup | Phase::Update => Ok(()),
        }
    }

    pub(super) fn require_update(&self) -> Result<(), Refusal> {
        self.require_alive()?;
        if self.is_updating() { Ok(()) } else { Err(Refusal::OutsideUpdate) }
    }

    pub(super) fn require_next(&self, frame: u64) -> Result<(), Refusal> {
        self.require_alive()?;
        if self.is_updating() || (self.begun && frame <= self.frame) { Err(Refusal::FrameInvalid) } else { Ok(()) }
    }

    /// One of the tick's submissions, when there is one left. It counts once it is made.
    pub(super) fn submission(&mut self) -> Result<Submission<'_>, Refusal> {
        if self.submissions >= MAX_TICK_SUBMISSIONS { Err(Refusal::TickSubmissions) } else { Ok(Submission(&mut self.submissions)) }
    }

    pub(super) fn begin(&mut self, frame: u64) {
        (self.phase, self.frame, self.begun, self.submissions) = (Phase::Update, frame, true, 0);
    }

    /// Closes start or onReload, before the first update or view.
    pub(super) fn loaded(&mut self) {
        if self.phase == Phase::Startup {
            self.phase = Phase::Between;
        }
    }

    pub(super) fn end(&mut self) {
        if self.is_updating() {
            self.phase = Phase::Between;
        }
    }

    /// The tick never happened: the same frame may begin again.
    pub(super) fn undo(&mut self) {
        self.end();
        self.begun = false;
    }

    pub(super) fn fail(&mut self, error: String) {
        self.end();
        self.fault = Some(error);
    }

    /// The last frame begun, for a rollback to put back.
    pub(super) fn mark(&self) -> (u64, bool) {
        (self.frame, self.begun)
    }

    pub(super) fn restore(&mut self, (frame, begun): (u64, bool)) {
        (self.frame, self.begun) = (frame, begun);
    }
}
