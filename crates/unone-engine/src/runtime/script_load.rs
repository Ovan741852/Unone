//! Loading the game script: the first load before any frame runs, and (with
//! dev-tools) hot reload, which evaluates a candidate in its own VM and adopts
//! it only when everything succeeded.
#[cfg(feature = "dev-tools")]
use super::{EngineRuntime, script::Candidate, script_modules::ScriptModules};
use super::{script::Script, script_files::ScriptFiles};
use crate::{diagnostics::Diagnostic, performance::StartupCost, project::ProjectConfig, project_paths::ProjectPaths};

/// Loads the entry script into `script` and runs `Game.start`.
#[cfg(feature = "dev-tools")]
pub(super) fn first_load(
    script: &mut Script,
    files: &mut ScriptFiles,
    (config, paths): (&ProjectConfig, &ProjectPaths),
    startup: &mut StartupCost,
) -> Result<(), Box<Diagnostic>> {
    let version = files.read(&paths.entry_script, None)?;
    let modules = ScriptModules::Source(version.modules.clone());
    script.start((config, paths), modules, (version.source.as_bytes(), mlua::ChunkMode::Text), startup)?;
    files.started(version);
    Ok(())
}

/// Loads the entry script into `script` and runs `Game.start`. A player keeps
/// neither the source text nor the bytecode afterwards: it never reloads.
#[cfg(not(feature = "dev-tools"))]
pub(super) fn first_load(
    script: &mut Script,
    files: &mut ScriptFiles,
    (config, paths): (&ProjectConfig, &ProjectPaths),
    startup: &mut StartupCost,
) -> Result<(), Box<Diagnostic>> {
    let (modules, entry) = files.take();
    let (chunk, mode) = entry.ok_or_else(|| {
        Box::new(Diagnostic::error(
            "PLAYER_SOURCE_REQUIRED",
            "Player requires packaged source",
            "Filesystem loading and hot reload are developer-only.",
        ))
    })?;
    script.start((config, paths), modules, (&chunk, mode), startup)
}

#[cfg(feature = "dev-tools")]
impl EngineRuntime {
    pub fn reload(&mut self) -> Result<(), Box<Diagnostic>> {
        self.reload_script(None)
    }

    /// Replace a host-provided script while keeping Rust-owned world state.
    ///
    /// A failed source keeps the previous update function active, matching
    /// filesystem hot reload behavior. The host can fix the source and retry.
    pub fn reload_source(&mut self, source: impl Into<String>) -> Result<(), Box<Diagnostic>> {
        self.reload_script(Some(source.into()))
    }

    /// Reload the entry script once its file metadata changes.
    ///
    /// The changed stamp is remembered before attempting the reload so an
    /// invalid file does not spam the preview every frame. A later file edit
    /// produces a new stamp and can be retried.
    pub fn reload_if_changed(&mut self) -> Result<bool, Box<Diagnostic>> {
        let changed = self.files.changed(&self.paths.entry_script)?;
        if changed {
            self.reload()?;
        }
        Ok(changed)
    }

    /// Replaces the script while keeping Rust-owned state. The candidate runs
    /// in its own VM against candidate cells; a failure anywhere leaves the
    /// live script and state as they were.
    fn reload_script(&mut self, replacement: Option<String>) -> Result<(), Box<Diagnostic>> {
        let version = self.files.read(&self.paths.entry_script, replacement)?;
        self.cells.healthy().map_err(|e| self.script_error(e))?;
        let candidate = Candidate::evaluate((&self.config, &self.paths), &version)?;
        // onReload is allowed to update the world, so it gets a private world.
        // The live cells stay live until it has succeeded.
        let cells = self.cells.reload_candidate(candidate.has_on_reload());
        let undo = self.cells.reload_undo();
        let script = match candidate.enter(&cells, &self.systems, &self.paths) {
            Ok(script) => script,
            Err(error) => {
                self.cells.undo_reload(undo);
                return Err(error);
            }
        };
        self.cells = cells;
        self.cells.loaded();
        self.files.replaced(version);
        self.script = script;
        let details = serde_json::json!({"generation": self.files.generation(), "state_policy": "rust_owned_state_preserved"});
        self.cells.note(self.cells.frame(), "script_reloaded", details);
        Ok(())
    }
}
