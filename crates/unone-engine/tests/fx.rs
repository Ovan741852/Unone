use serde_json::json;
use unone_engine::HostProject;

fn project(script: &str, fx: serde_json::Value) -> serde_json::Value {
    json!({
        "config": {"name": "fx-api", "entry_script": "main.luau", "systems": {"physics2d": false, "physics3d": false, "camera3d": false},
            "fx": {"up": "y", "max_pieces": 64}},
        "script": script,
        "scene": {"fx_kinds": fx}
    })
}

fn bolt() -> serde_json::Value {
    json!({
        "bolt": {"clock": "battle", "max_alive": 4, "life": 0.5, "fade": {"in": 0.05, "out": 0.1}, "then": "burst",
            "params": {"target": [0, 0, 0]},
            "parts": {"head": {"shape": {"kind": "quad", "plane": "camera"}, "size": 0.4,
                "path": {"kind": "line", "to": "$target", "arrive": 0.5}, "material": {"blend": "additive"}}}},
        "burst": {"clock": "battle", "max_alive": 4, "life": 0.4, "fade": {"in": 0, "out": 0.2},
            "parts": {"ring": {"shape": {"kind": "ring"}, "radius": {"keys": [[0, 0.1], [0.4, 2, "ease_out"]]}, "width": 0.2}}}
    })
}

fn runtime(script: &str, fx: serde_json::Value) -> Result<unone_engine::EngineRuntime, Box<unone_engine::Diagnostic>> {
    HostProject::parse(&serde_json::to_vec(&project(script, fx)).unwrap()).and_then(|p| p.into_runtime(7))
}

#[test]
fn a_script_emits_samples_and_chains_timed_effects() {
    let script = r#"local G = {}
function G.start(api)
    local id = api.fx.emit("bolt", {at = {x = 0, y = 1, z = 0}, params = {target = {x = 10, y = 1, z = 0}}})
    local half = api.fx.sample(id, 0.25)
    assert(math.abs(half.parts.head.point.x - 5) < 1e-4, "half way at half the arrival")
    -- Channels are the GPU's 32-bit numbers.
    assert(math.abs(half.parts.head.width - 0.4) < 1e-6 and half.parts.head.height == half.parts.head.width)
    assert(api.fx.sample(id).age == 0)
    for _, call in {
        function() api.fx.emit("blot", {at = {x = 0, y = 0, z = 0}}) end,
        function() api.fx.emit("bolt", {at = {x = 0, y = 0, z = 0}, params = {speed = 1}}) end,
        function() api.fx.emit("bolt", {at = {x = 0, y = 0, z = 0}, colour = 1}) end,
        function() api.fx.clock("batle", {rate = 0}) end,
    } do assert(not pcall(call)) end
    local ok, message = pcall(api.fx.emit, "blot", {at = {x = 0, y = 0, z = 0}})
    assert(string.find(tostring(message), "declared: bolt, burst", 1, true), tostring(message))
    api.observation.set("bolt", id)
end
function G.update(api, dt) end
return G"#;
    let mut runtime = runtime(script, bolt()).unwrap();
    let first = runtime.observe();
    let fx = first.fx.as_ref().expect("fx observed");
    assert_eq!(fx.kinds["bolt"].alive, 1);
    assert_eq!(fx.kinds["burst"].alive, 0);
    assert_eq!(fx.clocks["battle"], 0.0);
    for _ in 0..40 {
        runtime.tick().unwrap();
    }
    let later = runtime.observe();
    let fx = later.fx.as_ref().unwrap();
    assert_eq!(fx.kinds["bolt"].alive, 0, "a fixed life ends by itself");
    assert_eq!(fx.kinds["burst"].alive, 1, "then starts where it ended");
    for _ in 0..30 {
        runtime.tick().unwrap();
    }
    assert_eq!(runtime.observe().fx.as_ref().unwrap().kinds["burst"].alive, 0);
}

#[test]
fn a_paused_clock_holds_its_pieces() {
    let script = r#"local G = {}
function G.start(api)
    G.id = api.fx.emit("bolt", {at = {x = 0, y = 0, z = 0}, params = {target = {x = 4, y = 0, z = 0}}})
    api.fx.clock("battle", {rate = 0})
end
function G.update(api, dt)
    api.observation.set("age", api.fx.sample(G.id).age)
    api.observation.set("battle", api.fx.time("battle"))
    api.observation.set("engine", api.fx.time("engine"))
    api.observation.set("alive", api.fx.stats().alive)
end
return G"#;
    let mut runtime = runtime(script, bolt()).unwrap();
    for _ in 0..120 {
        runtime.tick().unwrap();
    }
    let observed = runtime.semantic_observations();
    assert_eq!(observed["age"], 0.0);
    assert_eq!(observed["battle"], 0.0);
    assert!(observed["engine"].as_f64().unwrap() > 1.9);
    assert_eq!(observed["alive"], 1);
}

#[test]
fn bad_kinds_fail_before_the_game_starts_and_name_the_field() {
    let mut fx = bolt();
    fx["bolt"]["parts"]["head"]["radius"] = json!(1);
    let error = runtime("return {start=function() error('must not start') end, update=function() end}", fx).err().expect("refused");
    let text = format!("{error:?}");
    assert!(text.contains("FX_KIND_INVALID"), "{text}");
    assert!(text.contains("scene.fx_kinds 'bolt': parts.head: a quad does not read \\\"radius\\\""), "{text}");
    let mut fx = bolt();
    fx["bolt"]["parts"]["head"]["alpha"] = json!({"keys": [[0, 1]], "lerp": true});
    let error = runtime("return {start=function() error('must not start') end, update=function() end}", fx).err().expect("refused");
    assert!(format!("{error:?}").contains("unknown field \\\"lerp\\\""), "{error:?}");
}

#[test]
fn effects_replay_from_a_checkpoint_to_the_same_digest() {
    let script = r#"local G = {}
function G.start(api) end
function G.update(api, dt)
    G.n = (G.n or 0) + 1
    if G.n % 7 == 0 then
        api.fx.emit("bolt", {at = {x = G.n, y = 0, z = 0}, params = {target = {x = 0, y = 0, z = G.n}}})
    end
end
return G"#;
    let mut a = runtime(script, bolt()).unwrap();
    let mut b = runtime(script, bolt()).unwrap();
    for _ in 0..90 {
        a.tick().unwrap();
        b.tick().unwrap();
    }
    assert_eq!(a.observe().fx, b.observe().fx);
    assert!(a.observe().fx.unwrap().kinds.values().any(|kind| kind.alive > 0));
}
