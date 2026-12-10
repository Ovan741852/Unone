//! How a namespace registers its Luau functions.
//!
//! A binding says what kind of function it is (`read`, `change`, `note`,
//! ...), names its arguments as Rust types ([`Arg`]) and returns a Rust
//! value. It never gets `ApiState`, and except with `raw` it never holds a
//! Luau value while it borrows a cell: Luau arguments are decoded before the
//! borrow and the result is converted after it, so a table's `__index`
//! cannot run Luau code in the middle of a change.
//!
//! Every call runs in this order:
//! 0. A namespace made with [`Namespace::whole`] whose system is off is
//!    replaced by stubs in [`Namespace::with`]; its calls fail before any
//!    argument is converted.
//! 1. `change` (and `raw_change`) refuses inside a UI view callback
//!    (`UI_PURE_VIEW`).
//! 2. The function's own system requirement ([`Needs`]) is checked.
//! 3. The arguments, which arrive as they came, are converted to
//!    [`Args::Raw`]; an argument that does not convert is reported as
//!    `api.{path}: argument {n}: expected a number, got nil`.
//! 4. [`Args::decode`] reads option tables, in the order the binding lists,
//!    refusing unknown keys first; a field that does not convert is reported
//!    as `api.{path}: field 'x': ...`. A hand-written `Args` may use the
//!    [`Decode`] context (the VM's array registry) and nothing else; it never
//!    calls a Luau function (a binding that calls Luau is raw).
//! 5. The binding runs with [`Sim`] or [`SimMut`] (Sim cells) or [`Host`]
//!    (Host cells, `note`), borrowing what it needs; a system chosen by an
//!    argument is checked here (`require`).
//! 6. Borrows end with the binding; then the result is converted to Luau.
//!
//! The kinds: `read` looks at Sim cells; `change` changes them (or asks the
//! host for something) and refuses inside a view; `note` writes only Host
//! cells (what the host saw, which rollback ignores) and may run anywhere,
//! as a read may.
//!
//! One escape hatch skips step 4: `raw_read`, `raw_change` and `raw_note`
//! get the VM and read their Luau arguments themselves, because they read
//! Luau values while they borrow, return or keep Luau values, or call Luau.
//! Each does what the kind of the same name does; the `RAW` list in the tests
//! (namespace_tests.rs) gives each one's reason (it is reviewed, not a debt
//! list: calling Luau is a reason a new function may have).
//!
//! Adding a function: register it at the end of its namespace's bind
//! function (members' insertion order decides the order Luau `pairs` sees,
//! which the bindings golden records), give it a typing in `engine.d.luau`
//! and an entry in the API catalogue (api/descriptors/<namespace>.rs, see
//! api/descriptors.rs for where in it), and regenerate the bindings
//! golden, since the API's behaviour changes on purpose. A function in a file
//! that is still unmigrated (`UNMIGRATED`) moves its whole file first, or
//! sits in a new migrated file the old bind function calls.
//!
//! Binding closures must be `Copy`: they keep no state of their own, because
//! state outside the cells would escape checkpoints and replay. A `static`,
//! `thread_local!`, atomic, lock, lazy global or leaked value would get around that;
//! the source check in the tests refuses them in migrated files.
//!
//! The parts: `cells` (what a binding may borrow), `args` (how arguments and
//! results cross to and from Luau, and how their errors name the function),
//! `kinds` (each function's kind, the gates and the registration methods).
//! This file builds the table and runs each kind's checks in the order above.
//!
//! Lean builds compile out namespaces, so the parts only some of them use say
//! which with a `cfg_attr(..., allow(dead_code))`.
use super::ApiState;
use crate::systems::SystemSettings;
use mlua::{FromLuaMulti, Function, IntoLuaMulti, Lua, MultiValue, Table};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;

mod args;
mod cells;
mod kinds;

use args::Out;
pub(super) use args::{Arg, Args, Decode, Fields, Xy, Xyz, field, only_keys, within};
use cells::Cells;
pub(super) use cells::{Host, Sim, SimMut};
#[cfg(test)]
pub(super) use kinds::Registered;
use kinds::{Gate, Kind};
pub(super) use kinds::{RawKind, Ungated};
#[allow(unused_imports)] // Lean builds compile out the namespaces that name these.
pub(super) use {
    args::{Bytes, Integer, missing_field},
    kinds::{Needs, PerFunction, Whole, Wording},
};

/// One Luau API table being built.
pub(super) struct Namespace<'a, G: Gate> {
    lua: &'a Lua,
    table: Table,
    /// The table's path from `api` ("" for `api` itself), as errors name it.
    path: Rc<str>,
    /// The other path of a table published under two names (`nested`).
    #[cfg_attr(not(test), allow(dead_code))] // Only the tests' record of registrations reads it.
    alias: Option<Rc<str>>,
    cells: Rc<Cells>,
    view: Rc<Cell<usize>>,
    /// The project's `runtime_packages` declarations, for [`Namespace::package`].
    packages: &'a BTreeMap<String, String>,
    systems: Rc<SystemSettings>,
    gate: G,
}

/// A Luau package the engine bundles, published by [`Namespace::package`].
pub(super) struct Package {
    /// The `runtime_packages` key a project declares it under.
    pub(super) id: &'static str,
    /// The chunk name its errors and tracebacks show.
    pub(super) chunk: &'static str,
    pub(super) source: &'static str,
    /// Its manifest; the declared version must equal its `version`.
    pub(super) manifest: serde_json::Value,
}

/// What runs before one function's binding (steps 1 to 4), and the path its
/// errors name.
struct Entry {
    /// `{path}.{name}`: the function's path from `api`.
    label: Rc<str>,
    /// The UI-view depth, for a function that refuses inside a view.
    view: Option<Rc<Cell<usize>>>,
    /// The error every call returns while its system is off.
    disabled: Option<Rc<str>>,
}

impl Entry {
    /// Steps 1 to 3: refuse inside a view or while the system is off, then
    /// convert the arguments, naming the function and the argument.
    fn convert<Raw: FromLuaMulti>(&self, lua: &Lua, arguments: MultiValue) -> mlua::Result<Raw> {
        if let Some(view) = &self.view {
            super::ensure_not_view(view, &self.label)?;
        }
        if let Some(message) = &self.disabled {
            return Err(mlua::Error::RuntimeError(message.to_string()));
        }
        Raw::from_lua_args(arguments, 1, None, lua).map_err(|error| args::argument_error(&self.label, error))
    }

    /// Steps 1 to 4.
    fn decode<A: Args>(&self, lua: &Lua, arguments: MultiValue) -> mlua::Result<A> {
        let raw = self.convert::<A::Raw>(lua, arguments)?;
        self.name(A::decode(raw, &Decode::new(lua)))
    }

    /// `result` with an argument error that decoding (or the binding) left
    /// unnamed given the function's path.
    fn name<T>(&self, result: mlua::Result<T>) -> mlua::Result<T> {
        result.map_err(|error| args::named(&self.label, error))
    }
}

impl<'a, G: Gate> Namespace<'a, G> {
    fn with_gate(lua: &'a Lua, state: &'a ApiState, systems: &SystemSettings, path: &'static str, table: Table, gate: G) -> Self {
        Namespace {
            lua,
            table,
            path: path.into(),
            alias: None,
            cells: Rc::new(Cells::of(state)),
            view: Rc::clone(&state.pure_view),
            packages: &state.runtime_packages,
            systems: Rc::new(systems.clone()),
            gate,
        }
    }

    /// Register the namespace's functions with `bind` and return the table.
    /// A [`Whole`] namespace whose system is off becomes stubs naming the
    /// switch.
    pub(super) fn with(self, bind: impl FnOnce(&Self) -> mlua::Result<()>) -> mlua::Result<Table> {
        bind(&self)?;
        self.gate.finish(self.lua, &self.systems, self.table, &self.path)
    }

    /// Publish a table of functions as member `name`, and as `alias` too when
    /// given (the same table under both names). Its functions register with
    /// `bind` like this namespace's own, under the same gate; the
    /// namespace's `with` applies the gate to it.
    pub(super) fn nested(
        &self,
        name: &'static str,
        alias: Option<&'static str>,
        bind: impl FnOnce(&Self) -> mlua::Result<()>,
    ) -> mlua::Result<()> {
        let child = Namespace {
            lua: self.lua,
            table: self.lua.create_table()?,
            path: self.label(name).into(),
            alias: alias.map(|alias| self.label(alias).into()),
            cells: Rc::clone(&self.cells),
            view: Rc::clone(&self.view),
            packages: self.packages,
            systems: Rc::clone(&self.systems),
            gate: self.gate,
        };
        bind(&child)?;
        self.publish(name, child.table.clone())?;
        match alias {
            Some(alias) => self.publish(alias, child.table),
            None => Ok(()),
        }
    }

    /// Place a function built outside `Namespace` at its position, so the
    /// table keeps the order Luau `pairs` sees. Only for functions on the
    /// frozen `UNMIGRATED` list.
    pub(super) fn unmigrated(&self, name: &'static str, function: Function) -> mlua::Result<()> {
        self.publish(name, function)
    }

    /// Publish a bundled Luau package as member `name` (`input.gestures`).
    ///
    /// It is not a function: it is a table of Luau functions that keep their
    /// own Luau state and borrow no simulation cell, so it has no kind. Its
    /// chunk runs once, here, with (manifest, declared, guard): `declared`
    /// says whether the project declared exactly the manifest's version, and
    /// `guard()` refuses inside a UI view, naming `{path}.{name}`, for the
    /// package to call before it creates state.
    pub(super) fn package(&self, name: &'static str, package: Package) -> mlua::Result<()> {
        let declared = self.packages.get(package.id).is_some_and(|version| package.manifest["version"].as_str() == Some(version.as_str()));
        let (view, label) = (Rc::clone(&self.view), self.label(name));
        let guard = self.lua.create_function(move |_, ()| super::ensure_not_view(&view, &label))?;
        let table: Table = self.lua.load(package.source).set_name(package.chunk).call((
            super::value::json_to_lua(self.lua, package.manifest)?,
            declared,
            guard,
        ))?;
        self.publish(name, table)
    }

    fn add_read<A: Args, R: Out>(
        &self,
        name: &'static str,
        needs: G::Needs,
        f: impl Fn(&Sim<'_>, A) -> mlua::Result<R> + Copy + 'static,
    ) -> mlua::Result<()> {
        let (cells, systems, entry) = (Rc::clone(&self.cells), Rc::clone(&self.systems), self.entry(name, false, needs));
        self.register(name, Kind::Read, move |lua, arguments| {
            let args = entry.decode::<A>(lua, arguments)?;
            entry.name(f(&Sim::new(&cells, &systems, &entry.label), args))
        })
    }

    fn add_change<A: Args, R: Out>(
        &self,
        name: &'static str,
        needs: G::Needs,
        f: impl Fn(&mut SimMut<'_>, A) -> mlua::Result<R> + Copy + 'static,
    ) -> mlua::Result<()> {
        let (cells, systems, entry) = (Rc::clone(&self.cells), Rc::clone(&self.systems), self.entry(name, true, needs));
        self.register(name, Kind::Change, move |lua, arguments| {
            let args = entry.decode::<A>(lua, arguments)?;
            entry.name(f(&mut SimMut::new(&cells, &systems, &entry.label), args))
        })
    }

    fn add_note<A: Args>(
        &self,
        name: &'static str,
        needs: G::Needs,
        f: impl Fn(&Host<'_>, A) -> mlua::Result<()> + Copy + 'static,
    ) -> mlua::Result<()> {
        let (cells, entry) = (Rc::clone(&self.cells), self.entry(name, false, needs));
        self.register(name, Kind::Note, move |lua, arguments| {
            let args = entry.decode::<A>(lua, arguments)?;
            entry.name(f(&Host::new(&cells), args))
        })
    }

    fn add_raw_change<Raw: FromLuaMulti + 'static, R: IntoLuaMulti + 'static>(
        &self,
        name: &'static str,
        needs: G::Needs,
        f: impl Fn(&Lua, &mut SimMut<'_>, Raw) -> mlua::Result<R> + Copy + 'static,
    ) -> mlua::Result<()> {
        let (cells, systems, entry) = (Rc::clone(&self.cells), Rc::clone(&self.systems), self.entry(name, true, needs));
        self.register(name, Kind::Raw(RawKind::Change), move |lua, arguments| {
            let raw = entry.convert::<Raw>(lua, arguments)?;
            entry.name(f(lua, &mut SimMut::new(&cells, &systems, &entry.label), raw))
        })
    }

    fn add_raw_read<Raw: FromLuaMulti + 'static, R: IntoLuaMulti + 'static>(
        &self,
        name: &'static str,
        needs: G::Needs,
        f: impl Fn(&Lua, &Sim<'_>, Raw) -> mlua::Result<R> + Copy + 'static,
    ) -> mlua::Result<()> {
        let (cells, systems, entry) = (Rc::clone(&self.cells), Rc::clone(&self.systems), self.entry(name, false, needs));
        self.register(name, Kind::Raw(RawKind::Read), move |lua, arguments| {
            let raw = entry.convert::<Raw>(lua, arguments)?;
            entry.name(f(lua, &Sim::new(&cells, &systems, &entry.label), raw))
        })
    }

    fn add_raw_note<Raw: FromLuaMulti + 'static, R: IntoLuaMulti + 'static>(
        &self,
        name: &'static str,
        needs: G::Needs,
        f: impl Fn(&Lua, &Host<'_>, Raw) -> mlua::Result<R> + Copy + 'static,
    ) -> mlua::Result<()> {
        let (cells, entry) = (Rc::clone(&self.cells), self.entry(name, false, needs));
        self.register(name, Kind::Raw(RawKind::Note), move |lua, arguments| {
            let raw = entry.convert::<Raw>(lua, arguments)?;
            entry.name(f(lua, &Host::new(&cells), raw))
        })
    }

    /// `{path}.{name}`, or `name` in `api` itself.
    fn label(&self, name: &str) -> String {
        if self.path.is_empty() { name.to_string() } else { format!("{}.{name}", self.path) }
    }

    /// The checks of function `name`: a change refuses inside a view; `needs`
    /// is checked now, and a call fails while it is off.
    fn entry(&self, name: &'static str, refuses_in_view: bool, needs: G::Needs) -> Entry {
        let label: Rc<str> = self.label(name).into();
        Entry { view: refuses_in_view.then(|| Rc::clone(&self.view)), disabled: self.gate.disabled(needs, &self.systems, &label), label }
    }

    /// Publish `call`, which takes the arguments as they came.
    fn register<R: IntoLuaMulti + 'static>(
        &self,
        name: &'static str,
        kind: Kind,
        call: impl Fn(&Lua, MultiValue) -> mlua::Result<R> + 'static,
    ) -> mlua::Result<()> {
        #[cfg(test)]
        if let Some(registered) = self.lua.app_data_ref::<Registered>() {
            let mut registered = registered.0.borrow_mut();
            registered.push((self.label(name), kind));
            if let Some(alias) = &self.alias {
                registered.push((format!("{alias}.{name}"), kind));
            }
        }
        #[cfg(not(test))]
        let _ = kind;
        self.publish(name, self.lua.create_function(call)?)
    }

    /// Set member `name` once: registering a name twice would silently
    /// replace the first function.
    fn publish(&self, name: &'static str, value: impl mlua::IntoLua) -> mlua::Result<()> {
        assert!(!self.table.contains_key(name)?, "{} is registered twice", self.label(name));
        self.table.set(name, value)
    }
}

#[cfg(test)]
#[path = "namespace_tests.rs"]
mod tests;
