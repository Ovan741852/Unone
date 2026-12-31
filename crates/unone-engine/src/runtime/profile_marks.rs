use super::EngineRuntime;

/// The game's `api.profile.mark` milestones, for the host that reports them. Outside World: never part of a snapshot or
/// digest.
pub struct ProfileMarks<'a>(pub(super) &'a EngineRuntime);

impl ProfileMarks<'_> {
    /// Changes only when the game records one, so a host can poll it every frame and read the marks themselves only then.
    pub fn revision(&self) -> u64 {
        self.0.cells.script_profile.borrow().marks_revision()
    }

    /// Those after sequence `after` (0 for all), with their world frames.
    pub fn since(&self, after: u64) -> crate::ProfileMarksUpdate {
        self.0.cells.script_profile.borrow().marks_since(after)
    }
}
