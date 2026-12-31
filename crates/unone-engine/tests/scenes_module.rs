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
    for (name, source) in [
        ("sounds", include_str!("../../../modules/sounds.luau")),
        ("sound-rules", include_str!("../../../modules/sound-rules.luau")),
    ] {
        modules.set(format!("./unone/{name}"), lua.load(source).set_name(format!("@modules/{name}")).call::<Table>(())?)?;
    }
    lua.load(include_str!("../../../tests/sounds.test.luau")).set_name("@tests/sounds.test").exec()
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
