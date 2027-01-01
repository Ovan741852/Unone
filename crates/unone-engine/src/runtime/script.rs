//! One loaded script generation: its VM, the Engine API bound in it, and the
//! functions of the game's table that the engine calls.
//!
//! Calls return Luau's own error: what it means (a failed load, a tick the
//! error policy may forgive, a refused host request) is the caller's to say.
//! In developer builds every call is watched, so a loop that never ends stops
//! as a diagnostic instead of a hang (script_watchdog.rs).
use mlua::{Function, Lua, Table, Value};

use super::{
    FIXED_DT,
    bindings::build_api,
    cells::ApiState,
    script_diagnostic,
    script_heap::ScriptHeap,
    script_modules::{ScriptModules, install_require},
};
#[cfg(feature = "dev-tools")]
use super::{host_time, script_files::ScriptVersion, script_watchdog};
use crate::{
    diagnostics::Diagnostic,
    performance::{StartupCost, StartupPhase, timed},
    project::ProjectConfig,
    project_paths::ProjectPaths,
    systems::SystemSettings,
};

/// Field order does not matter for teardown: mlua values hold a weak handle to
/// their VM, so a value dropped after its VM releases nothing
/// (vendor/mlua/src/types/value_ref.rs).
pub(super) struct Script {
    lua: Lua,
    api: Table,
    update: Function,
    visibility: VisibilityHooks,
    state_hooks: Option<(Function, Function)>,
    heap: ScriptHeap,
    #[cfg(feature = "dev-tools")]
    limit: std::num::NonZeroU32,
}

/// The table the entry script returned.
struct Game {
    start: Function,
    update: Function,
    visibility: VisibilityHooks,
    /// Game.saveState and Game.loadState, when the game defines them.
    state_hooks: Option<(Function, Function)>,
}

/// Game.onHide and Game.onShow (docs/put-away.md), each when the game defines it.
#[derive(Default)]
struct VisibilityHooks {
    hide: Option<Function>,
    show: Option<Function>,
}

/// Watches a call until it drops.
#[cfg(feature = "dev-tools")]
pub(super) type Watch = script_watchdog::Guard;
#[cfg(not(feature = "dev-tools"))]
pub(super) struct Watch;

/// Runs one loading phase and keeps how long it took.
fn timed_phase<T>(startup: &mut StartupCost, phase: StartupPhase, work: impl FnOnce() -> T) -> T {
    let (value, elapsed) = timed(work);
    startup.set(phase, elapsed);
    value
}

impl Script {
    /// A new VM with the Engine API bound to `cells`, before any script loads.
    #[cfg_attr(not(feature = "dev-tools"), allow(unused_variables))]
    pub(super) fn new(cells: &ApiState, systems: &SystemSettings, config: &ProjectConfig) -> Result<Self, Box<Diagnostic>> {
        let lua = crate::lua::vm::new_vm()?;
        let api = bind(&lua, cells, systems)?;
        let update = lua
            .create_function(|_, _: ()| Ok(()))
            .map_err(|err| Box::new(Diagnostic::error("ENGINE_INIT_FAILED", "Unable to initialize the Luau runtime", err.to_string())))?;
        Ok(Script {
            heap: ScriptHeap::of(&lua),
            lua,
            api,
            update,
            visibility: Default::default(),
            state_hooks: None,
            #[cfg(feature = "dev-tools")]
            limit: script_watchdog::limit(config),
        })
    }

    /// Loads the entry script into this VM and runs `Game.start`.
    pub(super) fn start(
        &mut self,
        (config, paths): (&ProjectConfig, &ProjectPaths),
        modules: ScriptModules,
        (chunk, mode): (&[u8], mlua::ChunkMode),
        startup: &mut StartupCost,
    ) -> Result<(), Box<Diagnostic>> {
        install_require(&self.lua, config, paths, modules)?;
        let table = timed_phase(startup, StartupPhase::Script, || {
            #[cfg(feature = "dev-tools")]
            let _watch = self.watch(script_watchdog::TOP_LEVEL);
            evaluate(&self.lua, paths, chunk, mode)
        })?;
        let game = Game::of(&self.lua, &table, paths)?;
        timed_phase(startup, StartupPhase::Start, || {
            let _watch = self.watch("Game.start");
            game.start.call::<()>(self.api.clone())
        })
        .map_err(|error| Box::new(script_diagnostic(paths, error.to_string())))?;
        startup.luau_heap_after_start_bytes = self.heap.bytes();
        (self.update, self.visibility, self.state_hooks) = (game.update, game.visibility, game.state_hooks);
        Ok(())
    }

    pub(super) fn lua(&self) -> &Lua {
        &self.lua
    }

    pub(super) fn api(&self) -> &Table {
        &self.api
    }

    pub(super) fn heap(&self) -> &ScriptHeap {
        &self.heap
    }

    /// Watches what the script runs until the guard drops; `what` names it in
    /// the diagnostic.
    #[cfg(feature = "dev-tools")]
    pub(super) fn watch(&self, what: &'static str) -> Watch {
        script_watchdog::watch(&self.lua, what, self.limit)
    }

    #[cfg(not(feature = "dev-tools"))]
    pub(super) fn watch(&self, _what: &'static str) -> Watch {
        Watch
    }

    /// `Game.update(api, dt)`. The frame watches it together with the job
    /// callbacks that run before it.
    pub(super) fn update(&self) -> mlua::Result<()> {
        self.heap.in_tick(|| self.update.call((self.api.clone(), FIXED_DT)))
    }

    pub(super) fn has_visibility_hooks(&self) -> bool {
        self.visibility.hide.is_some() || self.visibility.show.is_some()
    }

    /// `Game.onHide(api)`, when the game has it.
    pub(super) fn on_hide(&self) -> mlua::Result<()> {
        let Some(hide) = &self.visibility.hide else { return Ok(()) };
        let _watch = self.watch("Game.onHide");
        self.heap.in_tick(|| hide.call(self.api.clone()))
    }

    /// `Game.onShow(api, away)`, when the game has it.
    pub(super) fn on_show(&self, away: f64) -> mlua::Result<()> {
        let Some(show) = &self.visibility.show else { return Ok(()) };
        let _watch = self.watch("Game.onShow");
        self.heap.in_tick(|| show.call((self.api.clone(), away)))
    }

    pub(super) fn has_state_hooks(&self) -> bool {
        self.state_hooks.is_some()
    }

    /// What `Game.saveState(api)` returns, when the game has the hooks.
    pub(super) fn save_state(&self) -> mlua::Result<Option<Value>> {
        let Some((save, _)) = &self.state_hooks else {
            return Ok(None);
        };
        let _watch = self.watch("Game.saveState");
        save.call(self.api.clone()).map(Some)
    }

    /// `Game.loadState(api, state)`, when the game has the hooks.
    pub(super) fn load_state(&self, state: &serde_json::Value) -> mlua::Result<()> {
        let Some((_, load)) = &self.state_hooks else {
            return Ok(());
        };
        let state = crate::lua::value::json_to_lua(&self.lua, state.clone())?;
        let _watch = self.watch("Game.loadState");
        load.call((self.api.clone(), state))
    }

    /// Answers a host's UI request: `renderItem` and the like, which only look.
    pub(super) fn view_ui(&self, request: serde_json::Value) -> mlua::Result<()> {
        let render = self.api.get::<Table>("ui")?.get::<Function>("_materialize")?;
        let request = crate::lua::value::json_to_lua(&self.lua, request)?;
        let _watch = self.watch("A UI view callback");
        render.call::<bool>(request)?;
        Ok(())
    }
}

/// A script evaluated in a VM of its own, so it cannot touch the live one
/// before it is accepted.
#[cfg(feature = "dev-tools")]
pub(super) struct Candidate {
    lua: Lua,
    game: Game,
    on_reload: Option<Function>,
    limit: std::num::NonZeroU32,
}

#[cfg(feature = "dev-tools")]
impl Candidate {
    pub(super) fn evaluate((config, paths): (&ProjectConfig, &ProjectPaths), version: &ScriptVersion) -> Result<Self, Box<Diagnostic>> {
        let lua = crate::lua::vm::new_vm()?;
        let limit = script_watchdog::limit(config);
        install_require(&lua, config, paths, ScriptModules::Source(version.modules.clone()))?;
        let watch = script_watchdog::watch(&lua, script_watchdog::TOP_LEVEL, limit);
        let table = evaluate(&lua, paths, version.source.as_bytes(), mlua::ChunkMode::Text)?;
        drop(watch);
        let game = Game::of(&lua, &table, paths)?;
        // Only here: a first load does not ask the table for it, whose `__index` may run game code.
        let on_reload = table.get("onReload").ok();
        Ok(Self { lua, game, on_reload, limit })
    }

    pub(super) fn has_on_reload(&self) -> bool {
        self.on_reload.is_some()
    }

    /// Binds the Engine API to `cells` and runs `Game.onReload` against them.
    pub(super) fn enter(self, cells: &ApiState, systems: &SystemSettings, paths: &ProjectPaths) -> Result<Script, Box<Diagnostic>> {
        let failed = |message: String| Box::new(script_diagnostic(paths, message));
        let Self { lua, game: Game { update, visibility, state_hooks, .. }, on_reload, limit } = self;
        let api = bind(&lua, cells, systems)?;
        let time = host_time::TimeScope::begin(&cells.host_time, "reload", cells.frame()).map_err(failed)?;
        if let Some(on_reload) = on_reload {
            let _watch = script_watchdog::watch(&lua, "Game.onReload", limit);
            on_reload.call::<()>(api.clone()).map_err(|error| failed(error.to_string()))?;
        }
        time.commit().map_err(failed)?;
        Ok(Script { heap: ScriptHeap::of(&lua), lua, api, update, visibility, state_hooks, limit })
    }
}

fn bind(lua: &Lua, cells: &ApiState, systems: &SystemSettings) -> Result<Table, Box<Diagnostic>> {
    build_api(lua, cells, systems)
        .map_err(|err| Box::new(Diagnostic::error("ENGINE_API_BIND_FAILED", "Unable to create the Luau Engine API", err.to_string())))
}

// The mode is always explicit: auto-detection treats any source whose first
// byte is below '\n' (a leading tab, for one) as unchecked bytecode.
fn evaluate(lua: &Lua, paths: &ProjectPaths, chunk: &[u8], mode: mlua::ChunkMode) -> Result<Table, Box<Diagnostic>> {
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

impl Game {
    #[cfg_attr(not(feature = "dev-tools"), allow(unused_variables))]
    fn of(lua: &Lua, table: &Table, paths: &ProjectPaths) -> Result<Self, Box<Diagnostic>> {
        #[cfg(feature = "dev-tools")]
        super::replay_adapter::publish(lua, table).map_err(|e| Box::new(script_diagnostic(paths, e.to_string())))?;
        let entrypoint = |name: &str| table.get::<Function>(name).map_err(|err| Box::new(script_diagnostic(paths, err.to_string())));
        Ok(Self {
            update: entrypoint("update")?,
            start: entrypoint("start")?,
            visibility: visibility_hooks(table)?,
            state_hooks: state_hooks(table)?,
        })
    }
}

/// An optional function of the Game table; `refuse` says what is wrong when it is something else.
fn hook(table: &Table, name: &str, refuse: impl FnOnce(&str) -> Diagnostic) -> Result<Option<Function>, Box<Diagnostic>> {
    match table.get::<Value>(name) {
        Ok(Value::Function(function)) => Ok(Some(function)),
        Ok(Value::Nil) | Err(_) => Ok(None),
        Ok(other) => Err(Box::new(refuse(other.type_name()))),
    }
}

fn visibility_hooks(table: &Table) -> Result<VisibilityHooks, Box<Diagnostic>> {
    let hook = |name: &str| {
        hook(table, name, |kind| {
            Diagnostic::error(
                "GAME_HOOK_INVALID",
                "A game hook must be a function",
                format!("Game.{name} is a {kind}; define it as a function, or leave it out."),
            )
        })
    };
    Ok(VisibilityHooks { hide: hook("onHide")?, show: hook("onShow")? })
}

/// Game.saveState and Game.loadState (rollback checkpoints, docs/rollback.md):
/// both or neither, since a restore hands back what the save returned.
fn state_hooks(table: &Table) -> Result<Option<(Function, Function)>, Box<Diagnostic>> {
    let hook = |name: &str| {
        hook(table, name, |kind| {
            Diagnostic::error(
                "GAME_STATE_HOOKS_INCOMPLETE",
                "Game state hooks must be functions",
                format!("Game.{name} is a {kind}; define it as a function, or leave both hooks out."),
            )
        })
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
    const HOOKS: [&str; 8] = ["start", "update", "onHide", "onShow", "onReload", "replay", "saveState", "loadState"];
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
