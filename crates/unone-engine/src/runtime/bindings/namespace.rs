//! How a namespace registers its Luau functions.
//!
//! A binding says what kind of function it is (`read`, `change`, ...), names
//! its arguments as Rust types ([`Arg`]) and returns a Rust value. It never
//! gets `ApiState`, and with `read` and `change` it never holds a Luau value
//! while it borrows the simulation: Luau arguments are decoded before the
//! borrow and the result is converted after it, so a table's `__index`
//! cannot run Luau code in the middle of a change.
//!
//! Every call runs in this order:
//! 0. A namespace made with [`Namespace::whole`] whose system is off is
//!    replaced by stubs in [`Namespace::with`]; its calls fail before any
//!    argument is converted.
//! 1. mlua converts the arguments to [`Args::Raw`]. `Raw` is exactly the type
//!    the binding took before, so argument errors read `bad argument #n`.
//! 2. `change` refuses inside a UI view callback (`UI_PURE_VIEW`).
//! 3. The function's own system requirement ([`Needs`]) is checked.
//! 4. [`Args::decode`] reads option tables, in the order the binding lists.
//! 5. The binding runs with [`Sim`] or [`SimMut`], borrowing what it needs;
//!    a system chosen by an argument is checked here (`require`).
//! 6. Borrows end with the binding; then the result is converted to Luau.
//!
//! When moving an existing function here, keep its order: if it checked
//! something before reading an option table, decoding first would change
//! which error wins. Two escape hatches keep such functions as they were,
//! each on a frozen list in the tests (namespace_tests.rs):
//! - `change_allowed_in_view`: a change that does not refuse inside a view
//!   yet (whether it should is decided separately);
//! - `raw`: a function that reads its Luau arguments itself, skipping step 4,
//!   because it checks something before it reads a table or reads Luau
//!   values while it borrows. Its [`RawKind`] says whether it reads, changes
//!   (refusing inside a view, step 2) or changes without refusing; the `RAW`
//!   list gives each one's reason.
//!
//! Binding closures must be `Copy`: they keep no state of their own, because
//! state outside the simulation cells would escape checkpoints and replay.
//! A `static`, `thread_local!`, atomic, lazy global or leaked box would get
//! around that; the source check in the tests refuses them in migrated files.
//!
//! The parts: `cells` (what a binding may borrow), `args` (how arguments and
//! results cross to and from Luau), `kinds` (each function's kind, the gates
//! and the registration methods). This file builds the table and runs each
//! kind's checks in the order above.
//!
//! Lean builds compile out namespaces, so the parts only some of them use say
//! which with a `cfg_attr(..., allow(dead_code))`.
use super::ApiState;
use crate::systems::SystemSettings;
use mlua::{FromLuaMulti, IntoLuaMulti, Lua, Table};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;

mod args;
mod cells;
mod kinds;

pub(super) use args::{Arg, Args, Fields, Xy, Xyz};
use args::Out;
pub(super) use cells::SimMut;
use cells::{Sim, SimCells};
#[cfg(test)]
pub(super) use kinds::Registered;
use kinds::{Gate, Kind};
pub(super) use kinds::{RawKind, Ungated};
#[allow(unused_imports)] // Lean builds compile out the namespaces that name these.
pub(super) use kinds::{Needs, PerFunction, Whole, Wording};

/// One Luau API table being built.
pub(super) struct Namespace<'a, G: Gate> {
    lua: &'a Lua,
    table: Table,
    path: &'static str,
    cells: Rc<SimCells>,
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

/// The UI-view refusal a function runs first, with its `{path}.{name}`.
type ViewGuard = Option<(Rc<Cell<usize>>, String)>;

impl<'a, G: Gate> Namespace<'a, G> {
    fn with_gate(lua: &'a Lua, state: &'a ApiState, systems: &SystemSettings, path: &'static str, gate: G) -> mlua::Result<Self> {
        Ok(Namespace {
            lua,
            table: lua.create_table()?,
            path,
            cells: Rc::new(SimCells::of(state)),
            view: Rc::clone(&state.pure_view),
            packages: &state.runtime_packages,
            systems: Rc::new(systems.clone()),
            gate,
        })
    }

    /// Register the namespace's functions with `bind` and return the table.
    /// A [`Whole`] namespace whose system is off becomes stubs naming the
    /// switch.
    pub(super) fn with(self, bind: impl FnOnce(&Self) -> mlua::Result<()>) -> mlua::Result<Table> {
        bind(&self)?;
        self.gate.finish(self.lua, &self.systems, self.table)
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
        let declared = self.packages.get(package.id)
            .is_some_and(|version| package.manifest["version"].as_str() == Some(version.as_str()));
        let (view, label) = (Rc::clone(&self.view), format!("{}.{name}", self.path));
        let guard = self.lua.create_function(move |_, ()| super::ensure_not_view(&view, &label))?;
        let table: Table = self.lua.load(package.source).set_name(package.chunk)
            .call((super::value::json_to_lua(self.lua, package.manifest)?, declared, guard))?;
        self.table.set(name, table)
    }

    fn add_read<A: Args, R: Out>(&self, name: &'static str, needs: G::Needs, f: impl Fn(&Sim<'_>, A) -> mlua::Result<R> + Copy + 'static) -> mlua::Result<()> {
        let (cells, systems) = (Rc::clone(&self.cells), Rc::clone(&self.systems));
        let disabled = self.gate.disabled(needs, &systems);
        self.register(name, Kind::Read, move |_, raw: A::Raw| {
            refuse_if(&disabled)?;
            let args = A::decode(raw)?;
            f(&Sim::new(&cells, &systems), args)
        })
    }

    fn add_change<A: Args, R: Out>(&self, name: &'static str, kind: Kind, needs: G::Needs, f: impl Fn(&mut SimMut<'_>, A) -> mlua::Result<R> + Copy + 'static) -> mlua::Result<()> {
        let (cells, systems) = (Rc::clone(&self.cells), Rc::clone(&self.systems));
        let disabled = self.gate.disabled(needs, &systems);
        let guard = self.view_guard(name, kind == Kind::Change);
        self.register(name, kind, move |_, raw: A::Raw| {
            refuse_in_view(&guard)?;
            refuse_if(&disabled)?;
            let args = A::decode(raw)?;
            f(&mut SimMut::new(&cells, &systems), args)
        })
    }

    fn add_raw<Raw: FromLuaMulti + 'static, R: Out>(&self, name: &'static str, kind: RawKind, needs: G::Needs, f: impl Fn(&mut SimMut<'_>, Raw) -> mlua::Result<R> + Copy + 'static) -> mlua::Result<()> {
        let (cells, systems) = (Rc::clone(&self.cells), Rc::clone(&self.systems));
        let disabled = self.gate.disabled(needs, &systems);
        let guard = self.view_guard(name, matches!(kind, RawKind::Change));
        self.register(name, Kind::Raw(kind), move |_, raw: Raw| {
            refuse_in_view(&guard)?;
            refuse_if(&disabled)?;
            f(&mut SimMut::new(&cells, &systems), raw)
        })
    }

    fn view_guard(&self, name: &'static str, refuses: bool) -> ViewGuard {
        refuses.then(|| (Rc::clone(&self.view), format!("{}.{name}", self.path)))
    }

    fn register<Raw: FromLuaMulti + 'static, R: IntoLuaMulti + 'static>(&self, name: &'static str, kind: Kind, call: impl Fn(&Lua, Raw) -> mlua::Result<R> + 'static) -> mlua::Result<()> {
        #[cfg(test)]
        if let Some(registered) = self.lua.app_data_ref::<Registered>() {
            registered.0.borrow_mut().push((format!("{}.{name}", self.path), kind));
        }
        #[cfg(not(test))]
        let _ = kind;
        self.table.set(name, self.lua.create_function(call)?)
    }
}

fn refuse_in_view(guard: &ViewGuard) -> mlua::Result<()> {
    match guard {
        Some((view, label)) => super::ensure_not_view(view, label),
        None => Ok(()),
    }
}

fn refuse_if(disabled: &Option<Rc<str>>) -> mlua::Result<()> {
    match disabled {
        Some(message) => Err(mlua::Error::RuntimeError(message.to_string())),
        None => Ok(()),
    }
}

#[cfg(test)]
#[path = "namespace_tests.rs"]
mod tests;
