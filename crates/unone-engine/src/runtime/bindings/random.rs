//! `api.random`: the game's deterministic generator, part of replay state.
use super::namespace::{Namespace, Whole};

pub(super) fn random(ns: &Namespace<'_, Whole>) -> mlua::Result<()> {
    ns.change("nextFloat", |sim, (): ()| Ok(sim.random_mut()?.next_float()))?;
    ns.change("nextInt", |sim, (min, max): (i64, i64)| {
        sim.random_mut()?.next_int(min, max).map_err(|error| mlua::Error::RuntimeError(format!("RANDOM_RANGE_INVALID: {error}")))
    })
}
