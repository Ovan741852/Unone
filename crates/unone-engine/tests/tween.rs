//! `api.tween` through a running game (docs/tween.md).
use serde_json::json;
use unone_engine::HostProject;

fn load(script: &str) -> Result<unone_engine::EngineRuntime, Box<unone_engine::Diagnostic>> {
    let project = json!({
        "config": {"name": "tween-api", "entry_script": "main.luau", "systems": {"physics3d": false, "camera3d": false}},
        "script": script,
        "scene": {
            "entities": [
                {"id": "card", "name": "Card", "transform": {"x": 2, "y": 1}, "sprite": {"asset": "card.png"}},
                {"id": "box", "name": "Box", "transform": {"x": 0, "y": 0}, "transform3d": {"position": {"x": 0, "y": 3, "z": 0}}},
                {"id": "ball", "name": "Ball", "transform": {"x": 0, "y": 0}, "rigidbody": {"body_type": "dynamic"}}
            ],
            "fx_kinds": {"spark": {"clock": "battle", "max_alive": 4, "life": 0.5, "fade": {"in": 0, "out": 0.1},
                "parts": {"p": {"shape": {"kind": "quad", "plane": "camera"}, "size": 1, "material": {"blend": "additive"}}}}},
            "shader_materials": {"panel": {
                "fragment": "vec4 unoneShade(vec2 uv, vec4 color){return color*glow;}",
                "uniforms": {"glow": 0.25, "tint": [1, 0.5, 0.25]}
            }}
        }
    });
    HostProject::parse(&serde_json::to_vec(&project).unwrap()).and_then(|p| p.into_runtime(7))
}

fn run(script: &str) -> unone_engine::EngineRuntime {
    load(script).unwrap_or_else(|error| panic!("{error:?}"))
}

fn ticks(runtime: &mut unone_engine::EngineRuntime, count: usize) -> unone_engine::WorldSnapshot {
    let mut last = runtime.observe();
    for _ in 0..count {
        last = runtime.tick().unwrap_or_else(|error| panic!("{error:?}"));
    }
    last
}

#[test]
fn one_timeline_moves_an_entity_a_uniform_and_values_and_passes_its_marks() {
    let mut runtime = run(r#"
local G = {frame = 0, thuds = {}}
function G.start(api)
    api.tween.play("door", {
        entities = {card = {x = {{0, -4}, {0.5, 6}}, opacity = {{0.25, 0}}}},
        uniforms = {panel = {glow = {{0.5, 1}}}},
        values = {count = {{0.25, 0}, {0.5, 100, "ease_in"}}},
        marks = {open = 0, half = 0.25, thud = 0.5},
    })
end
function G.update(api)
    G.frame += 1
    for _, mark in {"open", "half", "thud"} do
        if api.tween.passed("door", mark) then table.insert(G.thuds, `{mark}@{G.frame}`) end
    end
    api.observation.set("count", api.tween.value("door", "count"))
    api.observation.set("playing", api.tween.isPlaying("door"))
    api.observation.set("marks", table.concat(G.thuds, " "))
end
return G"#);
    let first = runtime.observe();
    assert_eq!(first.entities["card"].transform.x, -4.0, "it stands at second 0 from the start");
    assert_eq!(first.entities["card"].sprite.as_ref().unwrap().opacity, 1.0, "a later first key starts from where it is");
    // Update 16 is the one that sees second 0.25.
    let half = ticks(&mut runtime, 16);
    assert!((half.entities["card"].transform.x - 1.0).abs() < 1e-6, "{}", half.entities["card"].transform.x);
    assert!(half.entities["card"].sprite.as_ref().unwrap().opacity.abs() < 1e-6);
    assert_eq!(half.tweens.as_ref().unwrap().playing, 1);
    let end = ticks(&mut runtime, 15);
    assert_eq!(end.entities["card"].transform.x, 6.0);
    assert_eq!(serde_json::to_value(&end.shader_materials["panel"].uniforms["glow"]).unwrap(), json!(1.0));
    let seen = runtime.semantic_observations();
    assert_eq!(seen["count"], 100.0);
    assert_eq!(seen["playing"], false);
    assert_eq!(seen["marks"], "open@1 half@16 thud@31");
    let later = ticks(&mut runtime, 60);
    assert_eq!(runtime.semantic_observations()["marks"], "open@1 half@16 thud@31", "a mark passes once");
    assert_eq!(runtime.semantic_observations()["count"], 100.0, "its last values stay readable");
    let tweens = later.tweens.as_ref().unwrap();
    assert_eq!((tweens.playing, tweens.held), (0, 1));
}

#[test]
fn to_goes_from_where_the_entity_is_and_a_newer_tween_takes_over() {
    let mut runtime = run(r#"
local G = {frame = 0}
function G.start(api)
    G.first = api.tween.to("card", {x = 12, y = 11}, 1, {ease = "linear"})
end
function G.update(api)
    G.frame += 1
    if G.frame == 31 then api.tween.to("card", {x = 2}, 0.5, {ease = "linear", name = "back"}) end
    api.observation.set("first", G.first)
    api.observation.set("taken", api.tween.stats().taken)
    api.observation.set("kept", #api.tween.list())
end
return G"#);
    let half = ticks(&mut runtime, 31);
    assert!((half.entities["card"].transform.x - 7.0).abs() < 1e-6);
    let mixed = ticks(&mut runtime, 15);
    assert!((mixed.entities["card"].transform.x - 4.5).abs() < 1e-6, "{}", mixed.entities["card"].transform.x);
    assert!((mixed.entities["card"].transform.y - 8.5).abs() < 1e-6, "the older one keeps what it was not asked for");
    assert_eq!(runtime.semantic_observations()["first"], "to:1");
    assert_eq!(runtime.semantic_observations()["taken"], 1);
    let end = ticks(&mut runtime, 40);
    assert_eq!((end.entities["card"].transform.x, end.entities["card"].transform.y), (2.0, 11.0));
    assert_eq!(runtime.semantic_observations()["kept"], 0, "a tween nothing can read is forgotten at its end");
    assert!(end.tweens.is_none());
}

#[test]
fn clocks_pause_and_slow_tweens_and_effects_together() {
    let mut runtime = run(r#"
local G = {frame = 0}
function G.start(api)
    api.tween.clock("menu", {rate = 1})
    api.tween.play("hit", {clock = "battle", values = {v = {{0, 0}, {10, 10}}}})
    api.tween.play("menu", {clock = "menu", values = {v = {{0, 0}, {10, 10}}}})
    api.tween.clock("battle", {rate = 0.5})
end
function G.update(api)
    G.frame += 1
    if G.frame == 61 then api.fx.clock("battle", {rate = 0}) end
    api.observation.set("hit", api.tween.value("hit", "v"))
    api.observation.set("fx", api.fx.time("battle"))
    api.observation.set("menu", api.tween.value("menu", "v"))
end
return G"#);
    ticks(&mut runtime, 121);
    let seen = runtime.semantic_observations();
    let near = |name: &str, value: f64| assert!((seen[name].as_f64().unwrap() - value).abs() < 1e-6, "{name}: {}", seen[name]);
    near("hit", 0.5);
    near("fx", 0.5);
    near("menu", 2.0);
}

#[test]
fn loops_come_round_and_pass_their_marks_each_time() {
    let mut runtime = run(r#"
local G = {beats = 0, turns = 0, least = 9, most = -9}
function G.start(api)
    api.tween.play("beat", {loop = "repeat", values = {v = {{0, 0}, {0.5, 1}}}, marks = {beat = 0.25}})
    api.tween.play("sway", {loop = "mirror", values = {v = {{0, -1}, {0.5, 1, "smooth"}}}, marks = {turn = 0.5}})
end
function G.update(api)
    if api.tween.passed("beat", "beat") then G.beats += 1 end
    if api.tween.passed("sway", "turn") then G.turns += 1 end
    local v = api.tween.value("sway", "v")
    G.least, G.most = math.min(G.least, v), math.max(G.most, v)
    api.observation.set("beats", G.beats)
    api.observation.set("turns", G.turns)
    api.observation.set("range", {G.least, G.most})
    api.observation.set("beat", api.tween.value("beat", "v"))
end
return G"#);
    ticks(&mut runtime, 60 * 5 + 1);
    let seen = runtime.semantic_observations();
    assert_eq!(seen["beats"], 10);
    assert_eq!(seen["turns"], 5);
    assert!((seen["range"][0].as_f64().unwrap() + 1.0).abs() < 1e-6 && (seen["range"][1].as_f64().unwrap() - 1.0).abs() < 1e-6);
    let beat = seen["beat"].as_f64().unwrap();
    assert!(!(1e-6..=1.0 - 1e-6).contains(&beat), "five seconds are ten whole beats: {beat}");
}

#[test]
fn stop_finish_and_seek() {
    run(r#"
local G = {}
function G.start(api)
    local t = api.tween
    t.play("a", {entities = {card = {x = {{0, 0}, {1, 10}}}}, values = {v = {{0, 0}, {1, 1}}}, marks = {m = 0.9}})
    assert(t.seek("a", 0.5) and t.value("a", "v") == 0.5 and t.time("a") == 0.5)
    assert(api.entity.getPosition("card").x == 5)
    assert(t.finish("a") and t.value("a", "v") == 1 and not t.isPlaying("a") and not t.passed("a", "m"))
    assert(api.entity.getPosition("card").x == 10)
    assert(not t.finish("a"), "it has ended")
    assert(t.seek("a", 0.5) and t.isPlaying("a"), "and plays again from a second before its end")
    assert(t.stop("a") and not t.stop("a") and not t.finish("a") and not t.seek("a", 0))
    assert(api.entity.getPosition("card").x == 5, "stopping leaves it there")
    assert(t.values("a") == nil and t.time("a") == nil and t.value("a", "v", 7) == 7)
    t.play("b", {loop = "mirror", values = {v = {{0, 0}, {1, 1}}}})
    assert(t.finish("b") and t.value("b", "v") == 1 and not t.isPlaying("b"))
    t.to("box", {y = 5, scale = 0, rotation_y = 1}, 0)
    local box = api.entity.getTransform3D("box")
    assert(box.position.y == 5 and box.rotation.y == 1 and box.scale.x > 0 and box.scale.x < 0.001)
    local row = t.list()[1]
    assert(row.name == "b" and not row.playing and row.values[1] == "v" and #row.drives == 0)
end
function G.update(api) end
return G"#);
}

#[test]
fn mistakes_name_the_tween_the_key_and_what_there_is() {
    run(r#"
local G = {}
function G.start(api)
    local t = api.tween
    local function refuses(code, says, call, ...)
        local ok, message = pcall(call, ...)
        assert(not ok, says)
        message = tostring(message)
        assert(string.find(message, code, 1, true) and string.find(message, says, 1, true), message)
    end
    local line = {{0, 0}, {1, 1}}
    refuses("TWEEN_INVALID", "values.v key 2: \"easy\" is not an ease; use linear", t.play, "a", {values = {v = {{0, 0}, {1, 1, "easy"}}}})
    refuses("TWEEN_INVALID", "values.v is a list of keys", t.play, "a", {values = {v = {0, 1}}})
    refuses("TWEEN_INVALID", "values.v: key times go up, but 0.5 comes after 1", t.play, "a", {values = {v = {{1, 0}, {0.5, 1}}}})
    refuses("TWEEN_INVALID", "a tween has 1 to", t.play, "a", {})
    refuses("TWEEN_INVALID", "loop is \"repeat\" or \"mirror\"", t.play, "a", {loop = "yoyo", values = {v = line}})
    refuses("TWEEN_INVALID", "a loop needs", t.play, "a", {loop = "repeat", values = {v = {{0, 0}}}})
    refuses("OPTION_UNKNOWN_FIELD", "value", t.play, "a", {value = {v = line}})
    refuses("TWEEN_TARGET_UNKNOWN", "entity \"cord\" does not exist", t.play, "a", {entities = {cord = {x = line}}})
    refuses("TWEEN_INVALID", "no \"z\" on a 2D entity; it has x, y", t.play, "a", {entities = {card = {z = line}}})
    refuses("TWEEN_INVALID", "no \"rotation\" on a Transform3D entity", t.to, "box", {rotation = 1}, 1)
    refuses("TWEEN_INVALID", "it has no sprite, so no opacity", t.to, "box", {opacity = 1}, 1)
    refuses("TWEEN_INVALID", "drives card.scale_x twice", t.play, "a", {entities = {card = {scale = line, scale_x = line}}})
    refuses("TWEEN_PHYSICS", "physics moves \"ball\"", t.to, "ball", {x = 1}, 1)
    refuses("TWEEN_TARGET_UNKNOWN", "\"panel\" declares no uniform \"shine\"", t.play, "a", {uniforms = {panel = {shine = line}}})
    refuses("TWEEN_CLOCK_UNKNOWN", "clocks: engine, battle. Make it with", t.play, "a", {clock = "batle", values = {v = line}})
    refuses("TWEEN_INVALID", "\"engine\" is simulation time", t.clock, "engine", {rate = 0})
    refuses("TWEEN_UNKNOWN", "no tween \"a\" is kept", t.value, "a", "v")
    t.play("a", {values = {v = line}, marks = {m = 1}})
    refuses("TWEEN_VALUE_UNKNOWN", "\"a\" has no value \"w\"; it has: v", t.value, "a", "w")
    refuses("TWEEN_VALUE_UNKNOWN", "it has: v", t.value, "a", "w", 0)
    refuses("TWEEN_MARK_UNKNOWN", "it has: m", t.passed, "a", "n")
    refuses("TWEEN_UNKNOWN", "there is: a", t.value, "b", "v")
    -- A refused play leaves the one that is there.
    refuses("TWEEN_INVALID", "1 to 64 keys", t.play, "a", {values = {v = {}}})
    assert(t.isPlaying("a"))
end
function G.update(api) end
return G"#);
}

#[test]
fn what_goes_away_and_what_piles_up_is_counted_and_traced_once() {
    let mut runtime = run(r#"
local G = {frame = 0}
function G.start(api)
    api.tween.to("card", {x = 9}, 1)
    api.tween.to("box", {x = 9}, 1)
end
function G.update(api)
    G.frame += 1
    if G.frame == 5 then
        api.entity.despawn("card")
        api.entity.despawn("box")
        for i = 1, 1200 do
            api.tween.play("shot" .. i, {values = {v = {{0, i}}}})
            api.tween.finish("shot" .. i)
        end
        assert(api.tween.value("shot1200", "v") == 1200)
        assert(api.tween.value("shot1", "v", -1) == -1)
        for i = 1, 1200 do api.tween.stop("shot" .. i) end
    end
    if G.frame == 8 then
        api.tween.play("once", {hold = false, values = {v = {{0, 1}, {0.05, 2}}}})
    end
    if G.frame == 20 then
        assert(api.tween.values("once") == nil, "hold = false forgets it")
        G.stats = api.tween.stats()
        api.observation.set("stats", G.stats)
    end
end
return G"#);
    let report = runtime.run(20, 7).value.expect("runs");
    let stats = &runtime.semantic_observations()["stats"];
    assert_eq!(stats["lost"], 2);
    // Two were playing when 1200 came.
    assert_eq!(stats["dropped"], 1200 - (1024 - 2));
    assert_eq!(stats["max"], 1024);
    let warnings: Vec<_> =
        report.trace.iter().filter(|event| event.event == "tween_warning").map(|event| event.details.to_string()).collect();
    assert_eq!(warnings.len(), 2, "{warnings:?}");
    assert!(warnings.iter().any(|w| w.contains("TWEEN_TARGET_GONE: card.x")), "{warnings:?}");
    assert!(warnings.iter().any(|w| w.contains("TWEEN_DROPPED")), "{warnings:?}");
}

#[test]
fn tweens_replay_from_a_checkpoint_and_show_in_the_performance_report() {
    let script = r#"
local G = {}
function G.start(api) end
function G.update(api, dt)
    G.n = (G.n or 0) + 1
    if G.n % 20 == 1 then api.tween.to("card", {x = G.n, rotation = -G.n / 10, scale = 1 + G.n / 50}, 0.7, {ease = "spring"}) end
    if G.n % 45 == 1 then api.tween.play("wobble", {loop = "mirror", values = {a = {{0, 0}, {0.21, 1, "bounce"}}}}) end
    api.observation.set("a", api.tween.value("wobble", "a"))
end
return G"#;
    let digest = |snapshot: &unone_engine::WorldSnapshot| serde_json::to_string(snapshot).unwrap();
    let mut a = run(script);
    let mut b = run(script);
    for _ in 0..200 {
        assert_eq!(digest(&a.tick().unwrap()), digest(&b.tick().unwrap()));
    }
    let report = a.run(1, 7).value.expect("runs").performance;
    assert!(report.counts.tweens >= 1);
    assert!(report.spans.iter().any(|span| span.name == "engine.tween" && span.calls >= 199), "{:?}", report.spans);
}

/// The guide's timeline, as printed, plays; and every ease it names exists.
#[test]
fn the_guide_plays() {
    let guide = include_str!("../../../docs/tween.md").replace("\r\n", "\n");
    let blocks: Vec<&str> = guide.split("```luau\n").skip(1).map(|rest| rest.split("```").next().unwrap()).collect();
    assert!(blocks.len() >= 4);
    let script = format!(
        r#"
local G = {{seen = {{}}}}
local slot, prize = {{x = 1, y = 2}}, 30
local drawShade, drawCount = function() end, function(n) G.count = n end
function G.start(api)
    local real = api
    api = {{tween = real.tween, input = real.input, audio = {{play = function(name) table.insert(G.seen, name) end}}}}
    G.api = api
    local card, chest = "card", "chest"
    {to}
    {timeline}
    {clocks}
end
function G.update(real)
    local api = G.api
    {read}
    real.observation.set("count", G.count)
    real.observation.set("seen", #G.seen)
end
return G"#,
        to = blocks[0],
        timeline = blocks[1].replace("chest = {", "box = {").replace("sunburst = {strength", "panel = {glow"),
        read = blocks[2],
        clocks = blocks[3],
    );
    let mut runtime = run(&script);
    ticks(&mut runtime, 150);
    assert_eq!(runtime.semantic_observations()["count"], 30.0);
    assert_eq!(runtime.semantic_observations()["seen"], 1);
    let eases = guide.split("## Eases").nth(1).unwrap().split("## ").next().unwrap();
    for ease in ["linear", "smooth", "ease_in", "ease_out", "ease_in_out", "ease_back", "anticipate", "spring", "bounce", "arch", "step"] {
        assert!(eases.contains(&format!("`{ease}`")), "{ease}");
    }
}
