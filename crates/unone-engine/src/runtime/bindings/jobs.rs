//! `api.jobs`: pure Luau work the host runs off the simulation thread, whose
//! results arrive on later ticks.
use super::namespace::{Arg, Bytes, Namespace, SimMut, Whole};
use super::super::jobs::{MAX_BYTES, ScheduleOptions};
use super::{Lua, Table};
use mlua::{Function, Value};
use std::rc::Rc;

pub(super) fn jobs(ns: &Namespace<'_, Whole>) -> mlua::Result<()> {
    ns.change("register", |sim, (id, source): (String, String)| {
        sim.jobs_mut().register(id, source).map_err(mlua::Error::RuntimeError)
    })?;
    ns.change("submit", |sim, (operation, Input(input)): (String, Input)| {
        sim.jobs_mut().submit(operation, input).map_err(mlua::Error::RuntimeError)
    })?;
    ns.change("take", |sim, id: String| sim.jobs_mut().take(id).map(Bytes).map_err(mlua::Error::RuntimeError))?;
    ns.change("cancel", |sim, id: String| sim.jobs_mut().cancel(id).map_err(mlua::Error::RuntimeError))?;
    ns.change("reset", |sim, (): ()| sim.jobs_mut().reset().map_err(mlua::Error::RuntimeError))?;
    // Raw: it keeps its two Luau callbacks in the VM's registry, which needs
    // the VM.
    ns.raw_change("schedule", schedule)
}

/// A job's input buffer, refused when too large before it is copied out of
/// the VM.
struct Input(Vec<u8>);

impl Arg for Input {
    type Raw = mlua::Buffer;
    fn decode(input: mlua::Buffer) -> mlua::Result<Self> {
        if input.len() > MAX_BYTES {
            return Err(mlua::Error::RuntimeError("JOB_INPUT_TOO_LARGE".into()));
        }
        Ok(Input(input.to_vec()))
    }
}

fn schedule(lua: &Lua, sim: &mut SimMut<'_>, (operation, options, prepare, apply): (String, Table, Function, Function)) -> mlua::Result<String> {
    let options = schedule_options(lua, &options)?;
    sim.jobs_mut()
        .schedule(operation, options, Rc::new(lua.create_registry_value(prepare)?), Rc::new(lua.create_registry_value(apply)?))
        .map_err(mlua::Error::RuntimeError)
}

/// `every_ticks` (required) and `times`, each a whole number from 1 to 10^9;
/// any other key is refused first: a number key as Luau prints it, any other
/// key that is not a string by its type.
fn schedule_options(lua: &Lua, options: &Table) -> mlua::Result<ScheduleOptions> {
    for pair in options.clone().pairs::<Value, Value>() {
        let (key, _) = pair?;
        let name = match lua.coerce_string(key.clone())? {
            Some(name) => name.to_str()?.to_string(),
            None => format!("a {} key", key.type_name()),
        };
        if name != "every_ticks" && name != "times" {
            return Err(mlua::Error::RuntimeError(format!("JOB_SCHEDULE_UNKNOWN_FIELD: {name}")));
        }
    }
    let number = |key: &str, required: bool| -> mlua::Result<Option<u64>> {
        let value = options.raw_get::<Value>(key)?;
        if value.is_nil() && !required {
            return Ok(None);
        }
        let n = match value {
            Value::Integer(n) => n as f64,
            Value::Number(n) => n,
            _ => f64::NAN,
        };
        if !n.is_finite() || !(1. ..=1_000_000_000.).contains(&n) || n.fract() != 0. {
            return Err(mlua::Error::RuntimeError(format!("JOB_SCHEDULE_OPTIONS_INVALID: {key}")));
        }
        Ok(Some(n as u64))
    };
    Ok(ScheduleOptions { every_ticks: number("every_ticks", true)?.unwrap(), times: number("times", false)? })
}
