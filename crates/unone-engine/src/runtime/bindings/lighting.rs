//! `api.lighting`: read or replace the scene lighting (ADR 0054,
//! docs/lighting.md). Lighting is engine state, so replays and every host
//! light the scene the same way.
use super::Value;
use super::namespace::{Arg, Namespace, Ungated};
use crate::lua::value::ObservationJson;

pub(super) fn lighting(ns: &Namespace<'_, Ungated>) -> mlua::Result<()> {
    ns.change("set", |sim, Lighting(lighting): Lighting| {
        sim.world_mut().lighting = lighting;
        Ok(())
    })?;
    ns.read("get", |sim, (): ()| match &sim.world().lighting {
        None => Ok(None),
        Some(lighting) => Ok(Some(ObservationJson(serde_json::to_value(lighting).map_err(mlua::Error::external)?))),
    })
}

/// The lighting `set` takes, checked; nil removes it.
struct Lighting(Option<crate::Lighting>);

impl Arg for Lighting {
    type Raw = Value;
    fn decode(value: Value) -> mlua::Result<Self> {
        let invalid = |error: String| mlua::Error::RuntimeError(format!("LIGHTING_INVALID: {error}"));
        let lighting = match value {
            Value::Nil => None,
            value => {
                let json = crate::lua::value::lua_value_to_json(value).map_err(invalid)?;
                let lighting: crate::Lighting = serde_json::from_value(json).map_err(|error| invalid(error.to_string()))?;
                lighting.validate().map_err(invalid)?;
                Some(lighting)
            }
        };
        Ok(Lighting(lighting))
    }
}
