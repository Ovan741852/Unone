//! How Luau arguments become the Rust values a binding takes, and how what it
//! returns goes back to Luau.
use crate::world::{Vec2, Vec3};
use mlua::{FromLua, FromLuaMulti, IntoLua, IntoLuaMulti, Lua, Table, Value};

/// One argument as the binding wants it, decoded from what mlua converted.
///
/// `Send` keeps Luau handles out: `Table`, `Function` and `Value` are not
/// `Send`, so no `Arg` can carry one into the binding. Types that read a table
/// take `Raw = Table` and must not implement `FromLua`, or field errors would
/// be reported as argument errors. A new option table reads its keys with
/// [`Fields::checked`], which rejects unknown keys; [`Xy`], [`Xyz`] and the
/// entity transforms read only the keys they need and ignore the rest, as
/// they always have, so do not copy them for a table whose keys must be
/// checked.
pub(in crate::runtime::bindings) trait Arg: Sized + Send + 'static {
    type Raw: FromLua + 'static;
    fn decode(raw: Self::Raw) -> mlua::Result<Self>;
}

/// All of a function's arguments: `()`, one [`Arg`], or a tuple of up to
/// five decoded left to right. `()` accepts and ignores any arguments, as it
/// always has. Write one by hand when the checks must run in an order a
/// tuple cannot give (see `particle.play_batch`), or to use the [`Decode`]
/// context, which only a hand-written `Args` receives.
pub(in crate::runtime::bindings) trait Args: Sized + Send + 'static {
    type Raw: FromLuaMulti + 'static;
    fn decode(raw: Self::Raw, cx: &Decode<'_>) -> mlua::Result<Self>;
}

/// What decoding may use besides its arguments: the VM's array registry,
/// which records the tables that are JSON arrays (`api.observation.array`,
/// and every array the engine hands to Luau). It is VM state, not a cell:
/// it survives rollback restores, as it always has. It gives no other access
/// to the VM.
pub(in crate::runtime::bindings) struct Decode<'l> {
    lua: &'l Lua,
}

impl<'l> Decode<'l> {
    pub(super) fn new(lua: &'l Lua) -> Self {
        Decode { lua }
    }

    /// An observation value as JSON, arrays as the registry marks them.
    pub(in crate::runtime::bindings) fn observation_json(&self, value: Value) -> Result<serde_json::Value, String> {
        super::super::value::observation_value_to_json(self.lua, value)
    }

    /// A save payload as JSON, arrays as the registry marks them.
    #[cfg(feature = "save")]
    pub(in crate::runtime::bindings) fn portable_json(&self, value: Value) -> Result<serde_json::Value, String> {
        super::super::value::portable_value_to_json(self.lua, value)
    }

    /// Check `table` (a new empty table for nil) is an observation array and
    /// mark it as one, as `api.observation.array` does.
    pub(in crate::runtime::bindings) fn observation_array(&self, table: Option<Table>) -> mlua::Result<Table> {
        super::super::value::observation_array(self.lua, table)
    }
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
    fn decode((): (), _: &Decode<'_>) -> mlua::Result<()> {
        Ok(())
    }
}

impl<T: Arg> Args for T {
    type Raw = T::Raw;
    fn decode(raw: T::Raw, _: &Decode<'_>) -> mlua::Result<T> {
        T::decode(raw)
    }
}

macro_rules! tuple_args {
    ($($name:ident),+) => {
        impl<$($name: Arg),+> Args for ($($name,)+) {
            type Raw = ($($name::Raw,)+);
            #[allow(non_snake_case)]
            fn decode(($($name,)+): Self::Raw, _: &Decode<'_>) -> mlua::Result<Self> {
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
pub(in crate::runtime::bindings) struct Fields {
    table: Table,
    declared: &'static [&'static str],
}

impl Fields {
    pub(in crate::runtime::bindings) fn checked(table: Table, declared: &'static [&'static str], context: &str) -> mlua::Result<Self> {
        super::super::reject_unknown_keys(&table, declared, context)?;
        Ok(Fields { table, declared })
    }

    pub(in crate::runtime::bindings) fn get<T: FromLua>(&self, key: &'static str) -> mlua::Result<T> {
        debug_assert!(self.declared.contains(&key), "'{key}' is read but not declared");
        self.table.get(key)
    }
}

/// A point as `{x, y}`. As an argument it reads x then y and ignores other
/// keys, as the bindings always have.
pub(in crate::runtime::bindings) struct Xy(pub(in crate::runtime::bindings) Vec2);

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
pub(in crate::runtime::bindings) struct Xyz(pub(in crate::runtime::bindings) Vec3);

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

/// Bytes a binding returns, as a new Luau buffer.
#[cfg_attr(not(feature = "jobs"), allow(dead_code))] // Only jobs.take returns bytes.
pub(in crate::runtime::bindings) struct Bytes(pub(in crate::runtime::bindings) Vec<u8>);

impl IntoLua for Bytes {
    fn into_lua(self, lua: &Lua) -> mlua::Result<Value> {
        lua.create_buffer(self.0).map(Value::Buffer)
    }
}

/// What a binding returns: anything mlua converts that holds no Luau value
/// (`Send`). Tables are built after the borrow, by a type implementing
/// `IntoLua`, such as [`Xy`].
pub(in crate::runtime::bindings) trait Out: IntoLuaMulti + Send + 'static {}
impl<T: IntoLuaMulti + Send + 'static> Out for T {}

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
