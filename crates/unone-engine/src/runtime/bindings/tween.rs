//! `api.tween`: named timelines of numbers that the engine moves every fixed frame (docs/tween.md).
use super::namespace::{Arg, Fields, Namespace, Ungated};
use super::{Lua, Table, Value};
use crate::tween::{Ease, Goal, Key, Looped, MAX_TWEEN_KEYS, Spec, Track};
use mlua::IntoLua;
use std::collections::BTreeMap;

fn error(message: impl std::fmt::Display) -> mlua::Error {
    mlua::Error::RuntimeError(message.to_string())
}

fn invalid(message: impl std::fmt::Display) -> mlua::Error {
    error(format!("TWEEN_INVALID: {message}"))
}

fn a_number(value: &Value) -> Option<f64> {
    match value {
        #[allow(clippy::unnecessary_cast)] // A lua_Integer is i32 or i64.
        Value::Integer(number) => Some(*number as f64),
        Value::Number(number) => Some(*number),
        _ => None,
    }
}

/// A table with names for keys, each entry read by `read`, which is told the entry's place ("entities.door").
fn named<T>(table: Option<Table>, place: &str, read: impl Fn(Value, &str) -> mlua::Result<T>) -> mlua::Result<BTreeMap<String, T>> {
    let mut out = BTreeMap::new();
    let Some(table) = table else { return Ok(out) };
    for pair in table.pairs::<Value, Value>() {
        let (key, value) = pair?;
        let Value::String(name) = key else { return Err(invalid(format!("{place} is a table with names for keys"))) };
        let name = name.to_str()?.to_string();
        let value = read(value, &format!("{place}.{name}"))?;
        out.insert(name, value);
    }
    Ok(out)
}

/// `{{seconds, value, ease?}, ...}`.
fn track(value: Value, place: &str) -> mlua::Result<Track> {
    let shape = || invalid(format!("{place} is a list of keys: {{{{0, 1}}, {{0.3, 2, \"ease_out\"}}}}"));
    let Value::Table(list) = value else { return Err(shape()) };
    let count = list.raw_len();
    if count == 0 || count > MAX_TWEEN_KEYS {
        return Err(invalid(format!("{place} takes 1 to {MAX_TWEEN_KEYS} keys, not {count}")));
    }
    let mut keys = Vec::with_capacity(count);
    for index in 1..=count {
        let Value::Table(key) = list.raw_get::<Value>(index)? else { return Err(shape()) };
        let (Some(at), Some(value)) = (a_number(&key.raw_get(1)?), a_number(&key.raw_get(2)?)) else { return Err(shape()) };
        let ease = match key.raw_get::<Value>(3)? {
            Value::Nil => Ease::Linear,
            Value::String(name) => Ease::named(&name.to_str()?, &format!("{place} key {index}")).map_err(error)?,
            _ => return Err(shape()),
        };
        keys.push(Key { at, value, ease });
    }
    Ok(Track { keys })
}

fn tracks(value: Value, place: &str) -> mlua::Result<BTreeMap<String, Track>> {
    match value {
        Value::Table(table) => named(Some(table), place, track),
        _ => Err(invalid(format!("{place} is a table of tracks: {{x = {{{{0, 1}}, {{0.3, 2}}}}}}"))),
    }
}

fn number(value: Value, place: &str) -> mlua::Result<f64> {
    a_number(&value).ok_or_else(|| invalid(format!("{place} is a number")))
}

/// What `play` takes.
struct Timeline(Spec);

impl Arg for Timeline {
    type Raw = Table;
    fn decode(table: Table) -> mlua::Result<Self> {
        let fields = Fields::checked(table, &["clock", "loop", "delay", "hold", "values", "entities", "uniforms", "marks"], "tween.play")?;
        let clock = fields.get::<Option<String>>("clock")?.unwrap_or_default();
        let looped = match fields.get::<Option<String>>("loop")?.as_deref() {
            None => None,
            Some("repeat") => Some(Looped::Repeat),
            Some("mirror") => Some(Looped::Mirror),
            Some(other) => return Err(invalid(format!("loop is \"repeat\" or \"mirror\", not \"{other}\""))),
        };
        Ok(Timeline(Spec {
            clock,
            looped,
            delay: fields.get::<Option<f64>>("delay")?.unwrap_or(0.0),
            forget: !fields.get::<Option<bool>>("hold")?.unwrap_or(true),
            values: named(fields.get("values")?, "values", track)?,
            entities: named(fields.get("entities")?, "entities", tracks)?,
            uniforms: named(fields.get("uniforms")?, "uniforms", tracks)?,
            marks: named(fields.get("marks")?, "marks", number)?,
        }))
    }
}

/// The numbers `to` takes an entity to.
struct Reach(BTreeMap<String, f64>);

impl Arg for Reach {
    type Raw = Table;
    fn decode(table: Table) -> mlua::Result<Self> {
        named(Some(table), "to", number).map(Reach)
    }
}

/// How `to` goes there.
#[derive(Default)]
struct How(Goal);

impl Arg for How {
    type Raw = Table;
    fn decode(table: Table) -> mlua::Result<Self> {
        let fields = Fields::checked(table, &["ease", "delay", "clock", "name"], "tween.to")?;
        let ease = match fields.get::<Option<String>>("ease")? {
            Some(name) => Ease::named(&name, "ease").map_err(error)?,
            None => Ease::Out,
        };
        Ok(How(Goal {
            ease,
            delay: fields.get::<Option<f64>>("delay")?.unwrap_or(0.0),
            clock: fields.get::<Option<String>>("clock")?.unwrap_or_default(),
            name: fields.get::<Option<String>>("name")?.unwrap_or_default(),
            ..Goal::default()
        }))
    }
}

/// What `clock` takes: `{rate?, time?}`.
struct ClockChange(Option<f64>, Option<f64>);

impl Arg for ClockChange {
    type Raw = Table;
    fn decode(table: Table) -> mlua::Result<Self> {
        let fields = Fields::checked(table, &["rate", "time"], "tween.clock")?;
        Ok(ClockChange(fields.get("rate")?, fields.get("time")?))
    }
}

/// Numbers by name.
struct Numbers(Vec<(String, f64)>);

impl IntoLua for Numbers {
    fn into_lua(self, lua: &Lua) -> mlua::Result<Value> {
        lua.create_table_from(self.0).map(Value::Table)
    }
}

struct Report(serde_json::Value);

impl IntoLua for Report {
    fn into_lua(self, lua: &Lua) -> mlua::Result<Value> {
        crate::lua::value::json_to_lua(lua, self.0)
    }
}

pub(super) fn tween(ns: &Namespace<'_, Ungated>) -> mlua::Result<()> {
    ns.change("play", |sim, (name, Timeline(spec)): (String, Timeline)| sim.world_mut().play_tween(&name, spec).map_err(error))?;
    ns.change("to", |sim, (entity, Reach(channels), seconds, how): (String, Reach, f64, Option<How>)| {
        let How(goal) = how.unwrap_or_else(|| How(Goal { ease: Ease::Out, ..Goal::default() }));
        sim.world_mut().tween_to(&entity, Goal { channels, seconds, ..goal }).map_err(error)
    })?;
    ns.change("stop", |sim, name: String| Ok(sim.world_mut().tweens.stop(&name)))?;
    ns.change("finish", |sim, name: String| sim.world_mut().finish_tween(&name).map_err(error))?;
    ns.change("seek", |sim, (name, seconds): (String, f64)| sim.world_mut().seek_tween(&name, Some(seconds)).map_err(error))?;
    ns.change("clock", |sim, (name, ClockChange(rate, time)): (String, ClockChange)| {
        sim.world_mut().set_tween_clock(&name, rate, time).map_err(error)
    })?;
    ns.read("value", |sim, (name, value, fallback): (String, String, Option<f64>)| {
        sim.world().tweens.value(&name, &value, fallback).map_err(error)
    })?;
    ns.read("values", |sim, name: String| Ok(sim.world().tweens.values(&name).map(Numbers)))?;
    ns.read("time", |sim, name: String| Ok(sim.world().tweens.time(&name)))?;
    ns.read("isPlaying", |sim, name: String| Ok(sim.world().tweens.is_playing(&name)))?;
    ns.read("passed", |sim, (name, mark): (String, String)| sim.world().tweens.passed(&name, &mark).map_err(error))?;
    ns.read("list", |sim, (): ()| Ok(Report(sim.world().tweens.list())))?;
    ns.read("stats", |sim, (): ()| Ok(Report(sim.world().tweens.stats())))
}
