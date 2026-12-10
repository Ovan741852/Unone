//! How Luau arguments become the Rust values a binding takes, how what it
//! returns goes back to Luau, and how argument errors name their function.
use crate::world::{Vec2, Vec3};
use mlua::{FromLua, FromLuaMulti, IntoLua, IntoLuaMulti, Lua, MultiValue, Table, Value};

/// One argument as the binding wants it, decoded from what mlua converted.
///
/// `Send` keeps Luau handles out: `Table`, `Function` and `Value` are not
/// `Send`, so no `Arg` can carry one into the binding. Types that read a table
/// take `Raw = Table` and must not implement `FromLua`, or field errors would
/// be reported as argument errors. A table's keys are checked first: an
/// option table reads its keys with [`Fields::checked`], and [`Xy`], [`Xyz`]
/// and the entity transforms refuse any key they do not read; fields are read
/// with [`field`] (or `Fields::get`), so a value that does not convert names
/// the field.
pub(in crate::runtime::bindings) trait Arg: Sized + Send + 'static {
    type Raw: FromLua + 'static;
    fn decode(raw: Self::Raw) -> mlua::Result<Self>;
}

/// All of a function's arguments: `()`, one [`Arg`], or a tuple of up to
/// five decoded left to right. `()` refuses any argument. Write one by hand
/// when the checks must run in an order a tuple cannot give (see
/// `particle.play_batch`), or to use the [`Decode`] context, which only a
/// hand-written `Args` receives.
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
plain_args!(String, bool, f64, f32);

/// An integer argument or field: a whole number in the range of `T`, or a
/// string Luau reads as one. mlua would truncate 30.5 to 30; this refuses it,
/// and a number out of range, naming the value.
pub(in crate::runtime::bindings) struct Integer<T>(pub(in crate::runtime::bindings) T);

macro_rules! integer_args {
    ($($kind:ty),*) => {$(
        impl FromLua for Integer<$kind> {
            fn from_lua(value: Value, lua: &Lua) -> mlua::Result<Self> {
                let number = whole_number(value, lua)?;
                // MAX + 1 is exact in binary64 where MAX itself rounds up.
                if number < <$kind>::MIN as f64 || number >= <$kind>::MAX as f64 + 1.0 {
                    return Err(invalid(format!("expected an integer from {} to {}, got {}", <$kind>::MIN, <$kind>::MAX, shown(number))));
                }
                Ok(Integer(number as $kind))
            }
        }

        impl Arg for $kind {
            type Raw = Integer<$kind>;
            fn decode(Integer(raw): Integer<$kind>) -> mlua::Result<$kind> {
                Ok(raw)
            }
        }
    )*};
}
integer_args!(i64, i32, u64, u32, u16, u8, usize);

/// A finite whole number, from a number or a string Luau reads as one.
fn whole_number(value: Value, lua: &Lua) -> mlua::Result<f64> {
    let number = match &value {
        // Whole numbers arrive as integers; a lua_Integer is i32 or i64.
        #[allow(clippy::unnecessary_cast)]
        Value::Integer(number) => return Ok(*number as f64),
        Value::Number(number) => Some(*number),
        Value::String(_) => lua.coerce_number(value.clone())?,
        _ => None,
    };
    match number {
        Some(number) if number.is_finite() && number.fract() == 0.0 => Ok(number),
        Some(number) => Err(invalid(format!("expected an integer, got {}", shown(number)))),
        None => Err(invalid(format!("expected an integer, got {}", type_name(&value)))),
    }
}

/// A number as an error shows it: whole numbers without a fraction.
fn shown(number: f64) -> String {
    if number.fract() == 0.0 && number.abs() < 1e16 {
        (number as i64).to_string()
    } else if number.is_finite() && number.abs() >= 1e16 {
        format!("{number:e}")
    } else {
        number.to_string()
    }
}

impl<T: Arg> Arg for Option<T> {
    type Raw = Option<T::Raw>;
    fn decode(raw: Self::Raw) -> mlua::Result<Self> {
        raw.map(T::decode).transpose()
    }
}

impl Args for () {
    type Raw = MultiValue;
    fn decode(arguments: MultiValue, _: &Decode<'_>) -> mlua::Result<()> {
        if !arguments.is_empty() {
            return Err(mlua::Error::external(Unnamed::Extra(arguments.len())));
        }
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

/// An argument error that does not know its function yet. Decoding raises
/// it; the namespace names the function (`api.camera.setZoom`) when it
/// reports it, in [`named`].
#[derive(Debug)]
enum Unnamed {
    /// The value itself is wrong: "expected an integer, got 1.5". In an
    /// argument, mlua wraps it with the argument's position.
    Value(String),
    /// Field `name` holds a value that is not what it must be.
    Field(&'static str, String),
    /// A table holds a key it may not: `found` ("'z'" or "a number key"),
    /// in the table of field `within` or in the argument itself.
    UnknownKey { within: Option<&'static str>, found: String, allowed: &'static [&'static str] },
    /// A function that takes nothing was given this many arguments.
    Extra(usize),
}

impl std::fmt::Display for Unnamed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Unnamed::Value(detail) => f.write_str(detail),
            Unnamed::Field(name, detail) => write!(f, "field '{name}': {detail}"),
            Unnamed::UnknownKey { found, .. } => write!(f, "unknown key {found}"),
            Unnamed::Extra(count) => write!(f, "takes no arguments, got {count}"),
        }
    }
}

impl std::error::Error for Unnamed {}

fn invalid(detail: String) -> mlua::Error {
    mlua::Error::external(Unnamed::Value(detail))
}

/// What `error` says about a value, without the function: "expected a
/// number, got nil" for a value mlua could not convert.
fn describe(error: &mlua::Error) -> String {
    match error {
        mlua::Error::FromLuaConversionError { from, to, .. } => {
            let expected = match to.as_str() {
                "f64" | "f32" => "a number",
                "String" | "string" => "a string",
                "table" => "a table",
                "function" => "a function",
                "buffer" => "a buffer",
                "userdata" => "userdata",
                other => other,
            };
            // mlua names whole numbers "integer"; Luau has only numbers.
            let from = if *from == "integer" { "number" } else { from };
            format!("expected {expected}, got {from}")
        }
        other => other.to_string(),
    }
}

/// A Luau value's type as Luau names it.
fn type_name(value: &Value) -> &'static str {
    match value {
        Value::Integer(_) => "number",
        other => other.type_name(),
    }
}

/// The error a call's argument conversion raised, naming the function
/// (`label` is its path from `api`) and the argument.
pub(super) fn argument_error(label: &str, error: mlua::Error) -> mlua::Error {
    match error {
        mlua::Error::BadArgument { pos, cause, .. } => {
            let detail = match cause.downcast_ref::<Unnamed>() {
                Some(unnamed) => unnamed.to_string(),
                None => describe(&cause),
            };
            mlua::Error::RuntimeError(format!("api.{label}: argument {pos}: {detail}"))
        }
        other => named(label, other),
    }
}

/// `error` with its function named, when decoding raised it without one;
/// any other error is returned as it is.
pub(super) fn named(label: &str, error: mlua::Error) -> mlua::Error {
    let message = match error.downcast_ref::<Unnamed>() {
        None => return error,
        Some(Unnamed::UnknownKey { within, found, allowed }) => format!(
            "OPTION_UNKNOWN_FIELD: api.{label}{} does not accept {found}; allowed fields: {}",
            within.map(|within| format!(" {within}")).unwrap_or_default(),
            allowed.join(", ")
        ),
        Some(unnamed) => format!("api.{label}: {unnamed}"),
    };
    mlua::Error::RuntimeError(message)
}

/// Field `key` of `table` as `T`. A value that does not convert is reported
/// as that field's error, naming the function.
pub(in crate::runtime::bindings) fn field<T: FromLua>(table: &Table, key: &'static str) -> mlua::Result<T> {
    table.get(key).map_err(|error| field_error(key, error))
}

/// A missing or wrong field the binding found itself, as [`field`] reports
/// one: "field 'z': expected a number, got nil".
#[cfg_attr(not(any(feature = "camera2d", feature = "camera3d")), allow(dead_code))] // Only camera.setTransform checks a field late.
pub(in crate::runtime::bindings) fn missing_field(key: &'static str, expected: &str) -> mlua::Error {
    mlua::Error::external(Unnamed::Field(key, format!("expected {expected}, got nil")))
}

fn field_error(key: &'static str, error: mlua::Error) -> mlua::Error {
    let detail = match (&error, error.downcast_ref::<Unnamed>()) {
        (_, Some(Unnamed::Value(detail))) => detail.clone(),
        (mlua::Error::FromLuaConversionError { .. }, _) => describe(&error),
        _ => return error,
    };
    mlua::Error::external(Unnamed::Field(key, detail))
}

/// Refuse a key of `table` outside `allowed`, naming the function.
pub(in crate::runtime::bindings) fn only_keys(table: &Table, allowed: &'static [&'static str]) -> mlua::Result<()> {
    match super::super::unknown_key(table, allowed)? {
        Some(found) => Err(mlua::Error::external(Unnamed::UnknownKey { within: None, found, allowed })),
        None => Ok(()),
    }
}

/// `result` of decoding the table in field `key`, its unknown keys said to
/// be in that table.
pub(in crate::runtime::bindings) fn within<T>(key: &'static str, result: mlua::Result<T>) -> mlua::Result<T> {
    result.map_err(|error| match error.downcast_ref::<Unnamed>() {
        Some(Unnamed::UnknownKey { within: None, found, allowed }) => {
            mlua::Error::external(Unnamed::UnknownKey { within: Some(key), found: found.clone(), allowed })
        }
        _ => error,
    })
}

/// An option table whose keys were checked against the list it declares.
///
/// `checked` rejects any other key first (`OPTION_UNKNOWN_FIELD`), and `get`
/// reads only declared keys, so the list and the reads cannot drift apart:
/// reading an undeclared key is a bug in the binding and panics in debug
/// builds. Read fields in the order the binding always has; the order decides
/// which error a table with several bad fields reports. A value that does not
/// convert names the field ([`field`]).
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
        field(&self.table, key)
    }
}

/// A point as `{x, y}`. As an argument it refuses any other key, then reads
/// x then y.
pub(in crate::runtime::bindings) struct Xy(pub(in crate::runtime::bindings) Vec2);

impl Arg for Xy {
    type Raw = Table;
    fn decode(table: Table) -> mlua::Result<Self> {
        only_keys(&table, &["x", "y"])?;
        Ok(Xy(Vec2 { x: field(&table, "x")?, y: field(&table, "y")? }))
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

/// A point as `{x, y, z}`. As an argument it refuses any other key, then
/// reads x, y then z.
pub(in crate::runtime::bindings) struct Xyz(pub(in crate::runtime::bindings) Vec3);

impl Arg for Xyz {
    type Raw = Table;
    fn decode(table: Table) -> mlua::Result<Self> {
        only_keys(&table, &["x", "y", "z"])?;
        Ok(Xyz(Vec3 { x: field(&table, "x")?, y: field(&table, "y")?, z: field(&table, "z")? }))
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
