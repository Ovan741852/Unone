//! What a function does to replay state (its kind), where its system switch
//! is checked (its namespace's gate), and the registration methods that pair
//! the two.
use super::Namespace;
use super::args::{Args, Out};
use super::cells::{Host, Sim, SimMut};
use crate::runtime::cells::ApiState;
use crate::systems::SystemSettings;
use mlua::{FromLuaMulti, IntoLuaMulti, Lua, Table};
use std::rc::Rc;

/// What a registered function does to replay state; tests check each live
/// function has one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Read,
    Change,
    /// Writes only Host cells, which rollback ignores; may run anywhere.
    Note,
    /// Reads its own Luau arguments (`raw`), and otherwise does what its
    /// [`RawKind`] says.
    Raw(RawKind),
}

/// What a `raw` function does, as the kind of the same name would.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::runtime::bindings) enum RawKind {
    /// Looks at Sim cells only (`raw_read`); it may run anywhere.
    Read,
    /// Changes the simulation and refuses inside a UI view first.
    Change,
    /// Writes only Host cells (`raw_note`); it may run anywhere.
    Note,
}

/// Every function registered through a namespace, by full path (test only).
#[cfg(test)]
#[derive(Default)]
pub(in crate::runtime::bindings) struct Registered(pub(super) std::cell::RefCell<Vec<(String, Kind)>>);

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

/// What one function of a [`PerFunction`] namespace needs switched on.
#[derive(Clone, Copy)]
#[cfg_attr(not(any(feature = "camera2d", feature = "camera3d")), allow(dead_code))] // Only camera is per function.
pub(in crate::runtime::bindings) enum Needs {
    /// Nothing, or a system chosen from the arguments (`require`).
    Nothing,
    System(&'static str, Wording),
}

/// Where a namespace's system switch is checked. It decides whether each
/// registration names what it needs: only [`PerFunction`] takes [`Needs`].
pub(in crate::runtime::bindings) trait Gate: Copy {
    type Needs: Copy;
    /// The error every call of `api.{function}` returns, when the
    /// requirement is off.
    fn disabled(&self, needs: Self::Needs, systems: &SystemSettings, function: &str) -> Option<Rc<str>>;
    /// The table the namespace at `path` publishes.
    fn finish(&self, _lua: &Lua, _systems: &SystemSettings, table: Table, _path: &str) -> mlua::Result<Table> {
        Ok(table)
    }
}

/// The whole namespace belongs to one system, applied in `with`.
#[derive(Clone, Copy)]
pub(in crate::runtime::bindings) struct Whole(&'static str);
/// The namespace has no system switch (entity, input).
#[derive(Clone, Copy)]
pub(in crate::runtime::bindings) struct Ungated;
/// Each function names what it needs (camera).
#[derive(Clone, Copy)]
pub(in crate::runtime::bindings) struct PerFunction;

/// A system id must name an optional system (`systems::build_feature`); a
/// misspelt id would leave the function switched off for good.
fn assert_system_id(system: &str) {
    assert!(crate::systems::build_feature(system).is_some(), "'{system}' is not an optional system id");
}

/// Gates whose functions say nothing about systems.
pub(in crate::runtime::bindings) trait NoNeeds: Gate<Needs = ()> {}
impl NoNeeds for Whole {}
impl NoNeeds for Ungated {}

impl Gate for Whole {
    type Needs = ();
    fn disabled(&self, (): (), _: &SystemSettings, _: &str) -> Option<Rc<str>> {
        None
    }
    fn finish(&self, lua: &Lua, systems: &SystemSettings, table: Table, path: &str) -> mlua::Result<Table> {
        super::super::disable_if_off(lua, systems, self.0, table, path)
    }
}

impl Gate for Ungated {
    type Needs = ();
    fn disabled(&self, (): (), _: &SystemSettings, _: &str) -> Option<Rc<str>> {
        None
    }
}

impl Gate for PerFunction {
    type Needs = Needs;
    fn disabled(&self, needs: Needs, systems: &SystemSettings, function: &str) -> Option<Rc<str>> {
        match needs {
            Needs::System(system, wording) => {
                assert_system_id(system);
                (!systems.is_enabled(system)).then(|| wording.message(system, function).into())
            }
            Needs::Nothing => None,
        }
    }
}

#[cfg_attr(
    not(any(
        feature = "audio",
        feature = "camera3d",
        feature = "random",
        feature = "physics2d",
        feature = "physics3d",
        feature = "spine",
        feature = "particle",
        feature = "effekseer",
        feature = "jobs",
        feature = "save"
    )),
    allow(dead_code)
)]
impl<'a> Namespace<'a, Whole> {
    /// A namespace switched by `system` as a whole.
    pub(in crate::runtime::bindings) fn whole(
        lua: &'a Lua,
        state: &'a ApiState,
        systems: &SystemSettings,
        path: &'static str,
        system: &'static str,
    ) -> mlua::Result<Self> {
        assert_system_id(system);
        Ok(Namespace::with_gate(lua, state, systems, path, lua.create_table()?, Whole(system)))
    }
}

impl<'a> Namespace<'a, Ungated> {
    /// A namespace no system switch turns off.
    pub(in crate::runtime::bindings) fn ungated(
        lua: &'a Lua,
        state: &'a ApiState,
        systems: &SystemSettings,
        path: &'static str,
    ) -> mlua::Result<Self> {
        Ok(Namespace::with_gate(lua, state, systems, path, lua.create_table()?, Ungated))
    }

    /// The functions on `api` itself (`api.log`), registered into `api` as
    /// it is being built, at the position of the call.
    pub(in crate::runtime::bindings) fn root(lua: &'a Lua, state: &'a ApiState, systems: &SystemSettings, api: &Table) -> Self {
        Namespace::with_gate(lua, state, systems, "", api.clone(), Ungated)
    }
}

#[cfg_attr(not(any(feature = "camera2d", feature = "camera3d")), allow(dead_code))]
impl<'a> Namespace<'a, PerFunction> {
    /// A namespace whose functions each say which system they need.
    pub(in crate::runtime::bindings) fn per_function(
        lua: &'a Lua,
        state: &'a ApiState,
        systems: &SystemSettings,
        path: &'static str,
    ) -> mlua::Result<Self> {
        Ok(Namespace::with_gate(lua, state, systems, path, lua.create_table()?, PerFunction))
    }
}

/// Registration in a namespace whose functions say nothing about systems.
impl<G: NoNeeds> Namespace<'_, G> {
    /// A function that only looks at the simulation; it may run anywhere.
    pub(in crate::runtime::bindings) fn read<A: Args, R: Out>(
        &self,
        name: &'static str,
        f: impl Fn(&Sim<'_>, A) -> mlua::Result<R> + Copy + 'static,
    ) -> mlua::Result<()> {
        self.add_read(name, (), f)
    }

    /// A function that changes the simulation, or what the host is asked to
    /// do. It refuses inside a UI view callback, where a change would happen
    /// on one host and not in replay.
    pub(in crate::runtime::bindings) fn change<A: Args, R: Out>(
        &self,
        name: &'static str,
        f: impl Fn(&mut SimMut<'_>, A) -> mlua::Result<R> + Copy + 'static,
    ) -> mlua::Result<()> {
        self.add_change(name, (), f)
    }

    /// A function that writes only what the host sees (Host cells: the
    /// trace, the script profile), which rollback ignores. It changes no
    /// replay state and returns nothing to the game, so it may run anywhere,
    /// as a read may.
    pub(in crate::runtime::bindings) fn note<A: Args>(
        &self,
        name: &'static str,
        f: impl Fn(&Host<'_>, A) -> mlua::Result<()> + Copy + 'static,
    ) -> mlua::Result<()> {
        self.add_note(name, (), f)
    }

    // The raw kinds get the VM and take their Luau arguments as mlua
    // converted them, reading them themselves, even while they borrow; they
    // may return Luau values. Each is on the `RAW` list with its reason.

    /// A raw `read`: looks at Sim cells only.
    pub(in crate::runtime::bindings) fn raw_read<Raw: FromLuaMulti + 'static, R: IntoLuaMulti + 'static>(
        &self,
        name: &'static str,
        f: impl Fn(&Lua, &Sim<'_>, Raw) -> mlua::Result<R> + Copy + 'static,
    ) -> mlua::Result<()> {
        self.add_raw_read(name, (), f)
    }

    /// A raw `change`: refuses inside a UI view first.
    pub(in crate::runtime::bindings) fn raw_change<Raw: FromLuaMulti + 'static, R: IntoLuaMulti + 'static>(
        &self,
        name: &'static str,
        f: impl Fn(&Lua, &mut SimMut<'_>, Raw) -> mlua::Result<R> + Copy + 'static,
    ) -> mlua::Result<()> {
        self.add_raw_change(name, (), f)
    }

    /// A raw `note`: it gets [`Host`].
    pub(in crate::runtime::bindings) fn raw_note<Raw: FromLuaMulti + 'static, R: IntoLuaMulti + 'static>(
        &self,
        name: &'static str,
        f: impl Fn(&Lua, &Host<'_>, Raw) -> mlua::Result<R> + Copy + 'static,
    ) -> mlua::Result<()> {
        self.add_raw_note(name, (), f)
    }
}

/// Registration in a namespace whose functions each name what they need.
#[cfg_attr(not(any(feature = "camera2d", feature = "camera3d")), allow(dead_code))]
impl Namespace<'_, PerFunction> {
    /// As the [`NoNeeds`] `read`, after checking `needs`.
    pub(in crate::runtime::bindings) fn read<A: Args, R: Out>(
        &self,
        name: &'static str,
        needs: Needs,
        f: impl Fn(&Sim<'_>, A) -> mlua::Result<R> + Copy + 'static,
    ) -> mlua::Result<()> {
        self.add_read(name, needs, f)
    }

    /// As the [`NoNeeds`] `change`, after checking `needs`.
    pub(in crate::runtime::bindings) fn change<A: Args, R: Out>(
        &self,
        name: &'static str,
        needs: Needs,
        f: impl Fn(&mut SimMut<'_>, A) -> mlua::Result<R> + Copy + 'static,
    ) -> mlua::Result<()> {
        self.add_change(name, needs, f)
    }
}
