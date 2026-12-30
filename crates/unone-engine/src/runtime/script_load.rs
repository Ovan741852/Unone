//! Loading the game script: the first load before any frame runs, and (with
//! dev-tools) hot reload, which evaluates a candidate in its own VM and adopts
//! it only when everything succeeded.

#[cfg(feature = "dev-tools")]
use std::{fs, rc::Rc, sync::Arc, time::SystemTime};

use mlua::{Function, Lua, Table, Value};
#[cfg(feature = "dev-tools")]
use sha2::{Digest, Sha256};
#[cfg(not(feature = "dev-tools"))]
use std::rc::Rc;

#[cfg(feature = "dev-tools")]
use super::{
    ApiState, DeterministicRng, InputState, SaveState, Script, ScriptModuleSources, ScriptStamp, TraceEvent, build_api, hex_digest,
    host_time, script_watchdog, ui_viewport::UiViewportState,
};
use super::{EngineRuntime, ScriptModules, script_diagnostic, script_modules, timed_startup};
#[cfg(feature = "dev-tools")]
use crate::ui::UiTree;
use crate::{
    diagnostics::Diagnostic,
    performance::StartupPhase,
    project::{ProjectConfig, ProjectPaths},
};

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

/// A script evaluated in its own VM, not yet bound to an Engine API.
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
            timed_startup(&mut self.startup, StartupPhase::Script, || {
                evaluate_chunk(&self.script.lua, &self.paths, &bytecode, mlua::ChunkMode::Binary)
            })?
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
        self.run_start(&table)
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
            self.script
                .lua
                .set_named_registry_value("unone.replay.adapter", adapter)
                .map_err(|e| Box::new(script_diagnostic(&self.paths, e.to_string())))?;
        }
        self.run_start(&table)?;
        self.loaded_script_digest = script_digest(&source, &modules);
        self.last_seen_script_stamp = Some(script_stamp);
        Ok(())
    }

    /// Binds the evaluated entry table's hooks and runs `Game.start`.
    fn run_start(&mut self, table: &Table) -> Result<(), Box<Diagnostic>> {
        let update_fn = script_entrypoint(table, "update", &self.paths)?;
        let start_fn = script_entrypoint(table, "start", &self.paths)?;
        self.script.state_hooks = state_hooks(table)?;
        timed_startup(&mut self.startup, StartupPhase::Start, || {
            #[cfg(feature = "dev-tools")]
            let _watch = script_watchdog::watch(&self.script.lua, "Game.start", script_watchdog::limit(&self.config));
            start_fn.call::<()>(self.script.api.clone())
        })
        .map_err(|error| Box::new(script_diagnostic(&self.paths, error.to_string())))?;
        self.startup.luau_heap_after_start_bytes = self.script.lua.used_memory();
        self.script.update_fn = update_fn;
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
        self.cells.input.borrow().physical.healthy().map_err(|e| Box::new(script_diagnostic(&self.paths, e)))?;
        let candidate = self.evaluate_candidate(&source, &modules, limit)?;
        let rollback = self.capture_reload_state();
        // onReload is allowed to update the world, so it gets a private world
        // (see ApiState::reload_candidate). The live cells stay live until commit.
        let cells = self.cells.reload_candidate(candidate.on_reload.is_some());
        let api = match build_api(&candidate.lua, &cells, &self.systems) {
            Ok(api) => api,
            Err(err) => {
                self.restore_failed_reload(rollback);
                return Err(Box::new(Diagnostic::error("ENGINE_API_BIND_FAILED", "Unable to create the Luau Engine API", err.to_string())));
            }
        };
        let candidate_time = host_time::TimeScope::begin(&cells.host_time, "reload", self.cells.world.borrow().clock.frame())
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
            return Err(Box::new(Diagnostic::error(
                "SCRIPT_BYTECODE_UNSUPPORTED",
                "Developer players load script source",
                "Hot reload and script digests need the source; export a production player to load bytecode.",
            )));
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
    fn evaluate_candidate(
        &self,
        source: &str,
        modules: &Rc<ScriptModuleSources>,
        limit: std::num::NonZeroU32,
    ) -> Result<ReloadCandidate, Box<Diagnostic>> {
        let lua = crate::lua::vm::new_vm()?;
        install_require(&lua, &self.config, &self.paths, ScriptModules::Source(Rc::clone(modules)))?;
        let watch = script_watchdog::watch(&lua, script_watchdog::TOP_LEVEL, limit);
        let table = evaluate_script(&lua, &self.paths, source)?;
        drop(watch);
        // The adapter belongs to the candidate VM just like its update
        // function. Publish the new registry only with a successful reload.
        if let Ok(Value::Table(adapter)) = table.raw_get::<Value>("replay") {
            lua.set_named_registry_value("unone.replay.adapter", adapter)
                .map_err(|e| Box::new(script_diagnostic(&self.paths, e.to_string())))?;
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
            frame: self.cells.world.borrow().clock.frame(),
            event: "script_reloaded".to_string(),
            details: serde_json::json!({"generation": self.generation, "state_policy": "rust_owned_state_preserved"}),
        });
        self.script = script;
    }

    #[cfg(feature = "dev-tools")]
    fn module_sources(&self) -> Result<Rc<ScriptModuleSources>, Box<Diagnostic>> {
        match &self.script_modules {
            Some(ScriptModules::Source(modules)) => Ok(Rc::clone(modules)),
            Some(ScriptModules::Bytecode(_)) => Err(Box::new(Diagnostic::error(
                "SCRIPT_BYTECODE_UNSUPPORTED",
                "Developer players load script source",
                "Hot reload and script digests need module source; export a production player to load bytecode.",
            ))),
            None => Ok(Rc::new(script_modules::read_from_disk(&self.paths.entry_script)?)),
        }
    }

    /// Every cell is named, so a new one has to be placed: put back after a
    /// failed reload, or left out with the reason.
    #[cfg(feature = "dev-tools")]
    fn capture_reload_state(&self) -> ReloadRollbackState {
        let ApiState {
            data_assets,
            input,
            random,
            trace,
            observations,
            ui,
            ui_viewport,
            save_payload,
            // The candidate gets private copies (reload_candidate) that a
            // failure discards. The world is private when `onReload` exists;
            // without it nothing runs against the live world before adoption.
            sprite_resources: _,
            image_groups: _,
            host_time: _,
            spatial: _,
            world: _,
            #[cfg(feature = "jobs")]
                jobs: _,
            #[cfg(feature = "preview-tools")]
                debug_tools: _,
            // Fixed after load, or only nonzero inside a UI view callback.
            runtime_packages: _,
            pure_view: _,
            // Shared live and not put back: profile marks and recovered-error
            // counts that a failed `onReload` made stay.
            script_profile: _,
            #[cfg(feature = "preview-tools")]
                ui_churn: _,
            errors: _,
        } = &self.cells;
        ReloadRollbackState {
            deferred: data_assets.borrow().deferred.clone(),
            input: input.borrow().clone(),
            random: random.borrow().clone(),
            trace: trace.borrow().clone(),
            observations: observations.borrow().clone(),
            ui: ui.borrow().clone(),
            ui_viewport: *ui_viewport.borrow(),
            save_payload: save_payload.borrow().clone(),
        }
    }

    #[cfg(feature = "dev-tools")]
    fn restore_failed_reload(&mut self, state: ReloadRollbackState) {
        self.cells.data_assets.borrow_mut().deferred = state.deferred;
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
            return Ok(ScriptStamp { modified: SystemTime::UNIX_EPOCH, size: 0, modules: Vec::new() });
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
        Ok(ScriptStamp { modified, size: metadata.len(), modules: script_modules::stamp(&self.paths.entry_script) })
    }
}

/// Installs `require` for the entry script's modules in `lua`.
pub(super) fn install_require(
    lua: &Lua,
    config: &ProjectConfig,
    paths: &ProjectPaths,
    modules: ScriptModules,
) -> Result<(), Box<Diagnostic>> {
    let entry = std::path::Path::new(&config.entry_script);
    let entry_key = entry.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    let prefix = match entry.parent().map(|dir| dir.to_string_lossy().replace('\\', "/")) {
        Some(dir) if !dir.is_empty() => format!("{dir}/"),
        _ => String::new(),
    };
    script_modules::install(lua, modules, &paths.entry_script.to_string_lossy(), &entry_key, &prefix)
        .map_err(|error| Box::new(Diagnostic::error("ENGINE_INIT_FAILED", "Unable to install script modules", error.to_string())))
}

/// The entry source alone for a single-file game; with modules, every source.
#[cfg(feature = "dev-tools")]
fn script_digest(source: &str, modules: &ScriptModuleSources) -> String {
    if modules.is_empty() {
        return format!("sha256:{}", hex_digest(source.as_bytes()));
    }
    let mut hasher = Sha256::new();
    hasher.update(source.as_bytes());
    for (key, text) in modules {
        hasher.update([0]);
        hasher.update(key.as_bytes());
        hasher.update([0]);
        hasher.update(text.as_bytes());
    }
    format!("sha256:{:x}", hasher.finalize())
}

fn evaluate_script(lua: &Lua, paths: &ProjectPaths, source: &str) -> Result<Table, Box<Diagnostic>> {
    evaluate_chunk(lua, paths, source.as_bytes(), mlua::ChunkMode::Text)
}

// The mode is always explicit: auto-detection treats any source whose first
// byte is below '\n' (a leading tab, for one) as unchecked bytecode.
fn evaluate_chunk(lua: &Lua, paths: &ProjectPaths, chunk: &[u8], mode: mlua::ChunkMode) -> Result<Table, Box<Diagnostic>> {
    let value = lua
        .load(chunk)
        .set_name(paths.entry_script.to_string_lossy())
        .set_mode(mode)
        .eval::<Value>()
        .map_err(|err| Box::new(script_diagnostic(paths, err.to_string())))?;
    match value {
        Value::Table(table) => {
            reject_misspelled_hooks(&table)?;
            Ok(table)
        }
        _ => Err(Box::new(Diagnostic::error(
            "SCRIPT_ENTRY_INVALID",
            "Entry script must return a Game table",
            "The entry script must return a table containing start and update functions.",
        ))),
    }
}

/// Game.saveState and Game.loadState (rollback checkpoints, docs/rollback.md):
/// both or neither, since a restore hands back what the save returned.
fn state_hooks(table: &Table) -> Result<Option<(Function, Function)>, Box<Diagnostic>> {
    let hook = |name: &str| match table.get::<Value>(name) {
        Ok(Value::Function(function)) => Ok(Some(function)),
        Ok(Value::Nil) | Err(_) => Ok(None),
        Ok(other) => Err(Box::new(Diagnostic::error(
            "GAME_STATE_HOOKS_INCOMPLETE",
            "Game state hooks must be functions",
            format!("Game.{name} is a {}; define it as a function, or leave both hooks out.", other.type_name()),
        ))),
    };
    let (save, load) = (hook("saveState")?, hook("loadState")?);
    match (save, load) {
        (Some(save), Some(load)) => Ok(Some((save, load))),
        (None, None) => Ok(None),
        _ => Err(Box::new(Diagnostic::error(
            "GAME_STATE_HOOKS_INCOMPLETE",
            "Game.saveState and Game.loadState come as a pair",
            "A rollback restore calls Game.loadState(api, state) with what Game.saveState(api) returned; define both or neither.",
        ))),
    }
}

/// Optional hooks are looked up by exact name, so `Game.onreload` or
/// `Game.on_reload` would never run and never fail. Other helper keys on the
/// Game table remain allowed.
fn reject_misspelled_hooks(table: &Table) -> Result<(), Box<Diagnostic>> {
    const HOOKS: [&str; 6] = ["start", "update", "onReload", "replay", "saveState", "loadState"];
    for pair in table.pairs::<Value, Value>() {
        let Ok((Value::String(key), _)) = pair else { continue };
        let Ok(key) = key.to_str() else { continue };
        let normalized: String = key.chars().filter(|c| *c != '_').flat_map(char::to_lowercase).collect();
        if let Some(hook) = HOOKS.iter().find(|hook| hook.to_lowercase() == normalized)
            && *hook != &*key
        {
            return Err(Box::new(Diagnostic::error(
                "GAME_HOOK_MISSPELLED",
                "Game table declares a misspelled engine hook",
                format!("Game.{} is never called; the engine hook is Game.{hook}.", &*key),
            )));
        }
    }
    Ok(())
}

fn script_entrypoint(table: &Table, name: &str, paths: &ProjectPaths) -> Result<Function, Box<Diagnostic>> {
    table.get::<Function>(name).map_err(|err| Box::new(script_diagnostic(paths, err.to_string())))
}

impl EngineRuntime {
    #[cfg(feature = "dev-tools")]
    pub fn reload(&mut self) -> Result<(), Box<Diagnostic>> {
        self.reload_script(None)
    }

    /// Replace a host-provided script while keeping Rust-owned world state.
    ///
    /// A failed source keeps the previous update function active, matching
    /// filesystem hot reload behavior. The host can fix the source and retry.
    #[cfg(feature = "dev-tools")]
    pub fn reload_source(&mut self, source: impl Into<String>) -> Result<(), Box<Diagnostic>> {
        self.reload_script(Some(source.into()))
    }

    /// Reload the entry script once its file metadata changes.
    ///
    /// The changed stamp is remembered before attempting the reload so an
    /// invalid file does not spam the preview every frame. A later file edit
    /// produces a new stamp and can be retried.
    #[cfg(feature = "dev-tools")]
    pub fn reload_if_changed(&mut self) -> Result<bool, Box<Diagnostic>> {
        let current = self.script_stamp()?;
        if self.last_seen_script_stamp.as_ref() == Some(&current) {
            return Ok(false);
        }
        self.last_seen_script_stamp = Some(current);
        self.reload()?;
        Ok(true)
    }
}
