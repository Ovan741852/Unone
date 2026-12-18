use super::*;
use crate::Vec3;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::f64::consts::{FRAC_PI_2, PI};

fn kinds(value: Value) -> BTreeMap<String, FxKind> {
    serde_json::from_value(value).expect("kinds parse")
}

fn world(value: Value) -> FxWorld {
    let mut world = FxWorld::default();
    world.set_kinds(kinds(value), &BTreeMap::new());
    world
}

fn compile_error(value: Value) -> String {
    compile(&kinds(value), &BTreeMap::new()).expect_err("refused")
}

fn parse_error(value: Value) -> String {
    serde_json::from_value::<BTreeMap<String, FxKind>>(value).expect_err("refused").to_string()
}

fn at(x: f64, y: f64, z: f64) -> FxInputs {
    FxInputs { at: Some(Vec3 { x, y, z }), ..Default::default() }
}

fn step(world: &mut FxWorld, seconds: f64) {
    for _ in 0..(seconds * 60.0).round() as usize {
        world.advance(1.0 / 60.0);
    }
}

fn one(part: Value) -> Value {
    json!({"k": {"clock": "engine", "max_alive": 8, "life": 1.0, "fade": {"in": 0, "out": 0}, "parts": {"p": part}}})
}

fn sample(world: &FxWorld, id: &str, age: f64) -> FxSample {
    world.sample(id, Some(age)).expect("sample").expect("alive")
}

fn point(world: &FxWorld, id: &str, age: f64) -> Vec3 {
    sample(world, id, age).parts["p"].0
}

fn channel(world: &FxWorld, id: &str, age: f64, name: &str) -> f64 {
    sample(world, id, age).parts["p"].1[name]
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-4
}

fn near(a: Vec3, b: Vec3) -> bool {
    close(a.x, b.x) && close(a.y, b.y) && close(a.z, b.z)
}

#[test]
fn a_line_reaches_a_parameter_point_at_its_arrival() {
    let mut w = world(json!({"bolt": {
        "clock": "engine", "max_alive": 4, "life": 1.0, "fade": {"in": 0, "out": 0},
        "params": {"target": [0, 0, 0]},
        "parts": {"p": {"shape": {"kind": "quad", "plane": "camera"}, "path": {"kind": "line", "to": "$target", "arrive": 0.5}}}
    }}));
    let mut inputs = at(0.0, 0.0, 0.0);
    inputs.params = vec![("target".into(), vec![10.0, 0.0, 0.0])];
    let id = w.emit("bolt", &inputs).unwrap();
    assert!(near(point(&w, &id, 0.25), Vec3 { x: 5.0, y: 0.0, z: 0.0 }));
    assert!(near(point(&w, &id, 0.75), Vec3 { x: 10.0, y: 0.0, z: 0.0 }));
}

#[test]
fn relative_points_turn_with_facing_about_the_projects_up() {
    let kind = one(json!({"shape": {"kind": "quad", "plane": "camera"}, "offset": {"forward": 2, "up": 1}}));
    let mut w = world(kind.clone());
    let mut inputs = at(1.0, 0.0, 0.0);
    inputs.facing = Some(FRAC_PI_2);
    let id = w.emit("k", &inputs).unwrap();
    // y up: a quarter turn anticlockwise seen from above takes +x to -z.
    assert!(near(point(&w, &id, 0.0), Vec3 { x: 1.0, y: 1.0, z: -2.0 }));
    let mut w = FxWorld::default();
    w.settings.up = FxUp::Z;
    w.set_kinds(kinds(kind), &BTreeMap::new());
    let id = w.emit("k", &inputs).unwrap();
    assert!(near(point(&w, &id, 0.0), Vec3 { x: 1.0, y: 2.0, z: 1.0 }));
}

#[test]
fn polar_points_measure_their_angle_from_the_facing() {
    let mut w = world(one(json!({"shape": {"kind": "quad", "plane": "camera"}, "offset": {"angle": FRAC_PI_2, "distance": 3}})));
    let id = w.emit("k", &at(0.0, 0.0, 0.0)).unwrap();
    // Facing 0 with y up: left is -z.
    assert!(near(point(&w, &id, 0.0), Vec3 { x: 0.0, y: 0.0, z: -3.0 }));
}

#[test]
fn keys_ease_between_ages_and_hold_past_the_last() {
    let mut w = world(one(json!({"shape": {"kind": "quad", "plane": "camera"},
        "alpha": {"keys": [[0, 0], [0.2, 1], [1, 0, "ease_in"]]}})));
    let id = w.emit("k", &at(0.0, 0.0, 0.0)).unwrap();
    assert!(close(channel(&w, &id, 0.1, "alpha"), 0.5));
    assert!(close(channel(&w, &id, 0.6, "alpha"), 0.875));
    assert!(close(channel(&w, &id, 0.2, "alpha"), 1.0));
}

#[test]
fn looped_keys_repeat_and_waves_add() {
    let mut w = world(one(json!({"shape": {"kind": "quad", "plane": "camera"},
        "width": {"keys": [[0, 0], [0.5, 1]], "loop": 0.5},
        "height": {"value": 1, "wave": {"amount": 0.5, "period": 1}}})));
    let id = w.emit("k", &at(0.0, 0.0, 0.0)).unwrap();
    assert!(close(channel(&w, &id, 0.75, "width"), 0.5));
    assert!(close(channel(&w, &id, 0.25, "height"), 1.5));
}

#[test]
fn speed_grows_with_age() {
    let mut w = world(one(json!({"shape": {"kind": "quad", "plane": "camera"}, "spin": {"speed": 2}})));
    let id = w.emit("k", &at(0.0, 0.0, 0.0)).unwrap();
    assert!(close(channel(&w, &id, 0.75, "spin"), 1.5));
}

#[test]
fn random_values_follow_the_seed_and_stay_in_range() {
    let mut w = world(one(json!({"shape": {"kind": "quad", "plane": "camera"}, "size": {"random": [1, 2]}})));
    let seeded = |seed| FxInputs { seed: Some(seed), ..at(0.0, 0.0, 0.0) };
    let a = w.emit("k", &seeded(7)).unwrap();
    let b = w.emit("k", &seeded(7)).unwrap();
    let c = w.emit("k", &seeded(8)).unwrap();
    let width = |id: &str| channel(&w, id, 0.0, "width");
    assert_eq!(width(&a), width(&b));
    assert_ne!(width(&a), width(&c));
    assert!((1.0..=2.0).contains(&width(&a)));
    // size sets width and height alike.
    assert_eq!(width(&a), channel(&w, &a, 0.0, "height"));
}

#[test]
fn birth_and_death_fade_and_finish_shortens_the_death() {
    let mut w = world(json!({"k": {"clock": "engine", "max_alive": 4, "life": 2.0, "fade": {"in": 0.5, "out": 0.5},
        "parts": {"p": {"shape": {"kind": "quad", "plane": "camera"}}}}}));
    let id = w.emit("k", &at(0.0, 0.0, 0.0)).unwrap();
    assert!(close(sample(&w, &id, 0.25).fade, 0.5));
    assert!(close(sample(&w, &id, 1.0).fade, 1.0));
    assert!(close(sample(&w, &id, 1.75).fade, 0.5));
    assert_eq!(sample(&w, &id, 0.0).ended_at, Some(2.0));
    step(&mut w, 0.5);
    assert!(w.finish(&id));
    let finished = sample(&w, &id, 0.75);
    assert_eq!(finished.ended_at.map(|end| (end * 1e6).round() / 1e6), Some(1.0));
    assert!(close(finished.fade, 0.5));
    step(&mut w, 0.5);
    assert!(w.sample(&id, None).unwrap().is_none(), "gone once its death fade ends");
}

#[test]
fn a_held_piece_lasts_until_finished_then_fades_out() {
    let mut w = world(json!({"k": {"clock": "engine", "max_alive": 4, "life": "held", "fade": {"in": 0, "out": 0.4},
        "parts": {"p": {"shape": {"kind": "ring"}}}}}));
    let id = w.emit("k", &at(0.0, 0.0, 0.0)).unwrap();
    step(&mut w, 30.0);
    assert_eq!(sample(&w, &id, 30.0).ended_at, None);
    w.finish(&id);
    step(&mut w, 0.2);
    assert!(w.sample(&id, None).unwrap().is_some());
    step(&mut w, 0.25);
    assert!(w.sample(&id, None).unwrap().is_none());
    assert!(!w.finish(&id), "an ended id is ignored");
}

#[test]
fn then_follows_only_a_natural_end_and_keeps_shared_parameters() {
    let mut w = world(json!({
        "fly": {"clock": "engine", "max_alive": 4, "life": 0.5, "fade": {"in": 0, "out": 0}, "then": "burst",
            "params": {"power": 1}, "parts": {"p": {"shape": {"kind": "quad", "plane": "camera"}}}},
        "burst": {"clock": "engine", "max_alive": 4, "life": 1.0, "fade": {"in": 0, "out": 0},
            "params": {"power": 0}, "parts": {"p": {"shape": {"kind": "ring"}, "radius": "$power"}}}
    }));
    let mut inputs = at(3.0, 0.0, 0.0);
    inputs.params = vec![("power".into(), vec![4.0])];
    w.emit("fly", &inputs).unwrap();
    let stopped = w.emit("fly", &inputs).unwrap();
    w.finish(&stopped);
    step(&mut w, 0.55);
    assert_eq!(w.stats()["by_kind"]["burst"]["alive"], 1);
    assert_eq!(w.stats()["by_kind"]["fly"]["alive"], 0);
    let burst = w.observed();
    assert_eq!(burst["burst"].0, 1);
    let id = "fx:0:1".to_string();
    let sampled = w.sample(&id, Some(0.0)).unwrap().expect("the burst took the first slot again");
    assert_eq!(sampled.parts["p"].1["radius"], 4.0);
    assert!(near(sampled.parts["p"].0, Vec3 { x: 3.0, y: 0.0, z: 0.0 }));
}

#[test]
fn a_full_kind_stops_its_oldest_and_warns_once() {
    let mut w = world(json!({"k": {"clock": "engine", "max_alive": 2, "life": 1.0, "fade": {"in": 0, "out": 0},
        "parts": {"p": {"shape": {"kind": "disc"}}}}}));
    let first = w.emit("k", &at(0.0, 0.0, 0.0)).unwrap();
    w.emit("k", &at(0.0, 0.0, 0.0)).unwrap();
    w.emit("k", &at(0.0, 0.0, 0.0)).unwrap();
    assert!(w.sample(&first, None).unwrap().is_none());
    assert_eq!(w.stats()["dropped"], 1);
    let warnings = w.take_warnings();
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].contains("max_alive 2"), "{}", warnings[0]);
    w.emit("k", &at(0.0, 0.0, 0.0)).unwrap();
    assert_eq!(w.stats()["dropped"], 2);
    assert!(w.take_warnings().is_empty());
    assert_eq!(w.alive(), 2);
}

#[test]
fn the_world_limit_stops_the_oldest_piece_of_any_kind() {
    let mut w = FxWorld::default();
    w.settings.max_pieces = std::num::NonZeroU32::new(2).unwrap();
    w.set_kinds(
        kinds(json!({
            "a": {"clock": "engine", "max_alive": 8, "life": 1.0, "fade": {"in": 0, "out": 0}, "parts": {"p": {"shape": {"kind": "disc"}}}},
            "b": {"clock": "engine", "max_alive": 8, "life": 1.0, "fade": {"in": 0, "out": 0}, "parts": {"p": {"shape": {"kind": "disc"}}}}
        })),
        &BTreeMap::new(),
    );
    let oldest = w.emit("b", &at(0.0, 0.0, 0.0)).unwrap();
    w.emit("a", &at(0.0, 0.0, 0.0)).unwrap();
    w.emit("a", &at(0.0, 0.0, 0.0)).unwrap();
    assert!(w.sample(&oldest, None).unwrap().is_none());
    assert_eq!(w.alive(), 2);
    assert!(w.take_warnings()[0].contains("fx.max_pieces 2"));
}

#[test]
fn a_named_clock_pauses_and_can_be_set() {
    let mut w = world(json!({"k": {"clock": "battle", "max_alive": 2, "life": "held", "fade": {"in": 0, "out": 0},
        "parts": {"p": {"shape": {"kind": "disc"}}}}}));
    let id = w.emit("k", &at(0.0, 0.0, 0.0)).unwrap();
    w.set_clock("battle", Some(0.0), None).unwrap();
    step(&mut w, 1.0);
    assert_eq!(w.sample(&id, None).unwrap().unwrap().age, 0.0);
    assert!(close(w.time("engine").unwrap(), 1.0));
    w.set_clock("battle", Some(2.0), Some(5.0)).unwrap();
    step(&mut w, 0.5);
    assert!(close(w.time("battle").unwrap(), 6.0));
    assert!(close(w.sample(&id, None).unwrap().unwrap().age, 6.0));
    let unknown = w.set_clock("batle", Some(1.0), None).unwrap_err();
    assert!(unknown.contains("FX_CLOCK_UNKNOWN") && unknown.contains("battle"), "{unknown}");
}

#[test]
fn fall_and_circle_paths() {
    let mut w = world(one(json!({"shape": {"kind": "quad", "plane": "camera"},
        "path": {"kind": "fall", "velocity": {"forward": 1}, "gravity": 10}})));
    let id = w.emit("k", &at(0.0, 0.0, 0.0)).unwrap();
    assert!(near(point(&w, &id, 1.0), Vec3 { x: 1.0, y: -5.0, z: 0.0 }));
    let mut w = world(one(json!({"shape": {"kind": "quad", "plane": "camera"},
        "path": {"kind": "circle", "radius": 2, "angle": {"speed": PI}}})));
    let id = w.emit("k", &at(1.0, 0.0, 0.0)).unwrap();
    assert!(near(point(&w, &id, 0.0), Vec3 { x: 3.0, y: 0.0, z: 0.0 }));
    assert!(near(point(&w, &id, 0.5), Vec3 { x: 1.0, y: 0.0, z: -2.0 }));
}

#[test]
fn throw_lands_on_its_target_after_rising() {
    let mut w = world(one(json!({"shape": {"kind": "quad", "plane": "camera"},
        "path": {"kind": "throw", "to": {"forward": 4}, "arrive": 1, "height": 2}})));
    let id = w.emit("k", &at(0.0, 0.0, 0.0)).unwrap();
    assert!(near(point(&w, &id, 0.5), Vec3 { x: 2.0, y: 2.0, z: 0.0 }));
    assert!(near(point(&w, &id, 1.0), Vec3 { x: 4.0, y: 0.0, z: 0.0 }));
}

#[test]
fn piece_space_follows_updates_and_world_space_stays_where_it_was_born() {
    let mut w = world(json!({"k": {"clock": "engine", "max_alive": 2, "life": "held", "fade": {"in": 0, "out": 0},
    "parts": {
        "piece": {"shape": {"kind": "disc"}},
        "ground": {"shape": {"kind": "disc"}, "space": "world"}
    }}}));
    let id = w.emit("k", &at(0.0, 0.0, 0.0)).unwrap();
    assert!(w.update(&id, &at(5.0, 0.0, 0.0)).unwrap());
    let sampled = w.sample(&id, None).unwrap().unwrap();
    assert!(near(sampled.parts["piece"].0, Vec3 { x: 5.0, y: 0.0, z: 0.0 }));
    assert!(near(sampled.parts["ground"].0, Vec3 { x: 0.0, y: 0.0, z: 0.0 }));
    assert!(!w.update("fx:9:0", &at(1.0, 0.0, 0.0)).unwrap(), "an unknown id is ignored");
}

#[test]
fn observations_change_with_inputs_not_with_age() {
    let mut w = world(one(json!({"shape": {"kind": "quad", "plane": "camera"}, "alpha": {"keys": [[0, 1], [1, 0]]}})));
    let id = w.emit("k", &at(0.0, 0.0, 0.0)).unwrap();
    let before = w.observed();
    let revision = w.revision;
    step(&mut w, 0.25);
    assert_eq!(w.observed(), before);
    assert_eq!(w.revision, revision, "a piece that is not moved writes nothing as it ages");
    w.update(&id, &at(1.0, 0.0, 0.0)).unwrap();
    assert_ne!(w.observed()["k"].1, before["k"].1);
    let observation = w.observation().unwrap();
    assert_eq!(observation.kinds["k"].alive, 1);
    assert!(observation.clocks.contains_key("engine"));
}

#[test]
fn a_moved_trail_keeps_a_record_of_where_it_went() {
    let mut w = world(one(json!({"shape": {"kind": "ribbon", "stations": 8, "source": "trail"}, "length": 0.3})));
    let id = w.emit("k", &at(0.0, 0.0, 0.0)).unwrap();
    assert!(w.record_rows.is_empty(), "an unmoved trail is computed from its path");
    step(&mut w, 0.1);
    w.update(&id, &at(1.0, 0.0, 0.0)).unwrap();
    step(&mut w, 0.1);
    let slot = 0;
    let length = w.rows[slot * layout::ROW_FLOATS + 19];
    assert!(length >= 3.0, "the birth place, the place when moved, then one per frame: {length}");
    assert_eq!(w.rows[slot * layout::ROW_FLOATS + 18], 0.0);
}

#[test]
fn emits_check_their_inputs() {
    let mut w = world(json!({"k": {"clock": "engine", "max_alive": 2, "life": "$seconds", "fade": {"in": 0, "out": 0},
        "params": {"seconds": 1, "target": [0, 0, 0]},
        "parts": {"p": {"shape": {"kind": "disc"}}}}}));
    let mut inputs = at(0.0, 0.0, 0.0);
    inputs.params = vec![("speed".into(), vec![1.0])];
    let error = w.emit("k", &inputs).unwrap_err();
    assert!(error.contains("\"speed\" is not a parameter") && error.contains("seconds, target"), "{error}");
    inputs.params = vec![("target".into(), vec![1.0])];
    assert!(w.emit("k", &inputs).unwrap_err().contains("is a Vec3"));
    inputs.params = vec![("seconds".into(), vec![0.0])];
    assert!(w.emit("k", &inputs).unwrap_err().contains("above 0"));
    let error = w.emit("kk", &at(0.0, 0.0, 0.0)).unwrap_err();
    assert!(error.starts_with("FX_KIND_UNKNOWN") && error.contains("declared: k"), "{error}");
    inputs.params = vec![("seconds".into(), vec![2.0])];
    let id = w.emit("k", &inputs).unwrap();
    assert_eq!(sample(&w, &id, 0.0).ended_at, Some(2.0));
}

#[test]
fn kinds_explain_what_is_wrong() {
    let quad = json!({"kind": "quad", "plane": "camera"});
    let error = compile_error(one(json!({"shape": quad, "radius": 1})));
    assert!(error.contains("a quad does not read \"radius\"; radius is read by ring and disc"), "{error}");
    let error = compile_error(one(json!({"shape": quad, "frame": 1})));
    assert!(error.contains("sheet"), "{error}");
    let error = compile_error(one(json!({"shape": quad, "alpha": {"keys": [[0, 1], [2, 0]]}})));
    assert!(error.contains("not shares of life"), "{error}");
    let error = compile_error(one(json!({"shape": quad, "alpha": "$fade"})));
    assert!(error.contains("\"$fade\" is not a parameter of this kind"), "{error}");
    let error = compile_error(one(json!({"shape": {"kind": "ribbon", "stations": 8, "source": "span"}})));
    assert!(error.contains("give it a point such as \"$target\""), "{error}");
    let error = compile_error(one(json!({"shape": quad, "size": 1, "width": 2})));
    assert!(error.contains("not both"), "{error}");
    let error = compile_error(json!({"k": {"clock": "engine", "max_alive": 2, "life": "held", "fade": {"in": 0, "out": 0},
        "then": "k", "parts": {"p": {"shape": quad}}}}));
    assert!(error.contains("\"then\" follows a fixed life"), "{error}");
    assert!(error.starts_with("scene.fx_kinds 'k'"), "{error}");
    let error = compile_error(one(json!({"shape": quad, "material": {"shader": "glow"}})));
    assert!(error.contains("not in scene.shader_materials"), "{error}");
}

#[test]
fn channels_and_points_say_what_they_accept() {
    let quad = json!({"kind": "quad", "plane": "camera"});
    let error = parse_error(one(json!({"shape": quad, "alpha": "fade"})));
    assert!(error.contains("write \"$name\""), "{error}");
    let error = parse_error(one(json!({"shape": quad, "alpha": {"keys": [[0.5, 1], [0.2, 0]]}})));
    assert!(error.contains("must not go down"), "{error}");
    let error = parse_error(one(json!({"shape": quad, "offset": {"x": 1}})));
    assert!(error.contains("up axis is the project's"), "{error}");
    let error = parse_error(one(json!({"shape": quad, "alpha": {"value": 1, "wave": {"amount": 1, "period": 0}}})));
    assert!(error.contains("above 0"), "{error}");
}

#[test]
fn kinds_round_trip_through_json() {
    let source = json!({"bolt": {"clock": "battle", "max_alive": 64, "life": 0.6, "fade": {"in": 0.05, "out": 0.2},
    "params": {"target": [0, 0, 0], "power": 1},
    "parts": {
        "head": {"shape": {"kind": "quad", "plane": "camera"}, "path": {"kind": "line", "to": "$target", "arrive": 0.4, "ease": "ease_in"},
            "size": {"keys": [[0, 0.2], [0.4, "$power", "ease_out"]]}, "color": [2, 1.4, 0.6], "material": {"blend": "additive"}},
        "trail": {"shape": {"kind": "ribbon", "stations": 12, "source": "trail"}, "path": {"kind": "line", "to": "$target", "arrive": 0.4, "ease": "ease_in"},
            "length": 0.25, "width": {"value": 0.3, "over_length": [[0, 1], [1, 0]]}}
    }}});
    let parsed = kinds(source.clone());
    let written = serde_json::to_value(&parsed).unwrap();
    assert_eq!(kinds(written.clone()), parsed);
    assert_eq!(written["bolt"]["parts"]["head"]["material"], json!({"blend": "additive"}), "only what differs is written");
    compile(&parsed, &BTreeMap::new()).expect("compiles");
}

#[test]
fn hosts_read_a_directory_and_member_lists_that_change_only_with_the_pieces() {
    let disc = json!({"shape": {"kind": "disc"}});
    let mut w = world(json!({
        "a": {"clock": "engine", "max_alive": 4, "life": 1.0, "fade": {"in": 0, "out": 0}, "parts": {"p": disc, "q": disc}},
        "b": {"clock": "engine", "max_alive": 4, "life": 1.0, "fade": {"in": 0, "out": 0}, "parts": {"p": disc}}
    }));
    w.emit("a", &at(0.0, 0.0, 0.0)).unwrap();
    w.emit("b", &at(0.0, 0.0, 0.0)).unwrap();
    w.emit("a", &at(0.0, 0.0, 0.0)).unwrap();
    let draw = w.draw().unwrap();
    let floats = |bytes: &[u8]| bytes.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect::<Vec<_>>();
    let texels = floats(&draw.bytes.texels);
    assert_eq!(&texels[..4], &[layout::FX_LAYOUT as f32, 3.0, 2.0, 0.0]);
    let entries: Vec<[f32; 3]> = (1..4).map(|e| [texels[e * 4], texels[e * 4 + 1], texels[e * 4 + 2]]).collect();
    assert_eq!(entries.iter().map(|e| [e[1], e[2]]).collect::<Vec<_>>(), vec![[0.0, 0.0], [0.0, 1.0], [1.0, 0.0]]);
    assert_eq!(texels[entries[2][0] as usize * 4], layout::SHAPE_DISC as f32, "an entry points at its part's header");
    assert_eq!(floats(&draw.bytes.members), vec![0.0, 2.0, 2.0, 1.0, 0.0, 2.0, 1.0]);
    assert_eq!(draw.bytes.rows.len(), 3 * layout::ROW_FLOATS * 4);
    w.advance(1.0 / 60.0);
    let again = w.draw().unwrap();
    assert!(std::sync::Arc::ptr_eq(&draw.bytes, &again.bytes), "aging writes nothing");
    assert!(again.clocks[0] > 0.0);
}

#[test]
fn names_start_with_a_letter() {
    let error = compile_error(json!({"1st": {"clock": "engine", "max_alive": 1, "life": 1.0, "fade": {"in": 0, "out": 0},
        "parts": {"p": {"shape": {"kind": "disc"}}}}}));
    assert!(error.contains("start with a letter"), "{error}");
}
