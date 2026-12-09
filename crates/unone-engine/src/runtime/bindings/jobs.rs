//! `api.jobs`: pure Luau work the host runs off the simulation thread, whose
//! results arrive on later ticks.
use super::namespace::{Arg, Bytes, Namespace, RawKind, SimMut, Whole};
use super::super::jobs::{MAX_BYTES, ScheduleOptions};
use super::{Lua, Table};
use mlua::{Function, Value};
use std::rc::Rc;

pub(super) fn jobs(ns: &Namespace<'_, Whole>) -> mlua::Result<()> {
    // None of these has ever refused inside a UI view.
    ns.change_allowed_in_view("register", |sim, (id, source): (String, String)| {
        sim.jobs_mut().register(id, source).map_err(mlua::Error::RuntimeError)
    })?;
    ns.change_allowed_in_view("submit", |sim, (operation, Input(input)): (String, Input)| {
        sim.jobs_mut().submit(operation, input).map_err(mlua::Error::RuntimeError)
    })?;
    ns.change_allowed_in_view("take", |sim, id: String| sim.jobs_mut().take(id).map(Bytes).map_err(mlua::Error::RuntimeError))?;
    ns.change_allowed_in_view("cancel", |sim, id: String| sim.jobs_mut().cancel(id).map_err(mlua::Error::RuntimeError))?;
    ns.change_allowed_in_view("reset", |sim, (): ()| sim.jobs_mut().reset().map_err(mlua::Error::RuntimeError))?;
    // Raw, and allowed in a UI view as it always was: it keeps its two Luau
    // callbacks in the VM's registry, which needs the VM.
    ns.raw("schedule", RawKind::ChangeAllowedInView, schedule)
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
    let options = schedule_options(&options)?;
    sim.jobs_mut()
        .schedule(operation, options, Rc::new(lua.create_registry_value(prepare)?), Rc::new(lua.create_registry_value(apply)?))
        .map_err(mlua::Error::RuntimeError)
}

/// `every_ticks` (required) and `times`, each a whole number from 1 to 10^9;
/// any other key is refused first.
fn schedule_options(options: &Table) -> mlua::Result<ScheduleOptions> {
    for pair in options.clone().pairs::<String, Value>() {
        let (key, _) = pair?;
        if key != "every_ticks" && key != "times" {
            return Err(mlua::Error::RuntimeError(format!("JOB_SCHEDULE_UNKNOWN_FIELD: {key}")));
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
