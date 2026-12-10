//! Repeating jobs: each tick a schedule's prepare callback makes the next
//! input and its apply callback receives the previous output.
use super::*;

#[derive(Clone)]
pub(super) struct Schedule {
    pub(super) operation: String,
    pub(super) every: u64,
    pub(super) remaining: Option<u64>,
    pub(super) next_tick: u64,
    pub(super) occurrence: u64,
    pub(super) pending: Option<String>,
    pub(super) prepare: std::rc::Rc<mlua::RegistryKey>,
    pub(super) apply: std::rc::Rc<mlua::RegistryKey>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::runtime) struct ScheduleOptions {
    pub every_ticks: u64,
    pub times: Option<u64>,
}

/// Call callbacks without retaining a RefCell borrow: callbacks may cancel/reset jobs.
pub(in crate::runtime) fn pump_schedules(
    lua: &mlua::Lua,
    jobs: &std::rc::Rc<std::cell::RefCell<Jobs>>,
    api: &mlua::Table,
) -> mlua::Result<()> {
    let ids: Vec<_> = jobs.borrow().schedules.keys().cloned().collect();
    for id in ids {
        let Some(schedule) = jobs.borrow().schedules.get(&id).cloned() else {
            continue;
        };
        if let Some(pending) = schedule.pending {
            let output = jobs
                .borrow_mut()
                .take(pending)
                .map_err(mlua::Error::RuntimeError)?;
            if let Some(s) = jobs.borrow_mut().schedules.get_mut(&id) {
                s.pending = None;
            }
            lua.registry_value::<Function>(&schedule.apply)?
                .call::<()>((api.clone(), lua.create_buffer(output)?, schedule.occurrence))?;
        }
        let Some(schedule) = jobs.borrow().schedules.get(&id).cloned() else {
            continue;
        };
        if schedule.remaining == Some(0) {
            jobs.borrow_mut().schedules.remove(&id);
            continue;
        }
        let tick = jobs.borrow().frame + 1;
        if tick < schedule.next_tick {
            continue;
        }
        let input: Buffer = lua
            .registry_value::<Function>(&schedule.prepare)?
            .call((api.clone(), schedule.occurrence + 1))?;
        if !jobs.borrow().schedules.contains_key(&id) {
            continue;
        }
        if input.len() > MAX_BYTES {
            return Err(mlua::Error::RuntimeError(err("JOB_INPUT_TOO_LARGE")));
        }
        let handle = jobs
            .borrow_mut()
            .submit(schedule.operation, input.to_vec())
            .map_err(mlua::Error::RuntimeError)?;
        let mut state = jobs.borrow_mut();
        let schedule = state.schedules.get_mut(&id).unwrap();
        schedule.pending = Some(handle);
        schedule.occurrence += 1;
        schedule.next_tick = tick
            .checked_add(schedule.every)
            .ok_or_else(|| mlua::Error::RuntimeError(err("JOB_SCHEDULE_EXHAUSTED")))?;
        if let Some(n) = &mut schedule.remaining {
            *n -= 1;
        }
    }
    Ok(())
}
