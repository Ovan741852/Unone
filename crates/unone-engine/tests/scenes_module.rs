//! The Luau modules an SDK carries are copied into games, so no runtime test reaches them: their own tests run here, on the engine's Luau.
use mlua::{Lua, Table};
use std::collections::HashMap;

#[test]
fn the_scene_module_passes_its_own_test() -> mlua::Result<()> {
    passes("scenes", include_str!("../../../modules/scenes.luau"), include_str!("../../../tests/scenes.test.luau"))
}

/// A module with a test of its own that requires nothing else.
fn passes(name: &str, module: &str, test: &str) -> mlua::Result<()> {
    let lua = Lua::new();
    let module: Table = lua.load(module).set_name(format!("@modules/{name}")).call(())?;
    lua.globals().set("require", lua.create_function(move |_, _: String| Ok(module.clone()))?)?;
    lua.load(test).set_name(format!("@tests/{name}.test")).exec()
}

#[test]
fn the_page_module_passes_its_own_test() -> mlua::Result<()> {
    passes("page", include_str!("../../../modules/page.luau"), include_str!("../../../tests/page.test.luau"))
}

#[test]
fn the_world_module_passes_its_own_test() -> mlua::Result<()> {
    passes("world", include_str!("../../../modules/world.luau"), include_str!("../../../tests/world.test.luau"))
}

#[test]
fn the_sounds_module_and_its_rules_pass_their_own_test() -> mlua::Result<()> {
    let lua = Lua::new();
    let modules = lua.create_table()?;
    // Every project has its own lengths, written by `game project modules`.
    modules.set("./sound-lengths", lua.load(r#"return {["audio://tap"] = .2, ["sfx://horn"] = .2}"#).eval::<Table>()?)?;
    let require = modules.clone();
    lua.globals().set("require", lua.create_function(move |_, path: String| require.get::<Table>(path))?)?;
    for (name, source) in
        [("sounds", include_str!("../../../modules/sounds.luau")), ("sound-rules", include_str!("../../../modules/sound-rules.luau"))]
    {
        modules.set(format!("./unone/{name}"), lua.load(source).set_name(format!("@modules/{name}")).call::<Table>(())?)?;
    }
    lua.load(include_str!("../../../tests/sounds.test.luau")).set_name("@tests/sounds.test").exec()
}

#[test]
#[cfg(all(feature = "audio", feature = "jobs"))]
fn the_sounds_module_handles_the_engines_categories_and_shared_capacity() {
    use std::collections::BTreeMap;
    use unone_engine::{EngineRuntime, ProjectConfig, SourceProject};

    let source = r#"
local Sounds = require("./sounds")
return {start = function(api)
    local s = Sounds.open(api, {tap = {length = 5}, named = {group = "sfx", length = 5}})
    local direct = {}
    for i = 1, 5 do direct[i] = api.audio.voice("audio://direct") end
    for i = 1, 130 do s:play("tap") end
    s:update(1/60)
    assert(#s:list("sfx") == 59 and s:why("tap") == "the engine has no room")
    assert(not pcall(api.audio.loop, "audio://direct"), "direct calls still report the error")
    assert(api.audio.stop(direct[1]))
    local tap = s:play("tap")
    s:update(1/60)
    assert(#s:list() == 60 and s:state(tap) == "heard" and s:why("tap") == nil)
    s:stop(tap)
    local named = s:play("named")
    local ok, why = pcall(s.update, s, 1/60)
    if ok then
        assert(s:state(named) == "heard")
        s:stop(named)
    else
        assert(tostring(why):find("AUDIO_CATEGORY_UNKNOWN", 1, true))
    end
    api.observation.set("explicit_group_started", ok)
    for _, how in {{group = "unknown"}, {speed = 0}} do
        s:play("tap", how)
        assert(not pcall(s.update, s, 1/60), "other engine errors remain visible")
    end
end, update = function() end}
"#;
    for declared in [false, true] {
        let mut config = serde_json::json!({"name":"sounds-module","entry_script":"main.luau",
            "systems":{"camera2d":false,"camera3d":false,"physics2d":false,"random":false,"ui":false,"save":false,"particle":false,"audio":true}});
        if declared {
            config["audio"] = serde_json::json!({"categories":{"sfx":{}}});
        }
        let config: ProjectConfig = serde_json::from_value(config).unwrap();
        let runtime = EngineRuntime::load_source_project(SourceProject {
            config,
            source: source.into(),
            script_modules: BTreeMap::from([
                ("sounds.luau".into(), include_str!("../../../modules/sounds.luau").into()),
                ("sound-lengths.luau".into(), "return {}".into()),
            ]),
            ..Default::default()
        })
        .unwrap();
        let world = runtime.observe();
        assert_eq!(world.observations["explicit_group_started"], serde_json::json!(declared));
        let effects: Vec<_> = world.audio_loops.iter().filter(|sound| sound.asset == "audio://tap").collect();
        assert_eq!(effects.len(), 59);
        assert!(effects.iter().all(|sound| sound.category.as_deref() == declared.then_some("sfx")));
    }
}

#[test]
fn the_shared_modules_pass_their_own_test() -> mlua::Result<()> {
    let lua = Lua::new();
    let mut modules = HashMap::new();
    for (name, source) in [
        ("canvas", include_str!("../../../modules/canvas.luau")),
        ("pointer", include_str!("../../../modules/pointer.luau")),
        ("pulse", include_str!("../../../modules/pulse.luau")),
        ("sound", include_str!("../../../modules/sound.luau")),
        ("words", include_str!("../../../modules/words.luau")),
    ] {
        let module: Table = lua.load(source).set_name(format!("@modules/{name}")).call(())?;
        modules.insert(format!("./unone/{name}"), module);
    }
    lua.globals().set("require", lua.create_function(move |_, path: String| Ok(modules[&path].clone()))?)?;
    lua.load(include_str!("../../../tests/shared-modules.test.luau")).set_name("@tests/shared-modules.test").exec()
}
