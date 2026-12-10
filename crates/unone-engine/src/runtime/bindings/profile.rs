//! `api.profile`: named spans and counters for finding where a game's own time
//! goes, and marks for the milestones the game defines ("city interactive").
//! Measurements stay with the host (`game perf`, `run --json`, session `perf`,
//! the Web player's `unonePlayerPerformance`); nothing is returned to the game,
//! so profiling cannot change a run, its observations or its replay. Works in
//! every build, so instrumented code ships unchanged.
//!
//! Every function here is a note: it writes only the script profile, a Host
//! cell, and may run anywhere.
use super::Lua;
use super::namespace::{Host, Namespace, Ungated};
use mlua::{Function, MultiValue};
use std::time::Instant;

fn valid_name(name: &str) -> mlua::Result<()> {
    if (1..=64).contains(&name.len()) && name.chars().all(|c| !c.is_control()) {
        return Ok(());
    }
    Err(mlua::Error::RuntimeError(format!("PROFILE_NAME_INVALID: '{name}' must be 1-64 printable characters")))
}

pub(super) fn profile(ns: &Namespace<'_, Ungated>) -> mlua::Result<()> {
    // Raw: it calls the game's `work` and returns its results.
    ns.raw_note("span", span)?;
    ns.note("count", |host, (name, amount): (String, Option<f64>)| {
        valid_name(&name)?;
        let amount = amount.unwrap_or(1.0);
        if !amount.is_finite() {
            return Err(mlua::Error::RuntimeError(format!("PROFILE_COUNT_INVALID: '{name}' must be counted by a finite number")));
        }
        host.script_profile_mut().count(&name, amount);
        Ok(())
    })?;
    ns.note("mark", |host, name: String| {
        valid_name(&name)?;
        host.script_profile_mut().mark(&name);
        Ok(())
    })
}

/// Time `work` and the heap it grows; no profile borrow is held while it runs.
fn span(lua: &Lua, host: &Host<'_>, (name, work): (String, Function)) -> mlua::Result<MultiValue> {
    valid_name(&name)?;
    let heap = lua.used_memory();
    host.script_profile_mut().enter(&name);
    let started = Instant::now();
    let result = work.call::<MultiValue>(());
    let elapsed = started.elapsed();
    host.script_profile_mut().span(&name, elapsed, lua.used_memory().saturating_sub(heap));
    result
}
