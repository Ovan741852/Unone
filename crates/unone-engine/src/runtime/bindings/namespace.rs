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
//! - `raw_change_allowed_in_view`: a change that reads its Luau arguments
//!   itself, while it borrows, and does not refuse inside a view either.
//!
//! Binding closures must be `Copy`: they keep no state of their own, because
//! state outside the simulation cells would escape checkpoints and replay.
//! A `static`, `thread_local!`, atomic, lazy global or leaked box would get
//! around that; the source check in the tests refuses them in migrated files.
//!
//! Lean builds compile out namespaces, so the parts only some of them use say
//! which with a `cfg_attr(..., allow(dead_code))`.
use super::ApiState;
#[cfg(feature = "random")]
use crate::runtime::DeterministicRng;
use crate::runtime::InputState;
use crate::systems::SystemSettings;
use crate::world::{Vec2, Vec3, World};
use mlua::{FromLua, FromLuaMulti, IntoLua, IntoLuaMulti, Lua, Table, Value};
use std::cell::{Cell, Ref, RefCell, RefMut};
use std::collections::BTreeMap;
use std::rc::Rc;

/// The simulation cells a binding may borrow. Each cell is part of replay:
/// rollback checkpoints copy it. Save joins as its namespace moves here.
struct SimCells {
    world: Rc<RefCell<World>>,
    input: Rc<RefCell<InputState>>,
    #[cfg(feature = "random")]
    random: Rc<RefCell<DeterministicRng>>,
}

/// What a `read` binding may look at.
pub(super) struct Sim<'c> {
    cells: &'c SimCells,
    systems: &'c SystemSettings,
}

/// What a `change` binding may look at and change.
pub(super) struct SimMut<'c> {
    cells: &'c SimCells,
    systems: &'c SystemSettings,
}

impl Sim<'_> {
    pub(super) fn world(&self) -> Ref<'_, World> {
        self.cells.world.borrow()
    }

    /// This tick's input. The action reads it notes (dev-tools) are not
    /// replay state.
    pub(super) fn input(&self) -> Ref<'_, InputState> {
        self.cells.input.borrow()
    }

    /// Fail unless `system` is on, for a function whose system depends on its
    /// arguments; in a [`PerFunction`] namespace register such a function
    /// with `Needs::Nothing`. `system` must be a system id from `systems.rs`
    /// (an unknown id is never on). The error has the short wording:
    /// "SYSTEM_DISABLED: system 'x' is disabled".
    #[allow(dead_code)] // No read depends on an argument's system yet.
    pub(super) fn require(&self, system: &'static str) -> mlua::Result<()> {
        require(self.systems, system)
    }
}

impl SimMut<'_> {
    #[cfg_attr(not(any(feature = "camera2d", feature = "camera3d")), allow(dead_code))] // Only camera looks before it changes.
    pub(super) fn world(&self) -> Ref<'_, World> {
        self.cells.world.borrow()
    }

    /// The world to change. While it is held, `world()` does not compile.
    pub(super) fn world_mut(&mut self) -> RefMut<'_, World> {
        self.cells.world.borrow_mut()
    }

    /// The game's random generator; every draw changes it. Fails while the
    /// `random` system is off, so no other namespace can draw from it then.
    #[cfg(feature = "random")]
    pub(super) fn random_mut(&mut self) -> mlua::Result<RefMut<'_, DeterministicRng>> {
        require(self.systems, "random")?;
        Ok(self.cells.random.borrow_mut())
    }

    /// As [`Sim::require`]; call it before `world_mut`.
    #[cfg_attr(not(any(feature = "camera2d", feature = "camera3d")), allow(dead_code))] // Only camera picks a system by argument.
    pub(super) fn require(&self, system: &'static str) -> mlua::Result<()> {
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

/// One argument as the binding wants it, decoded from what mlua converted.
///
/// `Send` keeps Luau handles out: `Table`, `Function` and `Value` are not
/// `Send`, so no `Arg` can carry one into the binding. Types that read a table
/// take `Raw = Table` and read it with [`Fields`] in `decode`; they must not
/// implement `FromLua`, or field errors would be reported as argument errors.
pub(super) trait Arg: Sized + Send + 'static {
    type Raw: FromLua + 'static;
    fn decode(raw: Self::Raw) -> mlua::Result<Self>;
}

/// All of a function's arguments: `()`, one [`Arg`], or a tuple of up to
/// five decoded left to right. `()` accepts and ignores any arguments, as it
/// always has.
pub(super) trait Args: Sized + Send + 'static {
    type Raw: FromLuaMulti + 'static;
    fn decode(raw: Self::Raw) -> mlua::Result<Self>;
}

macro_rules! plain_args {
    ($($kind:ty),*) => {$(
        impl Arg for $kind {
            type Raw = $kind;
            fn decode(raw: $kind) -> mlua::Result<$kind> {
                Ok(raw)
            }
        }
    )*};
}
plain_args!(String, bool, f64, f32, i64, i32, u64, u32, u16, u8, usize);

impl<T: Arg> Arg for Option<T> {
    type Raw = Option<T::Raw>;
    fn decode(raw: Self::Raw) -> mlua::Result<Self> {
        raw.map(T::decode).transpose()
    }
}

impl Args for () {
    type Raw = ();
    fn decode((): ()) -> mlua::Result<()> {
        Ok(())
    }
}

impl<T: Arg> Args for T {
    type Raw = T::Raw;
    fn decode(raw: T::Raw) -> mlua::Result<T> {
        T::decode(raw)
    }
}

macro_rules! tuple_args {
    ($($name:ident),+) => {
        impl<$($name: Arg),+> Args for ($($name,)+) {
            type Raw = ($($name::Raw,)+);
            #[allow(non_snake_case)]
            fn decode(($($name,)+): Self::Raw) -> mlua::Result<Self> {
                // Left to right: each decode finishes before the next starts.
                Ok(($($name::decode($name)?,)+))
            }
        }
    };
}
tuple_args!(A, B);
tuple_args!(A, B, C);
tuple_args!(A, B, C, D);
tuple_args!(A, B, C, D, E);

/// An option table whose keys were checked against the list it declares.
///
/// `checked` rejects any other key first (`OPTION_UNKNOWN_FIELD`), and `get`
/// reads only declared keys, so the list and the reads cannot drift apart:
/// reading an undeclared key is a bug in the binding and panics in debug
/// builds. Read fields in the order the binding always has; the order decides
/// which error a table with several bad fields reports.
pub(super) struct Fields {
    table: Table,
    declared: &'static [&'static str],
}

#[cfg_attr(not(feature = "audio"), allow(dead_code))] // Only audio declares its option keys yet.
impl Fields {
    pub(super) fn checked(table: Table, declared: &'static [&'static str], context: &str) -> mlua::Result<Self> {
        super::reject_unknown_keys(&table, declared, context)?;
        Ok(Fields { table, declared })
    }

    pub(super) fn get<T: FromLua>(&self, key: &'static str) -> mlua::Result<T> {
        debug_assert!(self.declared.contains(&key), "'{key}' is read but not declared");
        self.table.get(key)
    }
}

/// A point as `{x, y}`. As an argument it reads x then y and ignores other
/// keys, as the bindings always have.
pub(super) struct Xy(pub(super) Vec2);

impl Arg for Xy {
    type Raw = Table;
    fn decode(table: Table) -> mlua::Result<Self> {
        Ok(Xy(Vec2 { x: table.get("x")?, y: table.get("y")? }))
    }
}

impl IntoLua for Xy {
    fn into_lua(self, lua: &Lua) -> mlua::Result<Value> {
        let table = lua.create_table()?;
        table.set("x", self.0.x)?;
        table.set("y", self.0.y)?;
        Ok(Value::Table(table))
    }
}

/// A point as `{x, y, z}`. As an argument it reads x, y then z and ignores
/// other keys, as the bindings always have.
pub(super) struct Xyz(pub(super) Vec3);

impl Arg for Xyz {
    type Raw = Table;
    fn decode(table: Table) -> mlua::Result<Self> {
        Ok(Xyz(Vec3 { x: table.get("x")?, y: table.get("y")?, z: table.get("z")? }))
    }
}

impl IntoLua for Xyz {
    fn into_lua(self, lua: &Lua) -> mlua::Result<Value> {
        let table = lua.create_table()?;
        table.set("x", self.0.x)?;
        table.set("y", self.0.y)?;
        table.set("z", self.0.z)?;
        Ok(Value::Table(table))
    }
}

/// How a disabled system's error reads; both wordings are kept as they were.
#[derive(Clone, Copy)]
pub(super) enum Wording {
    /// "system 'x' is disabled"
    Short,
    /// The short wording plus a pointer to the unified camera.
    #[cfg_attr(not(any(feature = "camera2d", feature = "camera3d")), allow(dead_code))]
    CameraHint,
}

impl Wording {
    fn message(self, system: &str) -> String {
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
pub(super) enum Needs {
    /// Nothing, or a system chosen from the arguments (`require`).
    Nothing,
    System(&'static str, Wording),
}

/// Where a namespace's system switch is checked. It decides whether each
/// registration names what it needs: only [`PerFunction`] takes [`Needs`].
pub(super) trait Gate {
    type Needs: Copy;
    /// The error every call returns, when the requirement is off.
    fn disabled(&self, needs: Self::Needs, systems: &SystemSettings) -> Option<Rc<str>>;
    /// The table the namespace publishes.
    fn finish(&self, _lua: &Lua, _systems: &SystemSettings, table: Table) -> mlua::Result<Table> {
        Ok(table)
    }
}

/// The whole namespace belongs to one system, applied in `with`.
pub(super) struct Whole(&'static str);
/// The namespace has no system switch (entity, input).
pub(super) struct Ungated;
/// Each function names what it needs (camera).
pub(super) struct PerFunction;

/// Gates whose functions say nothing about systems.
pub(super) trait NoNeeds: Gate<Needs = ()> {}
impl NoNeeds for Whole {}
impl NoNeeds for Ungated {}

impl Gate for Whole {
    type Needs = ();
    fn disabled(&self, (): (), _: &SystemSettings) -> Option<Rc<str>> {
        None
    }
    fn finish(&self, lua: &Lua, systems: &SystemSettings, table: Table) -> mlua::Result<Table> {
        super::disable_if_off(lua, systems, self.0, table)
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

/// What a registered function does to replay state; tests check each live
/// function has one and that the escape hatches only shrink.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Read,
    Change,
    ChangeAllowedInView,
    RawChangeAllowedInView,
}

/// Every function registered through a namespace, by full path (test only).
#[cfg(test)]
#[derive(Default)]
pub(super) struct Registered(pub(super) RefCell<Vec<(String, Kind)>>);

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

#[cfg_attr(not(any(feature = "audio", feature = "camera3d", feature = "random", feature = "physics2d", feature = "physics3d")), allow(dead_code))]
impl<'a> Namespace<'a, Whole> {
    /// A namespace switched by `system` as a whole.
    pub(super) fn whole(lua: &'a Lua, state: &'a ApiState, systems: &SystemSettings, path: &'static str, system: &'static str) -> mlua::Result<Self> {
        Namespace::with_gate(lua, state, systems, path, Whole(system))
    }
}

impl<'a> Namespace<'a, Ungated> {
    /// A namespace no system switch turns off.
    pub(super) fn ungated(lua: &'a Lua, state: &'a ApiState, systems: &SystemSettings, path: &'static str) -> mlua::Result<Self> {
        Namespace::with_gate(lua, state, systems, path, Ungated)
    }
}

#[cfg_attr(not(any(feature = "camera2d", feature = "camera3d")), allow(dead_code))]
impl<'a> Namespace<'a, PerFunction> {
    /// A namespace whose functions each say which system they need.
    pub(super) fn per_function(lua: &'a Lua, state: &'a ApiState, systems: &SystemSettings, path: &'static str) -> mlua::Result<Self> {
        Namespace::with_gate(lua, state, systems, path, PerFunction)
    }
}

/// Registration in a namespace whose functions say nothing about systems.
impl<G: NoNeeds> Namespace<'_, G> {
    /// A function that only looks at the simulation; it may run anywhere.
    pub(super) fn read<A: Args, R: Out>(&self, name: &'static str, f: impl Fn(&Sim<'_>, A) -> mlua::Result<R> + Copy + 'static) -> mlua::Result<()> {
        self.add_read(name, (), f)
    }

    /// A function that changes the simulation. It refuses inside a UI view
    /// callback, where a change would happen on one host and not in replay.
    pub(super) fn change<A: Args, R: Out>(&self, name: &'static str, f: impl Fn(&mut SimMut<'_>, A) -> mlua::Result<R> + Copy + 'static) -> mlua::Result<()> {
        self.add_change(name, Kind::Change, (), f)
    }

    /// A change that does not refuse inside a view, as it never has. Only for
    /// functions on the frozen `CHANGE_ALLOWED_IN_VIEW` list.
    #[cfg_attr(not(any(feature = "camera3d", feature = "physics2d", feature = "physics3d")), allow(dead_code))]
    pub(super) fn change_allowed_in_view<A: Args, R: Out>(&self, name: &'static str, f: impl Fn(&mut SimMut<'_>, A) -> mlua::Result<R> + Copy + 'static) -> mlua::Result<()> {
        self.add_change(name, Kind::ChangeAllowedInView, (), f)
    }
}

/// Registration in a namespace whose functions each name what they need.
#[cfg_attr(not(any(feature = "camera2d", feature = "camera3d")), allow(dead_code))]
impl Namespace<'_, PerFunction> {
    /// As the [`NoNeeds`] `read`, after checking `needs`.
    pub(super) fn read<A: Args, R: Out>(&self, name: &'static str, needs: Needs, f: impl Fn(&Sim<'_>, A) -> mlua::Result<R> + Copy + 'static) -> mlua::Result<()> {
        self.add_read(name, needs, f)
    }

    /// As the [`NoNeeds`] `change`, after checking `needs`.
    #[allow(dead_code)] // Every camera change predates the view check.
    pub(super) fn change<A: Args, R: Out>(&self, name: &'static str, needs: Needs, f: impl Fn(&mut SimMut<'_>, A) -> mlua::Result<R> + Copy + 'static) -> mlua::Result<()> {
        self.add_change(name, Kind::Change, needs, f)
    }

    /// As the [`NoNeeds`] `change_allowed_in_view`, after checking `needs`.
    pub(super) fn change_allowed_in_view<A: Args, R: Out>(&self, name: &'static str, needs: Needs, f: impl Fn(&mut SimMut<'_>, A) -> mlua::Result<R> + Copy + 'static) -> mlua::Result<()> {
        self.add_change(name, Kind::ChangeAllowedInView, needs, f)
    }

    /// A change that takes its Luau arguments as they come and reads them
    /// itself, even while it borrows, and does not refuse inside a view. Only
    /// for functions on the frozen `RAW_CHANGE_ALLOWED_IN_VIEW` list, each
    /// with a comment saying why it cannot decode first.
    pub(super) fn raw_change_allowed_in_view<Raw: FromLuaMulti + 'static, R: Out>(&self, name: &'static str, needs: Needs, f: impl Fn(&mut SimMut<'_>, Raw) -> mlua::Result<R> + Copy + 'static) -> mlua::Result<()> {
        let (cells, systems) = (Rc::clone(&self.cells), Rc::clone(&self.systems));
        let disabled = self.gate.disabled(needs, &systems);
        self.register(name, Kind::RawChangeAllowedInView, move |_, raw: Raw| {
            refuse_if(&disabled)?;
            f(&mut SimMut { cells: &cells, systems: &systems }, raw)
        })
    }
}

/// What a binding returns: anything mlua converts that holds no Luau value
/// (`Send`). Tables are built after the borrow, by a type implementing
/// `IntoLua`, such as [`Xy`].
pub(super) trait Out: IntoLuaMulti + Send + 'static {}
impl<T: IntoLuaMulti + Send + 'static> Out for T {}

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

impl<'a, G: Gate> Namespace<'a, G> {
    fn with_gate(lua: &'a Lua, state: &'a ApiState, systems: &SystemSettings, path: &'static str, gate: G) -> mlua::Result<Self> {
        let cells = SimCells {
            world: Rc::clone(&state.world),
            input: Rc::clone(&state.input),
            #[cfg(feature = "random")]
            random: Rc::clone(&state.random),
        };
        Ok(Namespace {
            lua,
            table: lua.create_table()?,
            path,
            cells: Rc::new(cells),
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
            f(&Sim { cells: &cells, systems: &systems }, args)
        })
    }

    fn add_change<A: Args, R: Out>(&self, name: &'static str, kind: Kind, needs: G::Needs, f: impl Fn(&mut SimMut<'_>, A) -> mlua::Result<R> + Copy + 'static) -> mlua::Result<()> {
        let (cells, systems) = (Rc::clone(&self.cells), Rc::clone(&self.systems));
        let disabled = self.gate.disabled(needs, &systems);
        let guard = (kind == Kind::Change).then(|| (Rc::clone(&self.view), format!("{}.{name}", self.path)));
        self.register(name, kind, move |_, raw: A::Raw| {
            if let Some((view, label)) = &guard {
                super::ensure_not_view(view, label)?;
            }
            refuse_if(&disabled)?;
            let args = A::decode(raw)?;
            f(&mut SimMut { cells: &cells, systems: &systems }, args)
        })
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

// An `Arg` or `Out` cannot carry a Luau handle only while these are not `Send`
// (mlua's `send` feature would make them `Send`); this stops compiling if
// that changes.
const _: fn() = || {
    trait AmbiguousIfSend<A> {
        fn some_item() {}
    }
    impl<T: ?Sized> AmbiguousIfSend<()> for T {}
    struct IsSend;
    impl<T: ?Sized + Send> AmbiguousIfSend<IsSend> for T {}
    let _ = <mlua::Table as AmbiguousIfSend<_>>::some_item;
    let _ = <mlua::Value as AmbiguousIfSend<_>>::some_item;
    let _ = <mlua::Function as AmbiguousIfSend<_>>::some_item;
};

fn refuse_if(disabled: &Option<Rc<str>>) -> mlua::Result<()> {
    match disabled {
        Some(message) => Err(mlua::Error::RuntimeError(message.to_string())),
        None => Ok(()),
    }
}

#[cfg(test)]
#[path = "namespace_tests.rs"]
mod tests;
