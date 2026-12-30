//! Rollback checkpoints (docs/rollback.md; proposal rollback-netcode-v1, phase
//! 1): a copy of everything the simulation needs to continue from one tick, so
//! a host can run ahead on predicted input, go back, and run again.
//!
//! Engine state is copied whole: World (entities, 2D and 3D physics,
//! particles, effects, audio, render, lighting and material state), input
//! edges, the random generator, observations, the published UI, the save
//! payload, host time and sprite resource feedback. Game Luau state is the
//! game's to give: `Game.saveState(api)` returns plain data and
//! `Game.loadState(api, state)` takes it back. Spatial batches and jobs carry
//! asynchronous work between ticks and are not checkpointed yet.
use std::{cell::RefCell, sync::Arc};

use super::{ApiState, DeterministicRng, EngineRuntime, InputState, SaveState, script_diagnostic, sprite_resources};
use crate::{diagnostics::Diagnostic, ui::UiTree, world::World};

/// Everything the simulation needs to continue from one tick.
#[derive(Clone)]
pub struct Checkpoint {
    world: World,
    input: InputState,
    random: DeterministicRng,
    observations: crate::ObservationFields,
    ui: Option<Arc<UiTree>>,
    save_payload: SaveState,
    sprite_resources: sprite_resources::Registry,
    host_time: crate::host_time::HostTime,
    /// The unused spatial system still orders ticks by frame.
    spatial_frame: (u64, bool),
    /// What Game.saveState returned, when the game has the hooks.
    game: Option<serde_json::Value>,
}

impl Checkpoint {
    /// The simulation frame this checkpoint continues from.
    pub fn frame(&self) -> u64 {
        self.world.clock.frame()
    }

    /// The game's own state from Game.saveState, if the game has the hooks.
    pub fn game_state(&self) -> Option<&serde_json::Value> {
        self.game.as_ref()
    }
}

fn copy<T: Clone>(cell: &RefCell<T>) -> T {
    cell.borrow().clone()
}

impl EngineRuntime {
    /// Whether the game defines Game.saveState and Game.loadState.
    pub fn has_state_hooks(&self) -> bool {
        self.script.state_hooks.is_some()
    }

    /// Why this runtime cannot be checkpointed right now, if it cannot.
    fn rollback_blocker(&self) -> Option<&'static str> {
        if !self.cells.data_assets.borrow().deferred.is_empty() {
            return Some("the project declares on-demand data, whose delivery and host requests cross ticks");
        }
        if self.cells.spatial.borrow().rollback_blocked() {
            return Some("the game uses spatial batches (api.spatial), whose queries finish on later ticks");
        }
        #[cfg(feature = "jobs")]
        if self.cells.jobs.borrow().rollback_blocked() {
            return Some("jobs are scheduled or in flight (api.jobs), and their results arrive on later ticks");
        }
        None
    }

    /// What Game.saveState returns as plain data, or None when the game has no
    /// state hooks.
    fn save_game_state(&self) -> Result<Option<serde_json::Value>, Box<Diagnostic>> {
        let Some((save, _)) = &self.script.state_hooks else {
            return Ok(None);
        };
        #[cfg(feature = "dev-tools")]
        let _watch = super::script_watchdog::watch(&self.script.lua, "Game.saveState", super::script_watchdog::limit(&self.config));
        let value: mlua::Value =
            save.call(self.script.api.clone()).map_err(|error| Box::new(script_diagnostic(&self.paths, error.to_string())))?;
        let state = crate::lua::value::lua_value_to_json(value).map_err(|error| {
            Box::new(Diagnostic::error(
                "GAME_STATE_INVALID",
                "Game.saveState returned something that is not plain data",
                format!("Return tables of numbers, strings and booleans (no functions, buffers or cycles): {error}"),
            ))
        })?;
        Ok(Some(state))
    }

    /// Copy everything needed to continue from the current tick.
    pub fn checkpoint(&self) -> Result<Checkpoint, Box<Diagnostic>> {
        if let Some(reason) = self.rollback_blocker() {
            return Err(Box::new(Diagnostic::error(
                "ROLLBACK_UNSUPPORTED",
                "This simulation cannot be checkpointed",
                format!("Rollback checkpoints are not available while {reason}."),
            )));
        }
        let game = self.save_game_state()?;
        // Every cell is named, so a new one has to be placed: copied, or left
        // out with the reason.
        let ApiState {
            world,
            input,
            random,
            observations,
            ui,
            save_payload,
            sprite_resources,
            host_time,
            spatial,
            // What the host saw, not what the simulation continues from
            // (docs/rollback.md).
            trace: _,
            script_profile: _,
            #[cfg(feature = "preview-tools")]
                ui_churn: _,
            ui_viewport: _,
            errors: _,
            #[cfg(feature = "preview-tools")]
                debug_tools: _,
            // On-demand data crosses ticks, so rollback_blocker refuses any
            // project that declares it; the rest is fixed after load.
            data_assets: _,
            // Work that finishes on later ticks: rollback_blocker refuses
            // while any is pending.
            #[cfg(feature = "jobs")]
                jobs: _,
            // Fixed after load, or only nonzero inside a UI view callback.
            runtime_packages: _,
            pure_view: _,
            // Not copied, unlike sprite resources: a restore keeps the
            // image-group requests of the ticks it discards.
            image_groups: _,
        } = &self.cells;
        Ok(Checkpoint {
            world: copy(world),
            input: copy(input),
            random: copy(random),
            observations: copy(observations),
            ui: copy(ui),
            save_payload: copy(save_payload),
            sprite_resources: copy(sprite_resources),
            host_time: copy(host_time),
            spatial_frame: spatial.borrow().frame_mark(),
            game,
        })
    }

    /// Continue from a checkpoint, as if the ticks after it never happened.
    pub fn restore(&mut self, checkpoint: &Checkpoint) -> Result<(), Box<Diagnostic>> {
        if let Some(reason) = self.rollback_blocker() {
            return Err(Box::new(Diagnostic::error(
                "ROLLBACK_UNSUPPORTED",
                "This simulation cannot be restored",
                format!("Rollback checkpoints are not available while {reason}."),
            )));
        }
        *self.cells.world.borrow_mut() = checkpoint.world.clone();
        *self.cells.input.borrow_mut() = checkpoint.input.clone();
        *self.cells.random.borrow_mut() = checkpoint.random.clone();
        *self.cells.observations.borrow_mut() = checkpoint.observations.clone();
        *self.cells.ui.borrow_mut() = checkpoint.ui.clone();
        *self.cells.save_payload.borrow_mut() = checkpoint.save_payload.clone();
        *self.cells.sprite_resources.borrow_mut() = checkpoint.sprite_resources.clone();
        *self.cells.host_time.borrow_mut() = checkpoint.host_time.clone();
        self.cells.spatial.borrow_mut().restore_frame_mark(checkpoint.spatial_frame);
        if let (Some((_, load)), Some(state)) = (&self.script.state_hooks, &checkpoint.game) {
            let state = crate::lua::value::json_to_lua(&self.script.lua, state.clone())
                .map_err(|error| Box::new(script_diagnostic(&self.paths, error.to_string())))?;
            #[cfg(feature = "dev-tools")]
            let _watch = super::script_watchdog::watch(&self.script.lua, "Game.loadState", super::script_watchdog::limit(&self.config));
            load.call::<()>((self.script.api.clone(), state))
                .map_err(|error| Box::new(script_diagnostic(&self.paths, error.to_string())))?;
        }
        Ok(())
    }
}
