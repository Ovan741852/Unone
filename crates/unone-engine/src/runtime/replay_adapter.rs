//! Narrow developer hook. Scenario meaning and invariant values remain in Luau.
use super::{EngineRuntime, profiling};
use crate::{
    diagnostics::Diagnostic,
    lua::value::{json_to_lua, lua_value_to_json},
};
use mlua::{Function, Lua, Table, Value};

/// Where a VM keeps the adapter of the script it loaded.
const KEY: &str = "unone.replay.adapter";

/// Keeps `Game.replay`, when it is a table, for the calls below. Reading the
/// optional developer metadata must not invoke gameplay metatables, nor break
/// existing games that already use a non-table `replay` field.
pub(super) fn publish(lua: &Lua, game: &Table) -> mlua::Result<()> {
    match game.raw_get::<Value>("replay") {
        Ok(Value::Table(adapter)) => lua.set_named_registry_value(KEY, adapter),
        _ => Ok(()),
    }
}

/// The game's Game.replay callbacks, for the tool that reproduces a recording.
pub struct ReplayAdapter<'a>(pub(super) &'a EngineRuntime);

impl ReplayAdapter<'_> {
    /// Call a Game.replay callback between ticks on an isolated replay runtime.
    /// The CLI owns version/schema validation, deadlines and persistence.
    pub fn call(&self, method: &str, payload: serde_json::Value) -> Result<serde_json::Value, Box<Diagnostic>> {
        let lua = self.0.script.lua();
        let _pause = profiling::pause_sampling(lua);
        let _watch = self.0.script.watch("A Game.replay callback");
        let result = (|| -> mlua::Result<serde_json::Value> {
            let callback: Function = lua.named_registry_value::<Table>(KEY)?.get(method)?;
            let result: Value = callback.call((json_to_lua(lua, payload)?, self.0.script.api().clone()))?;
            lua_value_to_json(result).map_err(mlua::Error::RuntimeError)
        })();
        result.map_err(|e| Box::new(Diagnostic::error("REPLAY_ADAPTER_FAILED", format!("Game.replay.{method} failed"), e.to_string())))
    }

    pub fn identity(&self) -> Result<serde_json::Value, Box<Diagnostic>> {
        let result = (|| -> mlua::Result<serde_json::Value> {
            let adapter: Table = self.0.script.lua().named_registry_value(KEY)?;
            Ok(serde_json::json!({"id":adapter.get::<String>("id")?,"version":adapter.get::<String>("version")?}))
        })();
        result.map_err(|e| {
            Box::new(Diagnostic::error("REPLAY_ADAPTER_MISSING", "Game must expose Game.replay id/version/restore/inspect", e.to_string()))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[cfg(not(feature = "phase-profile"))]
    fn adapter_sampling_is_excluded_and_resumes_after_failure() {
        use super::super::PreviewRequest;
        let mut r = EngineRuntime::load_source(
            "adapter",
            "main.luau",
            r#"
return {start=function()end,update=function()end,replay={id="x",version="1",inspect=function()
 local sum=0 for i=1,1000000 do sum+=i end return {sum=sum%1000}
end,restore=function() error('restore failed') end}}
"#,
            None,
        )
        .unwrap();
        r.preview_request(PreviewRequest::ProfileStart { sampling: true }).unwrap();
        r.replay_adapter().call("inspect", serde_json::json!({})).unwrap();
        let samples = r.preview_request(PreviewRequest::Profile {}).unwrap()["window"]["samples"].clone();
        assert_eq!(samples, 0);
        assert!(r.replay_adapter().call("restore", serde_json::json!({})).is_err());
        assert!(!profiling::sampling_is_paused(r.script.lua()));
    }
    #[test]
    fn ordinary_game_replay_fields_and_metatables_are_not_new_requirements() {
        EngineRuntime::load_source(
            "legacy",
            "main.luau",
            "return {replay='my gameplay property',start=function()end,update=function()end}",
            None,
        )
        .unwrap();
        EngineRuntime::load_source("legacy","main.luau","return setmetatable({start=function()end,update=function()end},{__index=function(_,key) if key=='replay' then error('do not invoke') end end})",None).unwrap();
    }
}
