//! The collector gives memory back over many ticks, not in one (vendor/luau0-src/UNONE.md, "The price of sweeping").
use mlua::Lua;

/// What a tick makes, and how many times that much it may give back beyond it. At upstream's price it is about seven times.
const TICK_BYTES: usize = 200 * 1024;
const MOST: usize = 4;

#[test]
fn no_tick_gives_back_a_whole_heap() {
    let lua = Lua::new();
    // A tick makes small tables and forgets them; what the game keeps stays a tenth of them.
    let tick: mlua::Function = lua
        .load(
            r#"
        local kept = {}
        return function(made: number)
            for i = 1, made do
                local one = { i }
                if i % 10 == 0 then kept[(i * 7919) % 100000 + 1] = one end
            end
        end
    "#,
        )
        .eval()
        .unwrap();
    lua.gc_stop();
    let before = lua.used_memory();
    tick.call::<()>(1000).unwrap();
    let made = TICK_BYTES * 1000 / (lua.used_memory() - before);
    lua.gc_restart();
    let (mut most, mut collections, mut last, mut falling) = (0, 0, lua.used_memory(), false);
    for _ in 0..3000 {
        tick.call::<()>(made).unwrap();
        let now = lua.used_memory();
        most = most.max(last.saturating_sub(now));
        collections += usize::from(now < last && !falling);
        (falling, last) = (now < last, now);
    }
    assert!(collections > 5, "it collected {collections} times");
    assert!(most < MOST * TICK_BYTES, "a tick gave back {} KB more than it made", most / 1024);
}
