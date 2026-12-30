//! `api.fx`: timed effects. A piece is emitted once and drawn from its age; the game writes again only to move it,
//! finish it or change its clock (docs/timed-fx.md).
use super::namespace::{Arg, Fields, Namespace, Ungated, Xyz};
use super::{Lua, Table, Value};
use crate::fx::{FxInputs, FxSample};
use mlua::IntoLua;

fn error(message: impl std::fmt::Display) -> mlua::Error {
    mlua::Error::RuntimeError(message.to_string())
}

/// `{[name] = number | Vec3}`.
fn params(table: Option<Table>, api: &str) -> mlua::Result<Vec<(String, Vec<f64>)>> {
    let Some(table) = table else { return Ok(Vec::new()) };
    let mut out = Vec::new();
    for pair in table.pairs::<Value, Value>() {
        let (key, value) = pair?;
        let Value::String(name) = key else {
            return Err(error(format!("FX_INVALID: {api} params are named: {{radius = 2, target = {{x=..., y=..., z=...}}}}")));
        };
        let name = name.to_str()?.to_string();
        let values = match value {
            Value::Integer(n) => vec![n as f64],
            Value::Number(n) => vec![n],
            Value::Table(vector) => {
                let Xyz(v) =
                    Xyz::decode(vector).map_err(|_| error(format!("FX_INVALID: {api} params.{name} is a number or {{x, y, z}}")))?;
                vec![v.x, v.y, v.z]
            }
            _ => return Err(error(format!("FX_INVALID: {api} params.{name} is a number or {{x, y, z}}"))),
        };
        out.push((name, values));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

/// What `emit` takes: `{at, facing?, params?, seed?}`.
struct Emit(FxInputs);

impl Arg for Emit {
    type Raw = Table;
    fn decode(table: Table) -> mlua::Result<Self> {
        let fields = Fields::checked(table, &["at", "facing", "params", "seed"], "fx.emit")?;
        let Xyz(at) = Xyz::decode(fields.get::<Option<Table>>("at")?.ok_or_else(|| error("FX_INVALID: fx.emit needs at = {x, y, z}"))?)?;
        let facing = fields.get::<Option<f64>>("facing")?;
        let params = params(fields.get::<Option<Table>>("params")?, "fx.emit")?;
        let seed = match fields.get::<Option<f64>>("seed")? {
            None => None,
            Some(seed) if seed.is_finite() && seed >= 0.0 && seed.fract() == 0.0 => Some(seed as u64),
            Some(_) => return Err(error("FX_INVALID: seed is a whole number of 0 or more")),
        };
        Ok(Emit(FxInputs { at: Some(at), facing, params, seed }))
    }
}

/// What `update` takes: `{at?, facing?, params?}`.
struct Update(FxInputs);

impl Arg for Update {
    type Raw = Table;
    fn decode(table: Table) -> mlua::Result<Self> {
        let fields = Fields::checked(table, &["at", "facing", "params"], "fx.update")?;
        let at = fields.get::<Option<Table>>("at")?.map(Xyz::decode).transpose()?.map(|Xyz(v)| v);
        let facing = fields.get::<Option<f64>>("facing")?;
        let params = params(fields.get::<Option<Table>>("params")?, "fx.update")?;
        Ok(Update(FxInputs { at, facing, params, seed: None }))
    }
}

/// What `clock` takes: `{rate?, time?}`.
struct ClockChange(Option<f64>, Option<f64>);

impl Arg for ClockChange {
    type Raw = Table;
    fn decode(table: Table) -> mlua::Result<Self> {
        let fields = Fields::checked(table, &["rate", "time"], "fx.clock")?;
        Ok(ClockChange(fields.get("rate")?, fields.get("time")?))
    }
}

/// A list of emits.
struct Emits(Vec<FxInputs>);

impl Arg for Emits {
    type Raw = Table;
    fn decode(table: Table) -> mlua::Result<Self> {
        let count = table.raw_len();
        if count > 4096 {
            return Err(error("FX_INVALID: fx.emitMany takes at most 4096 emits a call"));
        }
        let mut out = Vec::with_capacity(count);
        for index in 1..=count {
            let item: Table = table.raw_get(index).map_err(|_| error(format!("FX_INVALID: fx.emitMany item {index} is not a table")))?;
            out.push(Emit::decode(item)?.0);
        }
        Ok(Emits(out))
    }
}

struct Sample(FxSample);

impl IntoLua for Sample {
    fn into_lua(self, lua: &Lua) -> mlua::Result<Value> {
        let sample = self.0;
        let table = lua.create_table()?;
        table.set("age", sample.age)?;
        table.set("ended_at", sample.ended_at)?;
        table.set("fade", sample.fade)?;
        let parts = lua.create_table()?;
        for (name, (point, channels, stations)) in sample.parts {
            let part = lua.create_table()?;
            part.set("point", Xyz(point))?;
            if let Some(stations) = stations {
                let list = lua.create_table()?;
                for (i, station) in stations.into_iter().enumerate() {
                    list.set(i + 1, Xyz(station))?;
                }
                part.set("stations", list)?;
            }
            for (channel, value) in channels {
                part.set(channel, value)?;
            }
            parts.set(name, part)?;
        }
        table.set("parts", parts)?;
        Ok(Value::Table(table))
    }
}

struct Stats(serde_json::Value);

impl IntoLua for Stats {
    fn into_lua(self, lua: &Lua) -> mlua::Result<Value> {
        crate::lua::value::json_to_lua(lua, self.0)
    }
}

pub(super) fn fx(ns: &Namespace<'_, Ungated>) -> mlua::Result<()> {
    ns.change("emit", |sim, (kind, Emit(inputs)): (String, Emit)| sim.world_mut().fx.emit(&kind, &inputs).map_err(error))?;
    ns.change("emitMany", |sim, (kind, Emits(list)): (String, Emits)| {
        let mut world = sim.world_mut();
        for inputs in &list {
            world.fx.emit(&kind, inputs).map_err(error)?;
        }
        Ok(())
    })?;
    ns.change("update", |sim, (id, Update(inputs)): (String, Update)| sim.world_mut().fx.update(&id, &inputs).map_err(error))?;
    ns.change("finish", |sim, id: String| Ok(sim.world_mut().fx.finish(&id)))?;
    ns.change("stop", |sim, id: String| Ok(sim.world_mut().fx.stop(&id)))?;
    ns.change("clock", |sim, (name, ClockChange(rate, time)): (String, ClockChange)| {
        sim.world_mut().fx.set_clock(&name, rate, time).map_err(error)
    })?;
    ns.read("time", |sim, name: String| sim.world().fx.time(&name).map_err(error))?;
    ns.read("sample", |sim, (id, age): (String, Option<f64>)| Ok(sim.world().fx.sample(&id, age).map_err(error)?.map(Sample)))?;
    ns.read("stats", |sim, (): ()| Ok(Stats(sim.world().fx.stats())))
}
