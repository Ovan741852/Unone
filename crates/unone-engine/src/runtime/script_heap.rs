//! The scripts' memory: what it holds, and collecting its garbage while no script runs
//! (docs/decisions/0063-garbage-is-collected-between-ticks.md).
use std::cell::Cell;

use mlua::{Lua, ffi};

/// The heap of the main Luau VM.
pub struct ScriptHeap {
    lua: Lua,
    /// The most it grew by in one of the latest ticks.
    growth: Cell<usize>,
}

impl ScriptHeap {
    pub(super) fn of(lua: &Lua) -> Self {
        Self { lua: lua.clone(), growth: Cell::new(0) }
    }

    /// What it holds right now, garbage not yet collected included. Reading it never collects, so a host may read it
    /// every frame.
    pub fn bytes(&self) -> usize {
        self.lua.used_memory()
    }

    /// Does a small part of the garbage collection that is under way, or that the next tick would begin: for a host with
    /// nothing else to ask of the game until then. False when there is none to do. What is not done here, the ticks do as
    /// they make garbage.
    pub fn collect_a_little(&self) -> bool {
        /// `LUA_GCDUE` of the vendored Luau (vendor/luau0-src/UNONE.md); mlua does not know it.
        const DUE: i32 = 10;
        /// Some ten microseconds of a fast processor.
        const PART_KB: i32 = 16;
        // An odd tick that made a lot (a load) does not begin one collection after another.
        let soon = self.growth.get().min(self.bytes() / 16);
        let mut due = 0;
        // SAFETY: exec_raw provides a live state, and asking changes nothing.
        let asked = unsafe { self.lua.exec_raw::<()>((), |state| due = ffi::lua_gc(state, DUE, (soon >> 10) as i32)) };
        asked.is_ok() && due == 1 && self.lua.gc_step_kbytes(PART_KB).is_ok()
    }

    /// Every object it holds, as JSON, after its garbage was collected (scripts/heap-dump.mjs reads it). None when the
    /// system has no room for it. It takes seconds for a large heap: for tools only.
    pub fn dump(&self) -> Option<String> {
        self.lua.gc_collect().ok()?;
        Some(self.lua.heap_dump().ok()?.to_json().to_owned())
    }

    /// Runs what the scripts do in a tick and keeps how much the heap grew by.
    pub(super) fn in_tick<T>(&self, scripts: impl FnOnce() -> T) -> T {
        let before = self.bytes();
        let done = scripts();
        let grew = self.bytes().saturating_sub(before);
        self.growth.set(grew.max(self.growth.get() / 64 * 63));
        done
    }
}
