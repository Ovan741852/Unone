//! The Luau modules an SDK carries are copied into games, so no runtime test reaches them: their own tests run here, on the engine's Luau.
use mlua::{Lua, Table};
use std::collections::HashMap;

#[test]
fn the_scene_module_passes_its_own_test() -> mlua::Result<()> {
    let lua = Lua::new();
    let module: Table = lua.load(include_str!("../../../modules/scenes.luau")).set_name("@modules/scenes").call(())?;
    lua.globals().set("require", lua.create_function(move |_, _: String| Ok(module.clone()))?)?;
    lua.load(include_str!("../../../tests/scenes.test.luau")).set_name("@tests/scenes.test").exec()
}

#[test]
fn the_shared_modules_pass_their_own_test() -> mlua::Result<()> {
    let lua = Lua::new();
    let mut modules = HashMap::new();
    for (name, source) in [
        ("canvas", include_str!("../../../modules/canvas.luau")),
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
