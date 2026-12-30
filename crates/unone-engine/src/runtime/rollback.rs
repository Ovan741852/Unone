//! Rollback checkpoints (docs/rollback.md; proposal rollback-netcode-v1, phase
//! 1): a copy of everything the simulation needs to continue from one tick, so
//! a host can run ahead on predicted input, go back, and run again.
//!
//! Engine state is copied whole: World (entities, 2D and 3D physics,
//! particles, effects, audio, render, lighting and material state), input
//! edges, the random generator, observations, the published UI, the save
//! payload, host time and sprite resource feedback (`ApiState::copy_simulation`
//! says what is left out and why). Game Luau state is the game's to give:
//! `Game.saveState(api)` returns plain data and `Game.loadState(api, state)`
//! takes it back. Spatial batches and jobs carry asynchronous work between
//! ticks and are not checkpointed yet.
use super::{EngineRuntime, cells::SimulationCopy};
use crate::diagnostics::Diagnostic;

/// Everything the simulation needs to continue from one tick.
#[derive(Clone)]
pub struct Checkpoint {
    engine: SimulationCopy,
    /// What Game.saveState returned, when the game has the hooks.
    game: Option<serde_json::Value>,
}

impl Checkpoint {
    /// The simulation frame this checkpoint continues from.
    pub fn frame(&self) -> u64 {
        self.engine.frame()
    }

    /// The game's own state from Game.saveState, if the game has the hooks.
    pub fn game_state(&self) -> Option<&serde_json::Value> {
        self.game.as_ref()
    }
}

impl EngineRuntime {
    /// Whether the game defines Game.saveState and Game.loadState.
    pub fn has_state_hooks(&self) -> bool {
        self.script.has_state_hooks()
    }

    /// Fails while the simulation cannot be `what` (checkpointed, restored).
    fn require_rollback(&self, what: &str) -> Result<(), Box<Diagnostic>> {
        match self.cells.rollback_blocker() {
            None => Ok(()),
            Some(reason) => Err(Box::new(Diagnostic::error(
                "ROLLBACK_UNSUPPORTED",
                format!("This simulation cannot be {what}"),
                format!("Rollback checkpoints are not available while {reason}."),
            ))),
        }
    }

    /// Copy everything needed to continue from the current tick.
    pub fn checkpoint(&self) -> Result<Checkpoint, Box<Diagnostic>> {
        self.require_rollback("checkpointed")?;
        let state = self.script.save_state().map_err(|error| self.script_error(error))?;
        let game = state.map(crate::lua::value::lua_value_to_json).transpose().map_err(|error| {
            Box::new(Diagnostic::error(
                "GAME_STATE_INVALID",
                "Game.saveState returned something that is not plain data",
                format!("Return tables of numbers, strings and booleans (no functions, buffers or cycles): {error}"),
            ))
        })?;
        Ok(Checkpoint { engine: self.cells.copy_simulation(), game })
    }

    /// Continue from a checkpoint, as if the ticks after it never happened.
    pub fn restore(&mut self, checkpoint: &Checkpoint) -> Result<(), Box<Diagnostic>> {
        self.require_rollback("restored")?;
        self.cells.restore_simulation(checkpoint.engine.clone());
        match &checkpoint.game {
            Some(state) => self.script.load_state(state).map_err(|error| self.script_error(error)),
            None => Ok(()),
        }
    }
}
