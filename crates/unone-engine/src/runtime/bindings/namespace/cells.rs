//! The cells a binding may borrow, and what each kind of binding sees of them.
use super::kinds::Wording;
#[cfg(feature = "random")]
use crate::runtime::DeterministicRng;
use crate::runtime::{ApiState, InputState};
use crate::systems::SystemSettings;
use crate::world::World;
use std::cell::{Ref, RefCell, RefMut};
use std::rc::Rc;

/// The cells namespaced bindings borrow. Cells come in two groups, by what
/// rollback does with them (runtime/rollback.rs):
/// - Sim cells, the ones here: replay state. A checkpoint copies them, or
///   refuses while they hold work it cannot carry. Bindings reach them only
///   through [`Sim`] and [`SimMut`]: the world, this tick's input and the
///   random generator.
/// - Host cells: what the host saw, not what the simulation continues from,
///   so rollback ignores them (trace, script_profile). No namespace reaches
///   one yet; they get a view of their own, so that a binding writing one
///   cannot change replay state, and a change of replay state cannot write
///   one.
///
/// Every cell is a clone of an `ApiState` Rc and nothing else, so a
/// hot-reload candidate's namespaces borrow the candidate's cells, as they
/// always have. Add a cell when a namespace first needs it, in the group
/// rollback puts it in.
pub(super) struct SimCells {
    world: Rc<RefCell<World>>,
    input: Rc<RefCell<InputState>>,
    #[cfg(feature = "random")]
    random: Rc<RefCell<DeterministicRng>>,
}

impl SimCells {
    pub(super) fn of(state: &ApiState) -> Self {
        SimCells {
            world: Rc::clone(&state.world),
            input: Rc::clone(&state.input),
            #[cfg(feature = "random")]
            random: Rc::clone(&state.random),
        }
    }
}

/// What a `read` binding may look at.
pub(in crate::runtime::bindings) struct Sim<'c> {
    cells: &'c SimCells,
    systems: &'c SystemSettings,
}

/// What a `change` or `raw` binding may look at and change.
pub(in crate::runtime::bindings) struct SimMut<'c> {
    cells: &'c SimCells,
    systems: &'c SystemSettings,
}

impl<'c> Sim<'c> {
    pub(super) fn new(cells: &'c SimCells, systems: &'c SystemSettings) -> Self {
        Sim { cells, systems }
    }

    pub(in crate::runtime::bindings) fn world(&self) -> Ref<'_, World> {
        self.cells.world.borrow()
    }

    /// This tick's input. The action reads it notes (dev-tools) are not
    /// replay state.
    pub(in crate::runtime::bindings) fn input(&self) -> Ref<'_, InputState> {
        self.cells.input.borrow()
    }

    /// Fail unless `system` is on, for a function whose system depends on its
    /// arguments; in a `PerFunction` namespace register such a function
    /// with `Needs::Nothing`. `system` must be a system id from `systems.rs`
    /// (an unknown id is never on). The error has the short wording:
    /// "SYSTEM_DISABLED: system 'x' is disabled".
    #[allow(dead_code)] // No read depends on an argument's system yet.
    pub(in crate::runtime::bindings) fn require(&self, system: &'static str) -> mlua::Result<()> {
        require(self.systems, system)
    }
}

impl<'c> SimMut<'c> {
    pub(super) fn new(cells: &'c SimCells, systems: &'c SystemSettings) -> Self {
        SimMut { cells, systems }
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
        require(self.systems, "random")?;
        Ok(self.cells.random.borrow_mut())
    }

    /// As [`Sim::require`]; call it before `world_mut`.
    #[cfg_attr(not(any(feature = "camera2d", feature = "camera3d")), allow(dead_code))] // Only camera picks a system by argument.
    pub(in crate::runtime::bindings) fn require(&self, system: &'static str) -> mlua::Result<()> {
        require(self.systems, system)
    }
}

fn require(systems: &SystemSettings, system: &'static str) -> mlua::Result<()> {
    if systems.is_enabled(system) {
        Ok(())
    } else {
        Err(mlua::Error::RuntimeError(Wording::Short.message(system)))
    }
}
