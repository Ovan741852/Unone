//! What a function does to replay state (its kind), where its system switch
//! is checked (its namespace's gate), and the registration methods that pair
//! the two.
use super::Namespace;
use super::args::{Args, Out};
use super::cells::{Host, Sim, SimMut};
use crate::runtime::ApiState;
use crate::systems::SystemSettings;
use mlua::{FromLuaMulti, IntoLuaMulti, Lua, Table};
use std::rc::Rc;

/// What a registered function does to replay state; tests check each live
/// function has one and that the escape hatches only shrink.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Read,
    Change,
    ChangeAllowedInView,
    /// Writes only Host cells, which rollback ignores; may run anywhere.
    Note,
    /// Reads its own Luau arguments (`raw`), and otherwise does what its
    /// [`RawKind`] says.
    Raw(RawKind),
}

/// What a `raw` function does, as the kind of the same name would.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::runtime::bindings) enum RawKind {
    /// Changes no cell; it may run anywhere.
    Read,
    /// Changes the simulation and refuses inside a UI view first.
    Change,
    /// Changes the simulation and does not refuse inside a view, as it never
    /// has.
    ChangeAllowedInView,
    /// Writes only Host cells; it may run anywhere. Registered with
    /// `raw_note`, which gives it [`Host`] instead of [`SimMut`].
    Note,
}

/// Every function registered through a namespace, by full path (test only).
#[cfg(test)]
#[derive(Default)]
pub(in crate::runtime::bindings) struct Registered(pub(super) std::cell::RefCell<Vec<(String, Kind)>>);

/// How a disabled system's error reads; both wordings are kept as they were.
#[derive(Clone, Copy)]
pub(in crate::runtime::bindings) enum Wording {
    /// "system 'x' is disabled"
    Short,
    /// The short wording plus a pointer to the unified camera.
    #[cfg_attr(not(any(feature = "camera2d", feature = "camera3d")), allow(dead_code))]
    CameraHint,
}

impl Wording {
    pub(super) fn message(self, system: &str) -> String {
        match self {
            Wording::Short => format!("SYSTEM_DISABLED: system '{system}' is disabled"),
            Wording::CameraHint => format!(
                "SYSTEM_DISABLED: system '{system}' is disabled; use the unified Camera with an enabled projection system"
            ),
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
    /// The error every call returns, when the requirement is off.
    fn disabled(&self, needs: Self::Needs, systems: &SystemSettings) -> Option<Rc<str>>;
    /// The table the namespace publishes.
    fn finish(&self, _lua: &Lua, _systems: &SystemSettings, table: Table) -> mlua::Result<Table> {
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

/// Gates whose functions say nothing about systems.
pub(in crate::runtime::bindings) trait NoNeeds: Gate<Needs = ()> {}
impl NoNeeds for Whole {}
impl NoNeeds for Ungated {}

impl Gate for Whole {
    type Needs = ();
    fn disabled(&self, (): (), _: &SystemSettings) -> Option<Rc<str>> {
        None
    }
    fn finish(&self, lua: &Lua, systems: &SystemSettings, table: Table) -> mlua::Result<Table> {
        super::super::disable_if_off(lua, systems, self.0, table)
    }
}

impl Gate for Ungated {
    type Needs = ();
    fn disabled(&self, (): (), _: &SystemSettings) -> Option<Rc<str>> {
        None
    }
}

impl Gate for PerFunction {
    type Needs = Needs;
    fn disabled(&self, needs: Needs, systems: &SystemSettings) -> Option<Rc<str>> {
        match needs {
            Needs::System(system, wording) if !systems.is_enabled(system) => Some(wording.message(system).into()),
            _ => None,
        }
    }
}

#[cfg_attr(not(any(feature = "audio", feature = "camera3d", feature = "random", feature = "physics2d", feature = "physics3d", feature = "spine", feature = "particle", feature = "effekseer", feature = "jobs", feature = "save")), allow(dead_code))]
impl<'a> Namespace<'a, Whole> {
    /// A namespace switched by `system` as a whole.
    pub(in crate::runtime::bindings) fn whole(lua: &'a Lua, state: &'a ApiState, systems: &SystemSettings, path: &'static str, system: &'static str) -> mlua::Result<Self> {
        Ok(Namespace::with_gate(lua, state, systems, path, lua.create_table()?, Whole(system)))
    }
}

impl<'a> Namespace<'a, Ungated> {
    /// A namespace no system switch turns off.
    pub(in crate::runtime::bindings) fn ungated(lua: &'a Lua, state: &'a ApiState, systems: &SystemSettings, path: &'static str) -> mlua::Result<Self> {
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
    pub(in crate::runtime::bindings) fn per_function(lua: &'a Lua, state: &'a ApiState, systems: &SystemSettings, path: &'static str) -> mlua::Result<Self> {
        Ok(Namespace::with_gate(lua, state, systems, path, lua.create_table()?, PerFunction))
    }
}

/// Registration in a namespace whose functions say nothing about systems.
impl<G: NoNeeds> Namespace<'_, G> {
    /// A function that only looks at the simulation; it may run anywhere.
    pub(in crate::runtime::bindings) fn read<A: Args, R: Out>(&self, name: &'static str, f: impl Fn(&Sim<'_>, A) -> mlua::Result<R> + Copy + 'static) -> mlua::Result<()> {
        self.add_read(name, (), f)
    }

    /// A function that changes the simulation. It refuses inside a UI view
    /// callback, where a change would happen on one host and not in replay.
    pub(in crate::runtime::bindings) fn change<A: Args, R: Out>(&self, name: &'static str, f: impl Fn(&mut SimMut<'_>, A) -> mlua::Result<R> + Copy + 'static) -> mlua::Result<()> {
        self.add_change(name, Kind::Change, (), f)
    }

    /// A change that does not refuse inside a view, as it never has. Only for
    /// functions on the frozen `CHANGE_ALLOWED_IN_VIEW` list.
    pub(in crate::runtime::bindings) fn change_allowed_in_view<A: Args, R: Out>(&self, name: &'static str, f: impl Fn(&mut SimMut<'_>, A) -> mlua::Result<R> + Copy + 'static) -> mlua::Result<()> {
        self.add_change(name, Kind::ChangeAllowedInView, (), f)
    }

    /// A function that writes only what the host sees (Host cells: the
    /// trace, the script profile), which rollback ignores. It changes no
    /// replay state, so it may run anywhere, as a read may.
    pub(in crate::runtime::bindings) fn note<A: Args, R: Out>(&self, name: &'static str, f: impl Fn(&Host<'_>, A) -> mlua::Result<R> + Copy + 'static) -> mlua::Result<()> {
        self.add_note(name, (), f)
    }

    /// A function that gets the VM and takes its Luau arguments as mlua
    /// converted them, reading them itself, even while it borrows; it may
    /// return Luau values. Only for functions on the frozen `RAW` list, each
    /// with its reason; `kind` says what it does (not `Note`: see
    /// `raw_note`).
    pub(in crate::runtime::bindings) fn raw<Raw: FromLuaMulti + 'static, R: IntoLuaMulti + 'static>(&self, name: &'static str, kind: RawKind, f: impl Fn(&Lua, &mut SimMut<'_>, Raw) -> mlua::Result<R> + Copy + 'static) -> mlua::Result<()> {
        self.add_raw(name, kind, (), f)
    }

    /// As `raw`, for a note: it gets [`Host`] (`RawKind::Note`).
    pub(in crate::runtime::bindings) fn raw_note<Raw: FromLuaMulti + 'static, R: IntoLuaMulti + 'static>(&self, name: &'static str, f: impl Fn(&Lua, &Host<'_>, Raw) -> mlua::Result<R> + Copy + 'static) -> mlua::Result<()> {
        self.add_raw_note(name, (), f)
    }
}

/// Registration in a namespace whose functions each name what they need.
#[cfg_attr(not(any(feature = "camera2d", feature = "camera3d")), allow(dead_code))]
impl Namespace<'_, PerFunction> {
    /// As the [`NoNeeds`] `read`, after checking `needs`.
    pub(in crate::runtime::bindings) fn read<A: Args, R: Out>(&self, name: &'static str, needs: Needs, f: impl Fn(&Sim<'_>, A) -> mlua::Result<R> + Copy + 'static) -> mlua::Result<()> {
        self.add_read(name, needs, f)
    }

    /// As the [`NoNeeds`] `change`, after checking `needs`.
    #[allow(dead_code)] // Every camera change predates the view check.
    pub(in crate::runtime::bindings) fn change<A: Args, R: Out>(&self, name: &'static str, needs: Needs, f: impl Fn(&mut SimMut<'_>, A) -> mlua::Result<R> + Copy + 'static) -> mlua::Result<()> {
        self.add_change(name, Kind::Change, needs, f)
    }

    /// As the [`NoNeeds`] `change_allowed_in_view`, after checking `needs`.
    pub(in crate::runtime::bindings) fn change_allowed_in_view<A: Args, R: Out>(&self, name: &'static str, needs: Needs, f: impl Fn(&mut SimMut<'_>, A) -> mlua::Result<R> + Copy + 'static) -> mlua::Result<()> {
        self.add_change(name, Kind::ChangeAllowedInView, needs, f)
    }

    /// As the [`NoNeeds`] `raw`, after checking `needs`.
    pub(in crate::runtime::bindings) fn raw<Raw: FromLuaMulti + 'static, R: IntoLuaMulti + 'static>(&self, name: &'static str, kind: RawKind, needs: Needs, f: impl Fn(&Lua, &mut SimMut<'_>, Raw) -> mlua::Result<R> + Copy + 'static) -> mlua::Result<()> {
        self.add_raw(name, kind, needs, f)
    }
}
