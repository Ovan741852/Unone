//! `api.save`: the one save payload a game keeps between runs.
use super::Value;
use super::namespace::{Args, Decode, Namespace, Whole};
use crate::lua::value::Json;

pub(super) fn save(ns: &Namespace<'_, Whole>) -> mlua::Result<()> {
    ns.change("set", |sim, Payload(value): Payload| {
        sim.save_payload_mut().replace(Some(value));
        Ok(())
    })?;
    ns.read("get", |sim, (): ()| Ok(sim.save_payload().owned().map(Json)))
}

/// A save payload as portable JSON.
struct Payload(serde_json::Value);

impl Args for Payload {
    type Raw = Value;
    fn decode(value: Value, cx: &Decode<'_>) -> mlua::Result<Self> {
        cx.portable_json(value).map(Payload).map_err(mlua::Error::RuntimeError)
    }
}
