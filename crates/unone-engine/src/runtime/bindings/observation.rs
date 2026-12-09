//! `api.observation`: named values a run publishes for hosts, tests and
//! replays.
use super::namespace::{Args, Decode, Namespace, RawKind, Ungated};
use super::value::observation_array;
use super::{Table, Value};

pub(super) fn observation(ns: &Namespace<'_, Ungated>) -> mlua::Result<()> {
    // Raw: it returns the caller's own table (a new one for nil), marked in
    // the VM's array registry, which needs the VM. The mark is VM state, not
    // a cell, and it may be made anywhere, as it always could.
    ns.raw("array", RawKind::Read, |lua, _, table: Option<Table>| observation_array(lua, table))?;
    // Not simulation state: whether the host wants this key this tick, a
    // thread-local flag that crate::observation_scope owns and the host sets.
    ns.read("wanted", |_, key: Option<String>| Ok(crate::observation_scope::wanted(key.as_deref())))?;
    ns.change("setArray", |sim, ArrayEntry(Entry { key, value }): ArrayEntry| {
        sim.observations_mut().set(key, value);
        Ok(())
    })?;
    ns.change("set", |sim, Entry { key, value }: Entry| {
        sim.observations_mut().set(key, value);
        Ok(())
    })
}

/// What `set` takes: a key, checked first, then any observation value, as
/// JSON.
struct Entry {
    key: String,
    value: serde_json::Value,
}

impl Args for Entry {
    type Raw = (String, Value);
    fn decode((key, value): (String, Value), cx: &Decode<'_>) -> mlua::Result<Self> {
        check_key(&key)?;
        let value = cx.observation_json(value).map_err(mlua::Error::RuntimeError)?;
        Ok(Entry { key, value })
    }
}

/// What `setArray` takes: a key, checked first, then a table (a new empty
/// one for nil) that is checked and marked as an array, as
/// `observation.array` does, before it is converted.
struct ArrayEntry(Entry);

impl Args for ArrayEntry {
    type Raw = (String, Option<Table>);
    fn decode((key, values): (String, Option<Table>), cx: &Decode<'_>) -> mlua::Result<Self> {
        check_key(&key)?;
        let values = cx.observation_array(values)?;
        let value = cx.observation_json(Value::Table(values)).map_err(mlua::Error::RuntimeError)?;
        Ok(ArrayEntry(Entry { key, value }))
    }
}

fn check_key(key: &str) -> mlua::Result<()> {
    if key.trim().is_empty() {
        return Err(mlua::Error::RuntimeError("observation key must not be empty".to_string()));
    }
    Ok(())
}
