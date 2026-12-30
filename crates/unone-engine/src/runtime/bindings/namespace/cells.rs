//! The cells a binding may borrow, and what each kind of binding sees of them.
#[cfg(feature = "jobs")]
use crate::runtime::jobs::Jobs;
#[cfg(feature = "random")]
use crate::runtime::random::DeterministicRng;
#[cfg(feature = "save")]
use crate::runtime::save_state::SaveState;
use crate::runtime::{TraceEvent, cells::ApiState, input::InputState, sprite_resources};
use crate::systems::SystemSettings;
use crate::world::World;
use std::cell::{Ref, RefCell, RefMut};
use std::rc::Rc;

/// The cells namespaced bindings borrow. Cells come in two groups, by what
/// rollback does with them (runtime/rollback.rs):
/// - Sim cells: replay state, which `read`, `change` and `raw` bindings
///   reach through [`Sim`] and [`SimMut`]. A checkpoint copies them (world,
///   input, random, host time, observations, save payload, sprite resources),
///   or refuses while they hold work it cannot carry (jobs, on-demand data).
///   Image-group requests are the one exception: rollback leaves them alone
///   on purpose, so a restore keeps the requests of the ticks it discards.
/// - Host cells: what the host saw, not what the simulation continues from,
///   so rollback ignores them (trace, script_profile). Only `note` and
///   `raw_note` bindings reach them, through [`Host`], which also reads the
///   world but changes no Sim cell; and no Sim view reaches a Host cell.
///
/// Every cell is a clone of an `ApiState` Rc and nothing else, so a
/// hot-reload candidate's namespaces borrow the candidate's cells, as they
/// always have. Add a cell when a namespace first needs it, in the group
/// rollback puts it in.
pub(super) struct Cells {
    world: Rc<RefCell<World>>,
    input: Rc<RefCell<InputState>>,
    #[cfg(feature = "random")]
    random: Rc<RefCell<DeterministicRng>>,
    host_time: Rc<RefCell<crate::host_time::HostTime>>,
    #[cfg(feature = "jobs")]
    jobs: Rc<RefCell<Jobs>>,
    data_assets: Rc<RefCell<crate::data_assets::DataAssets>>,
    image_groups: Rc<RefCell<crate::image_groups::Registry>>,
    observations: Rc<RefCell<crate::ObservationFields>>,
    #[cfg(feature = "save")]
    save_payload: Rc<RefCell<SaveState>>,
    sprite_resources: Rc<RefCell<sprite_resources::Registry>>,
    // Host cells.
    trace: Rc<RefCell<Vec<TraceEvent>>>,
    script_profile: Rc<RefCell<crate::performance::ScriptProfile>>,
}

impl Cells {
    pub(super) fn of(state: &ApiState) -> Self {
        Cells {
            world: Rc::clone(&state.world),
            input: Rc::clone(&state.input),
            #[cfg(feature = "random")]
            random: Rc::clone(&state.random),
            host_time: Rc::clone(&state.host_time),
            #[cfg(feature = "jobs")]
            jobs: Rc::clone(&state.jobs),
            data_assets: Rc::clone(&state.data_assets),
            image_groups: Rc::clone(&state.image_groups),
            observations: Rc::clone(&state.observations),
            #[cfg(feature = "save")]
            save_payload: Rc::clone(&state.save_payload),
            sprite_resources: Rc::clone(&state.sprite_resources),
            trace: Rc::clone(&state.trace),
            script_profile: Rc::clone(&state.script_profile),
        }
    }
}

/// What a `read` binding may look at.
pub(in crate::runtime::bindings) struct Sim<'c> {
    cells: &'c Cells,
    systems: &'c SystemSettings,
    /// The function's path from `api`, as `require` names it.
    function: &'c str,
}

/// What a `change` or `raw` binding may look at and change. Each accessor
/// borrows its own cell; only the world's two borrows are kept apart by the
/// compiler (`world_mut` takes `&mut self`).
pub(in crate::runtime::bindings) struct SimMut<'c> {
    cells: &'c Cells,
    systems: &'c SystemSettings,
    function: &'c str,
}

/// What a `note` binding may look at and write: the Host cells, and the
/// world to read. Each accessor borrows its own cell.
pub(in crate::runtime::bindings) struct Host<'c> {
    cells: &'c Cells,
}

impl<'c> Sim<'c> {
    pub(super) fn new(cells: &'c Cells, systems: &'c SystemSettings, function: &'c str) -> Self {
        Sim { cells, systems, function }
    }

    pub(in crate::runtime::bindings) fn world(&self) -> Ref<'_, World> {
        self.cells.world.borrow()
    }

    /// This tick's input. The action reads it notes (dev-tools) are not
    /// replay state.
    pub(in crate::runtime::bindings) fn input(&self) -> Ref<'_, InputState> {
        self.cells.input.borrow()
    }

    pub(in crate::runtime::bindings) fn data_assets(&self) -> Ref<'_, crate::data_assets::DataAssets> {
        self.cells.data_assets.borrow()
    }

    pub(in crate::runtime::bindings) fn image_groups(&self) -> Ref<'_, crate::image_groups::Registry> {
        self.cells.image_groups.borrow()
    }

    #[cfg(feature = "save")]
    pub(in crate::runtime::bindings) fn save_payload(&self) -> Ref<'_, SaveState> {
        self.cells.save_payload.borrow()
    }

    pub(in crate::runtime::bindings) fn sprite_resources(&self) -> Ref<'_, sprite_resources::Registry> {
        self.cells.sprite_resources.borrow()
    }

    /// Fail unless `system` is on, for a function whose system depends on its
    /// arguments; in a `PerFunction` namespace register such a function
    /// with `Needs::Nothing`. `system` must be a system id from `systems.rs`
    /// (an unknown id is never on). The error names the function as every
    /// disabled call does ([`Wording`]).
    #[allow(dead_code)] // No read depends on an argument's system yet.
    pub(in crate::runtime::bindings) fn require(&self, system: &'static str) -> mlua::Result<()> {
        require(self.systems, system, self.function)
    }
}

impl<'c> SimMut<'c> {
    pub(super) fn new(cells: &'c Cells, systems: &'c SystemSettings, function: &'c str) -> Self {
        SimMut { cells, systems, function }
    }

    /// The world as it is, for a change that looks before it changes.
    pub(in crate::runtime::bindings) fn world(&self) -> Ref<'_, World> {
        self.cells.world.borrow()
    }

    /// The world to change. While it is held, `world()` does not compile.
    pub(in crate::runtime::bindings) fn world_mut(&mut self) -> RefMut<'_, World> {
        self.cells.world.borrow_mut()
    }

    /// The game's random generator; every draw changes it. Fails while the
    /// `random` system is off, so no other namespace can draw from it then.
    #[cfg(feature = "random")]
    pub(in crate::runtime::bindings) fn random_mut(&mut self) -> mlua::Result<RefMut<'_, DeterministicRng>> {
        require(self.systems, "random", self.function)?;
        Ok(self.cells.random.borrow_mut())
    }

    pub(in crate::runtime::bindings) fn host_time_mut(&self) -> RefMut<'_, crate::host_time::HostTime> {
        self.cells.host_time.borrow_mut()
    }

    #[cfg(feature = "jobs")]
    pub(in crate::runtime::bindings) fn jobs_mut(&self) -> RefMut<'_, Jobs> {
        self.cells.jobs.borrow_mut()
    }

    pub(in crate::runtime::bindings) fn data_assets_mut(&self) -> RefMut<'_, crate::data_assets::DataAssets> {
        self.cells.data_assets.borrow_mut()
    }

    pub(in crate::runtime::bindings) fn image_groups_mut(&self) -> RefMut<'_, crate::image_groups::Registry> {
        self.cells.image_groups.borrow_mut()
    }

    pub(in crate::runtime::bindings) fn observations_mut(&self) -> RefMut<'_, crate::ObservationFields> {
        self.cells.observations.borrow_mut()
    }

    #[cfg(feature = "save")]
    pub(in crate::runtime::bindings) fn save_payload_mut(&self) -> RefMut<'_, SaveState> {
        self.cells.save_payload.borrow_mut()
    }

    pub(in crate::runtime::bindings) fn sprite_resources_mut(&self) -> RefMut<'_, sprite_resources::Registry> {
        self.cells.sprite_resources.borrow_mut()
    }

    /// Sprite resources and the world, both to change, borrowed in that
    /// order (a sprite commit writes both).
    pub(in crate::runtime::bindings) fn sprite_resources_and_world_mut(
        &mut self,
    ) -> (RefMut<'_, sprite_resources::Registry>, RefMut<'_, World>) {
        let resources = self.cells.sprite_resources.borrow_mut();
        (resources, self.cells.world.borrow_mut())
    }

    /// As [`Sim::require`]; call it before `world_mut`.
    #[cfg_attr(not(any(feature = "camera2d", feature = "camera3d")), allow(dead_code))] // Only camera picks a system by argument.
    pub(in crate::runtime::bindings) fn require(&self, system: &'static str) -> mlua::Result<()> {
        require(self.systems, system, self.function)
    }
}

impl<'c> Host<'c> {
    pub(super) fn new(cells: &'c Cells) -> Self {
        Host { cells }
    }

    pub(in crate::runtime::bindings) fn world(&self) -> Ref<'_, World> {
        self.cells.world.borrow()
    }

    /// The trace the host reads (`api.log`).
    pub(in crate::runtime::bindings) fn trace_mut(&self) -> RefMut<'_, Vec<TraceEvent>> {
        self.cells.trace.borrow_mut()
    }

    /// What the game measured with `api.profile`.
    pub(in crate::runtime::bindings) fn script_profile_mut(&self) -> RefMut<'_, crate::performance::ScriptProfile> {
        self.cells.script_profile.borrow_mut()
    }
}

fn require(systems: &SystemSettings, system: &'static str, function: &str) -> mlua::Result<()> {
    if systems.is_enabled(system) { Ok(()) } else { Err(mlua::Error::RuntimeError(Wording::Short.message(system, function))) }
}

/// How a disabled system's error reads. Every disabled call (a [`Whole`]
/// namespace's stubs, [`Needs::System`] and `require`) names the system, the
/// function and the switch the same way.
#[derive(Clone, Copy)]
pub(in crate::runtime::bindings) enum Wording {
    Short,
    /// The common wording plus a pointer to the unified camera.
    #[cfg_attr(not(any(feature = "camera2d", feature = "camera3d")), allow(dead_code))]
    CameraHint,
}

impl Wording {
    /// The error of `api.{function}` while `system` is off; `function` is
    /// the path from `api` (`audio.play`).
    pub(in crate::runtime::bindings) fn message(self, system: &str, function: &str) -> String {
        let message = format!(
            "SYSTEM_DISABLED: system '{system}' is disabled in project.unone.json, so api.{function} is unavailable. To use it, run game systems set --id {system} --enabled true."
        );
        match self {
            Wording::Short => message,
            Wording::CameraHint => format!("{message} Or use the unified Camera with an enabled projection system."),
        }
    }
}
