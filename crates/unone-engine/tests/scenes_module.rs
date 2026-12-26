//! modules/scenes.luau is copied into games, so no runtime test reaches it: its own test runs here, on the engine's Luau.
#[test]
fn the_scene_module_passes_its_own_test() -> mlua::Result<()> {
    let lua = mlua::Lua::new();
    let module: mlua::Table = lua.load(include_str!("../../../modules/scenes.luau")).set_name("@modules/scenes").call(())?;
    lua.globals().set("require", lua.create_function(move |_, _: String| Ok(module.clone()))?)?;
    lua.load(include_str!("../../../tests/scenes.test.luau")).set_name("@tests/scenes.test").exec()
}
