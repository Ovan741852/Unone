//! Loading the game script: the first load before any frame runs, and (with
//! dev-tools) hot reload, which evaluates a candidate in its own VM and adopts
//! it only when everything succeeded.

#[cfg(feature = "dev-tools")]
use std::{fs, rc::Rc, sync::Arc, time::SystemTime};

#[cfg(feature = "dev-tools")]
use mlua::{Function, Lua, Value};
#[cfg(not(feature = "dev-tools"))]
use std::rc::Rc;

#[cfg(feature = "dev-tools")]
use super::{
    ApiState, DeterministicRng, InputState, SaveState, Script, ScriptModuleSources, ScriptStamp, TraceEvent, build_api,
    determinism, host_time, script_digest, script_modules, script_watchdog, ui_viewport::UiViewportState,
};
use super::{
    EngineRuntime, ScriptModules, evaluate_script, install_require, script_diagnostic, script_entrypoint, state_hooks,
    timed_startup,
};
#[cfg(not(feature = "dev-tools"))]
use super::evaluate_chunk;
#[cfg(feature = "dev-tools")]
use crate::ui::UiTree;
use crate::{diagnostics::Diagnostic, performance::StartupPhase};

/// What a failed hot reload puts back: the live cells `onReload` may have
/// written through the candidate API.
#[cfg(feature = "dev-tools")]
struct ReloadRollbackState {
    deferred: crate::data_assets::deferred::DeferredAssets,
    input: InputState,
    random: DeterministicRng,
    trace: Vec<TraceEvent>,
    observations: crate::ObservationFields,
    ui: Option<Arc<UiTree>>,
    ui_viewport: UiViewportState,
    save_payload: SaveState,
}

/// A script evaluated in its own VM, not yet bound to an Engine API. The VM
/// is declared last so it is dropped after the functions that live in it.
#[cfg(feature = "dev-tools")]
struct ReloadCandidate {
    update_fn: Function,
    state_hooks: Option<(Function, Function)>,
    on_reload: Option<Function>,
    lua: Lua,
}

impl EngineRuntime {
    /// Loads the entry script once, before the first frame. A player keeps
    /// neither the source text nor the bytecode afterwards: it never reloads.
    #[cfg(not(feature = "dev-tools"))]
    pub(super) fn start_script(&mut self) -> Result<(), Box<Diagnostic>> {
        let modules = self.script_modules.take().unwrap_or_else(|| ScriptModules::Source(Rc::default()));
        install_require(&self.script.lua, &self.config, &self.paths, modules)?;
        let table = if let Some(bytecode) = self.script_bytecode.take() {
            self.script_source = None;
            timed_startup(&mut self.startup, StartupPhase::Script, || evaluate_chunk(&self.script.lua, &self.paths, &bytecode, mlua::ChunkMode::Binary))?
        } else {
            let source = self.script_source.take().ok_or_else(|| {
                Box::new(Diagnostic::error(
                    "PLAYER_SOURCE_REQUIRED",
                    "Player requires packaged source",
                    "Filesystem loading and hot reload are developer-only.",
                ))
            })?;
            timed_startup(&mut self.startup, StartupPhase::Script, || evaluate_script(&self.script.lua, &self.paths, &source))?
        };
        let update_fn = script_entrypoint(&table, "update", &self.paths)?;
        let start_fn = script_entrypoint(&table, "start", &self.paths)?;
        self.script.state_hooks = state_hooks(&table)?;
        timed_startup(&mut self.startup, StartupPhase::Start, || start_fn.call::<()>(self.script.api.clone()))
            .map_err(|error| Box::new(script_diagnostic(&self.paths, error.to_string())))?;
        self.startup.luau_heap_after_start_bytes = self.script.lua.used_memory();
        self.script.update_fn = update_fn;
        Ok(())
    }

    /// Loads the entry script into the runtime's VM and runs `Game.start`.
    #[cfg(feature = "dev-tools")]
    pub(super) fn start_script(&mut self) -> Result<(), Box<Diagnostic>> {
        let (source, modules, script_stamp) = self.script_input(None)?;
        let limit = script_watchdog::limit(&self.config);
        install_require(&self.script.lua, &self.config, &self.paths, ScriptModules::Source(Rc::clone(&modules)))?;
        let table = timed_startup(&mut self.startup, StartupPhase::Script, || {
            let _watch = script_watchdog::watch(&self.script.lua, script_watchdog::TOP_LEVEL, limit);
            evaluate_script(&self.script.lua, &self.paths, &source)
        })?;
        // Optional developer metadata must not invoke gameplay metatables or
        // break existing games that already use a non-table `replay` field.
        if let Ok(Value::Table(adapter)) = table.raw_get::<Value>("replay") {
            self.script.lua.set_named_registry_value("unone.replay.adapter", adapter).map_err(|e| Box::new(script_diagnostic(&self.paths, e.to_string())))?;
        }
        let update_fn = script_entrypoint(&table, "update", &self.paths)?;
        let start_fn = script_entrypoint(&table, "start", &self.paths)?;
        self.script.state_hooks = state_hooks(&table)?;
        timed_startup(&mut self.startup, StartupPhase::Start, || {
            let _watch = script_watchdog::watch(&self.script.lua, "Game.start", limit);
            start_fn.call::<()>(self.script.api.clone())
        })
        .map_err(|err| Box::new(script_diagnostic(&self.paths, err.to_string())))?;
        self.startup.luau_heap_after_start_bytes = self.script.lua.used_memory();
        self.script.update_fn = update_fn;
        self.loaded_script_digest = script_digest(&source, &modules);
        self.last_seen_script_stamp = Some(script_stamp);
        Ok(())
    }

    /// Replaces the script while keeping Rust-owned state. The candidate runs
    /// in its own VM against candidate cells; a failure anywhere leaves the
    /// live script and state as they were.
    #[cfg(feature = "dev-tools")]
    pub(super) fn reload_script(&mut self, source_override: Option<String>) -> Result<(), Box<Diagnostic>> {
        let (source, modules, script_stamp) = self.script_input(source_override.as_deref())?;
        let limit = script_watchdog::limit(&self.config);
        self.cells.host_time.borrow().healthy().map_err(|e| Box::new(script_diagnostic(&self.paths, e)))?;
        self.cells.input.borrow().physical.healthy().map_err(|e|Box::new(script_diagnostic(&self.paths,e)))?;
        let candidate = self.evaluate_candidate(&source, &modules, limit)?;
        let rollback = self.capture_reload_state();
        // onReload is allowed to update the world, so it gets a private world
        // (see ApiState::reload_candidate). The live cells stay live until commit.
        let cells = self.cells.reload_candidate(candidate.on_reload.is_some());
        let api = match build_api(&candidate.lua, &cells, &self.systems) {
            Ok(api) => api,
            Err(err) => {
                self.restore_failed_reload(rollback);
                return Err(Box::new(Diagnostic::error(
                    "ENGINE_API_BIND_FAILED",
                    "Unable to create the Luau Engine API",
                    err.to_string(),
                )));
            }
        };
        let candidate_time = host_time::TimeScope::begin(&cells.host_time, "reload", self.cells.world.borrow().frame)
            .map_err(|e| Box::new(script_diagnostic(&self.paths, e)))?;
        let watch = script_watchdog::watch(&candidate.lua, "Game.onReload", limit);
        let reloaded = candidate.on_reload.as_ref().map_or(Ok(()), |on_reload| on_reload.call::<()>(api.clone()));
        drop(watch);
        if let Err(err) = reloaded {
            self.restore_failed_reload(rollback);
            return Err(Box::new(script_diagnostic(&self.paths, err.to_string())));
        }
        if let Err(error) = candidate_time.commit() {
            self.restore_failed_reload(rollback);
            return Err(Box::new(script_diagnostic(&self.paths, error)));
        }
        let ReloadCandidate { update_fn, state_hooks, lua, .. } = candidate;
        self.adopt_reload(cells, Script { lua, api, update_fn, state_hooks });
        self.loaded_script_digest = script_digest(&source, &modules);
        if let Some(source) = source_override {
            self.script_source = Some(source);
        }
        self.last_seen_script_stamp = Some(script_stamp);
        Ok(())
    }

    /// The source to load, its modules, and the stamp the files had.
    #[cfg(feature = "dev-tools")]
    fn script_input(&self, source_override: Option<&str>) -> Result<(String, Rc<ScriptModuleSources>, ScriptStamp), Box<Diagnostic>> {
        if self.script_bytecode.is_some() {
            return Err(Box::new(Diagnostic::error("SCRIPT_BYTECODE_UNSUPPORTED", "Developer players load script source",
                "Hot reload and script digests need the source; export a production player to load bytecode.")));
        }
        let script_stamp = self.script_stamp()?;
        let source = match source_override {
            Some(source) => source.to_string(),
            None => match &self.script_source {
                Some(source) => source.clone(),
                None => fs::read_to_string(&self.paths.entry_script).map_err(|err| {
                    Box::new(Diagnostic::error(
                        "SCRIPT_READ_FAILED",
                        "Unable to read entry script",
                        format!("{}: {}", self.paths.entry_script.display(), err),
                    ))
                })?,
            },
        };
        let modules = self.module_sources()?;
        Ok((source, modules, script_stamp))
    }

    /// Evaluates a candidate's top level in a new VM, so it cannot mutate the
    /// live script state before the candidate is accepted.
    #[cfg(feature = "dev-tools")]
    fn evaluate_candidate(&self, source: &str, modules: &Rc<ScriptModuleSources>, limit: std::num::NonZeroU32) -> Result<ReloadCandidate, Box<Diagnostic>> {
        let lua = determinism::new_vm()?;
        install_require(&lua, &self.config, &self.paths, ScriptModules::Source(Rc::clone(modules)))?;
        let watch = script_watchdog::watch(&lua, script_watchdog::TOP_LEVEL, limit);
        let table = evaluate_script(&lua, &self.paths, source)?;
        drop(watch);
        // The adapter belongs to the candidate VM just like its update
        // function. Publish the new registry only with a successful reload.
        if let Ok(Value::Table(adapter)) = table.raw_get::<Value>("replay") {
            lua.set_named_registry_value("unone.replay.adapter", adapter).map_err(|e| Box::new(script_diagnostic(&self.paths, e.to_string())))?;
        }
        let update_fn = script_entrypoint(&table, "update", &self.paths)?;
        let _start_fn = script_entrypoint(&table, "start", &self.paths)?;
        let state_hooks = state_hooks(&table)?;
        let on_reload = table.get::<Function>("onReload").ok();
        Ok(ReloadCandidate { update_fn, state_hooks, on_reload, lua })
    }

    /// Makes an accepted candidate live: its cells, then its script.
    #[cfg(feature = "dev-tools")]
    fn adopt_reload(&mut self, cells: ApiState, script: Script) {
        self.cells = cells;
        self.cells.loaded();
        self.generation += 1;
        self.cells.trace.borrow_mut().push(TraceEvent {
            frame: self.cells.world.borrow().frame,
            event: "script_reloaded".to_string(),
            details: serde_json::json!({"generation": self.generation, "state_policy": "rust_owned_state_preserved"}),
        });
        self.script = script;
    }

    #[cfg(feature = "dev-tools")]
    fn module_sources(&self) -> Result<Rc<ScriptModuleSources>, Box<Diagnostic>> {
        match &self.script_modules {
            Some(ScriptModules::Source(modules)) => Ok(Rc::clone(modules)),
            Some(ScriptModules::Bytecode(_)) => Err(Box::new(Diagnostic::error("SCRIPT_BYTECODE_UNSUPPORTED", "Developer players load script source",
                "Hot reload and script digests need module source; export a production player to load bytecode."))),
            None => Ok(Rc::new(script_modules::read_from_disk(&self.paths.entry_script)?)),
        }
    }

    #[cfg(feature = "dev-tools")]
    fn capture_reload_state(&self) -> ReloadRollbackState {
        ReloadRollbackState {
            deferred:self.cells.data_assets.borrow().deferred.clone(),
            input: self.cells.input.borrow().clone(),
            random: self.cells.random.borrow().clone(),
            trace: self.cells.trace.borrow().clone(),
            observations: self.cells.observations.borrow().clone(),
            ui: self.cells.ui.borrow().clone(),
            ui_viewport: *self.cells.ui_viewport.borrow(),
            save_payload: self.cells.save_payload.borrow().clone(),
        }
    }

    #[cfg(feature = "dev-tools")]
    fn restore_failed_reload(&mut self, state: ReloadRollbackState) {
        self.cells.data_assets.borrow_mut().deferred=state.deferred;
        *self.cells.input.borrow_mut() = state.input;
        *self.cells.random.borrow_mut() = state.random;
        *self.cells.trace.borrow_mut() = state.trace;
        *self.cells.observations.borrow_mut() = state.observations;
        *self.cells.ui.borrow_mut() = state.ui;
        *self.cells.ui_viewport.borrow_mut() = state.ui_viewport;
        *self.cells.save_payload.borrow_mut() = state.save_payload;
    }

    #[cfg(feature = "dev-tools")]
    pub(super) fn script_stamp(&self) -> Result<ScriptStamp, Box<Diagnostic>> {
        if self.script_source.is_some() {
            return Ok(ScriptStamp {
                modified: SystemTime::UNIX_EPOCH,
                size: 0,
                modules: Vec::new(),
            });
        }
        let metadata = fs::metadata(&self.paths.entry_script).map_err(|err| {
            Box::new(Diagnostic::error(
                "SCRIPT_METADATA_FAILED",
                "Unable to get entry script metadata",
                format!("{}: {}", self.paths.entry_script.display(), err),
            ))
        })?;
        let modified = metadata.modified().map_err(|err| {
            Box::new(Diagnostic::error(
                "SCRIPT_METADATA_FAILED",
                "Unable to get entry script modification time",
                format!("{}: {}", self.paths.entry_script.display(), err),
            ))
        })?;
        Ok(ScriptStamp {
            modified,
            size: metadata.len(),
            modules: script_modules::stamp(&self.paths.entry_script),
        })
    }
}
