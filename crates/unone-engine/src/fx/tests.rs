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

/// The numbers a host draws one slot from.
fn row(world: &FxWorld, slot: usize) -> Vec<f32> {
    let rows = &world.draw().unwrap().bytes.rows;
    rows.chunks_exact(4)
        .skip(slot * layout::ROW_FLOATS)
        .take(layout::ROW_FLOATS)
        .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
        .collect()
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
    w.set_settings(FxSettings { up: FxUp::Z, ..Default::default() });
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
    w.set_settings(FxSettings { max_pieces: std::num::NonZeroU32::new(2).unwrap(), ..Default::default() });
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
    let revision = w.draw().unwrap().bytes.revision;
    step(&mut w, 0.25);
    assert_eq!(w.observed(), before);
    assert_eq!(w.draw().unwrap().bytes.revision, revision, "a piece that is not moved writes nothing as it ages");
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
    assert!(w.draw().unwrap().bytes.records.is_empty(), "an unmoved trail is computed from its path");
    step(&mut w, 0.1);
    w.update(&id, &at(1.0, 0.0, 0.0)).unwrap();
    step(&mut w, 0.1);
    let slot = 0;
    let length = row(&w, slot)[19];
    assert!(length >= 3.0, "the birth place, the place when moved, then one per frame: {length}");
    assert_eq!(row(&w, slot)[18], 0.0);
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

/// A chain bolt along +x in a z-up world: a core with a jag, a halo layer and four forks from its kinks.
fn bolt(extra: Value) -> FxWorld {
    let mut parts = json!({
        "core": {"shape": {"kind": "ribbon", "source": "span", "stations": 18, "to": "$to", "segment_length": 0.5,
            "min_segments": 4, "bend_every": 0.05, "jag": {"swing": [0.4, 1], "lift": [0.5, 1], "slide": 0.47, "floor": 0.05}},
            "bend": 0.4, "lift": 0.2, "width": {"value": 0.1, "jitter": {"amount": 0.03, "every": 0.05, "per_station": true}}},
        "halo": {"shape": {"kind": "layer", "of": "core"}, "width": {"value": 0.3, "jitter": {"amount": 0.09, "every": 0.05, "per_station": true}}, "alpha": 0.5},
        "forks": {"count": 4, "branch": {"of": "core", "at": {"spread": [0.2, 1.0]}},
            "shape": {"kind": "ribbon", "source": "span", "stations": 5, "to": {"forward": 0.5, "left": 0.3},
                "jag": {}}, "bend": 0.1, "lift": 0.05}
    });
    if let (Value::Object(parts), Value::Object(extra)) = (&mut parts, extra) {
        parts.extend(extra);
    }
    let mut w = world(json!({"chain": {"clock": "engine", "max_alive": 4, "life": 1.0, "fade": {"in": 0, "out": 0},
        "params": {"to": [0, 0, 0]}, "parts": parts}}));
    w.set_settings(FxSettings { up: FxUp::Z, ..Default::default() });
    w
}

fn emit_to(w: &mut FxWorld, kind: &str, x: f64) -> String {
    let mut inputs = at(0.0, 0.0, 0.5);
    inputs.params = vec![("to".into(), vec![x, 0.0, 0.5])];
    w.emit(kind, &inputs).unwrap()
}

#[test]
fn a_jag_swings_its_kinks_to_alternate_sides_and_holds_its_ends() {
    let mut w = bolt(json!({}));
    let id = emit_to(&mut w, "chain", 4.0);
    let parts = sample(&w, &id, 0.02).parts;
    let stations = parts["core"].2.clone().expect("a jag's stations are placed on the CPU");
    assert_eq!(stations.len(), 9, "4 units at 0.5 a segment: 8 segments, 9 stations");
    assert!(near(stations[0], Vec3 { x: 0.0, y: 0.0, z: 0.5 }) && near(stations[8], Vec3 { x: 4.0, y: 0.0, z: 0.5 }));
    for k in 1..8 {
        let swing = stations[k].y;
        let side = if k % 2 == 1 { 1.0 } else { -1.0 };
        assert!(swing * side > 0.0, "kink {k} swings to its side: {swing}");
        assert!(stations[k].z > 0.5, "kink {k} lifts: {}", stations[k].z);
        assert!(stations[k].x > stations[k - 1].x, "kinks stay in order along the line");
    }
    let later = sample(&w, &id, 0.07).parts["core"].2.clone().unwrap();
    assert!(!near(later[3], stations[3]), "drawn again every bend_every");
    let short = emit_to(&mut w, "chain", 1.0);
    assert_eq!(sample(&w, &short, 0.0).parts["core"].2.as_ref().unwrap().len(), 5, "at least min_segments");
    let long = emit_to(&mut w, "chain", 40.0);
    assert_eq!(sample(&w, &long, 0.0).parts["core"].2.as_ref().unwrap().len(), 18, "at most stations");
}

#[test]
fn a_layer_draws_its_leaders_line_and_randoms_with_its_own_look() {
    let mut w = bolt(json!({}));
    let id = emit_to(&mut w, "chain", 4.0);
    let parts = sample(&w, &id, 0.03).parts;
    assert_eq!(parts["core"].2, parts["halo"].2, "one bolt, two layers");
    assert!(close(parts["halo"].1["alpha"], 0.5) && close(parts["core"].1["alpha"], 1.0));
    let compiled = compile(&kinds(json!({"chain": {"clock": "engine", "max_alive": 1, "life": 1.0, "fade": {"in": 0, "out": 0},
        "params": {"to": [0, 0, 0]}, "parts": {
            "a": {"shape": {"kind": "ribbon", "source": "span", "stations": 6, "to": "$to", "jag": {}}, "bend": 0.4,
                "width": {"value": 0.1, "jitter": {"amount": 0.05, "every": 0.1, "per_station": true}}},
            "b": {"shape": {"kind": "layer", "of": "a"}, "width": {"value": 0.3, "jitter": {"amount": 0.15, "every": 0.1, "per_station": true}}}}}})),
        &BTreeMap::new()).unwrap();
    let table = eval::Table(&compiled.texels);
    let parts = &compiled.kinds[0].parts;
    assert_eq!(parts[0].random_part, parts[1].random_part);
    let instance = |part: u32| eval::Instance { params: &[], seed: 7, part, index: 0, count: 1 };
    for station in 0..6 {
        let a = table.channel_at(parts[0].address, layout::S_WIDTH, 0.3, 0.5, station, &instance(parts[0].random_part));
        let b = table.channel_at(parts[1].address, layout::S_WIDTH, 0.3, 0.5, station, &instance(parts[1].random_part));
        assert!(close(a * 3.0, b), "station {station}: the layer's width jitters with the core's ({a}, {b})");
    }
}

#[test]
fn branches_leave_from_their_parents_kinks_in_the_frame_of_that_line() {
    let mut w = bolt(json!({}));
    let id = emit_to(&mut w, "chain", 4.0);
    let parts = sample(&w, &id, 0.02).parts;
    let core = parts["core"].2.clone().unwrap();
    // Instance 0 of the forks: at 0.2 of 8 segments, kink 2 (round 1.6), which swings to -y.
    let fork = parts["forks"].2.clone().unwrap();
    assert!(near(fork[0], core[2]), "{:?} {:?}", fork[0], core[2]);
    assert!(near(parts["forks"].0, core[2]), "a branch's point is its root");
    let tip = fork[fork.len() - 1];
    assert!(close(tip.x - core[2].x, 0.5) && close(tip.y - core[2].y, -0.3), "left is the side its kink swings to: {tip:?}");
}

#[test]
fn a_reveal_folds_the_stations_past_its_front_without_moving_the_kinks() {
    let mut w = bolt(json!({"core": {"shape": {"kind": "ribbon", "source": "span", "stations": 9, "to": "$to", "bend_every": 1,
        "jag": {"slide": 0.4}}, "bend": 0.4, "reveal": {"keys": [[0, 0], [1, 1]]}}}));
    let id = emit_to(&mut w, "chain", 4.0);
    let whole = sample(&w, &id, 0.999).parts["core"].2.clone().unwrap();
    let half = sample(&w, &id, 0.5).parts["core"].2.clone().unwrap();
    assert!(near(half[1], whole[1]) && near(half[3], whole[3]), "kinks behind the front stay where they are");
    assert!(near(half[5], half[8]), "stations past the front sit on it");
    assert!(half[8].x > whole[3].x && half[8].x < whole[5].x + 0.5, "the front is about halfway: {:?}", half[8]);
    let forks = sample(&w, &id, 0.1).parts;
    assert!(close(forks["forks"].1["alpha"], 0.0), "a branch waits for the reveal to reach its root");
}

#[test]
fn spread_values_share_a_range_between_instances() {
    let mut w = world(one(json!({"shape": {"kind": "quad", "plane": "camera"}, "count": 4, "size": {"spread": [0, 4]}})));
    let id = w.emit("k", &at(0.0, 0.0, 0.0)).unwrap();
    assert!(close(channel(&w, &id, 0.0, "width"), 0.0), "instance 0 of 4 starts the spread");
    let compiled = compile(
        &kinds(one(json!({"shape": {"kind": "quad", "plane": "camera"}, "count": 4, "size": {"spread": [0, 4]}}))),
        &BTreeMap::new(),
    )
    .unwrap();
    let table = eval::Table(&compiled.texels);
    let part = compiled.kinds[0].parts[0].address;
    let sizes: Vec<f64> = (0..4)
        .map(|index| table.channel(part, layout::S_WIDTH, 0.0, 0.0, &eval::Instance { params: &[], seed: 1, part: 0, index, count: 4 }))
        .collect();
    assert_eq!(sizes, vec![0.0, 1.0, 2.0, 3.0]);
}

#[test]
fn jags_layers_and_branches_explain_what_is_wrong() {
    let span = |extra: Value| {
        let mut shape = json!({"kind": "ribbon", "source": "span", "stations": 8, "to": {"forward": 2}});
        if let (Value::Object(shape), Value::Object(extra)) = (&mut shape, extra) {
            shape.extend(extra);
        }
        shape
    };
    let error = compile_error(one(json!({"shape": span(json!({})), "lift": 0.2})));
    assert!(error.contains("give the shape a \"jag\""), "{error}");
    let error = compile_error(one(json!({"shape": {"kind": "ribbon", "source": "trail", "stations": 8, "jag": {}}})));
    assert!(error.contains("shape a span ribbon"), "{error}");
    let error = compile_error(one(json!({"shape": span(json!({"jag": {"swing": [1, 0.5]}}))})));
    assert!(error.contains("min at most max"), "{error}");
    let error = compile_error(one(json!({"shape": span(json!({"min_segments": 8}))})));
    assert!(error.contains("min_segments is 1 to stations - 1"), "{error}");
    let error = compile_error(one(json!({"shape": span(json!({"plane": "upright"}))})));
    assert!(error.contains("\"camera\" (facing it) or \"ground\""), "{error}");
    let error = compile_error(one(
        json!({"shape": {"kind": "quad", "plane": "camera"}, "size": {"value": 1, "jitter": {"amount": 1, "every": 1, "per_station": true}}}),
    ));
    assert!(error.contains("this shape has none"), "{error}");
    let two = |a: Value, b: Value| json!({"k": {"clock": "engine", "max_alive": 1, "life": 1.0, "fade": {"in": 0, "out": 0}, "parts": {"a": a, "b": b}}});
    let line = json!({"shape": span(json!({"jag": {}})), "bend": 0.3});
    let error = compile_error(two(line.clone(), json!({"shape": {"kind": "layer", "of": "a"}, "bend": 0.1})));
    assert!(error.contains("\"bend\" is the leader's"), "{error}");
    let error = compile_error(two(line.clone(), json!({"shape": {"kind": "layer", "of": "c"}})));
    assert!(error.contains("not a part of this kind"), "{error}");
    let error = compile_error(two(
        json!({"shape": span(json!({}))}),
        json!({"shape": {"kind": "quad", "plane": "camera"}, "branch": {"of": "a", "at": 0.5}}),
    ));
    assert!(error.contains("with a \"jag\""), "{error}");
    let error = compile_error(two(
        line,
        json!({"shape": {"kind": "quad", "plane": "camera"}, "branch": {"of": "a", "at": 0.5}, "offset": {"up": 1}}),
    ));
    assert!(error.contains("takes no \"offset\""), "{error}");
}

#[test]
fn a_bend_every_of_zero_draws_the_line_once() {
    let mut w = bolt(json!({"core": {"shape": {"kind": "ribbon", "source": "span", "stations": 9, "to": "$to", "bend_every": 0,
        "jag": {}}, "bend": 0.4}}));
    let id = emit_to(&mut w, "chain", 4.0);
    let first = sample(&w, &id, 0.01).parts["core"].2.clone().unwrap();
    assert_eq!(first, sample(&w, &id, 0.99).parts["core"].2.clone().unwrap());
    assert!(first[3].y.abs() > 1e-3, "still jagged");
    let error =
        compile_error(one(json!({"shape": {"kind": "ribbon", "source": "span", "stations": 9, "to": {"forward": 2}, "bend_every": -1}})));
    assert!(error.contains("0 to draw the line once"), "{error}");
}
