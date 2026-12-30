use std::{collections::BTreeMap, fs};

use tempfile::tempdir;

use super::{EngineRuntime, digest::hex_digest, observation_digest, random::DeterministicRng};
use crate::{project::InputFrame, scene::SceneFile, ui::UiTree, values::Vec2};

fn write_project(dir: &std::path::Path, script: &str) {
    fs::create_dir_all(dir.join("scripts")).unwrap();
    fs::create_dir_all(dir.join("scenes")).unwrap();
    fs::write(
        dir.join("project.unone.json"),
        r#"{
        "name": "ReloadTest",
        "entry_script": "scripts/main.luau",
        "main_scene": "scenes/main.scene.json"
    }"#,
    )
    .unwrap();
    fs::write(
        dir.join("scenes/main.scene.json"),
        r#"{
        "entities": [{
            "id": "player",
            "name": "Player",
            "transform": {"x": 0.0, "y": 0.0}
        }]
    }"#,
    )
    .unwrap();
    fs::write(dir.join("scripts/main.luau"), script).unwrap();
}

const SCRIPT: &str = r#"--!strict
type Vec2 = { x: number, y: number }
type EntityApi = { getPosition: (id: string) -> Vec2, setPosition: (id: string, position: Vec2) -> () }
type InputApi = { isDown: (action: string) -> boolean }
type EngineApi = { entity: EntityApi, input: InputApi, log: (message: string) -> () }
local Game = {}
local speed: number = 4
function Game.start(api: EngineApi) end
function Game.update(api: EngineApi, dt: number)
local p = api.entity.getPosition("player")
if api.input.isDown("Right") then p.x += speed * dt end
api.entity.setPosition("player", p)
end
return Game
"#;

const PHYSICS_SCRIPT: &str = r#"--!strict
local Game = {}
function Game.start(_api) end
function Game.update(api, _dt)
api.physics.applyImpulse("player", {x = 1.0, y = 0.0})
end
return Game
"#;

fn write_project_with_systems(dir: &std::path::Path, script: &str, systems: &str) {
    fs::create_dir_all(dir.join("scripts")).unwrap();
    fs::create_dir_all(dir.join("scenes")).unwrap();
    fs::write(
        dir.join("project.unone.json"),
        format!(
            r#"{{
            "name": "SystemsTest",
            "entry_script": "scripts/main.luau",
            "main_scene": "scenes/main.scene.json",
            "systems": {systems}
        }}"#
        ),
    )
    .unwrap();
    fs::write(
        dir.join("scenes/main.scene.json"),
        r#"{
        "entities": [{
            "id": "player",
            "name": "Player",
            "transform": {"x": 0.0, "y": 10.0},
            "rigidbody": {"body_type": "dynamic"}
        }]
    }"#,
    )
    .unwrap();
    fs::write(dir.join("scripts/main.luau"), script).unwrap();
}

const IDLE_SCRIPT: &str = r#"--!strict
local Game = {}
function Game.start(_api) end
function Game.update(_api, _dt) end
return Game
"#;

#[test]
fn a_disabled_system_stops_stepping_and_says_so_when_called() {
    let dir = tempdir().unwrap();
    write_project_with_systems(dir.path(), PHYSICS_SCRIPT, r#"{"physics2d": false}"#);
    let error = EngineRuntime::load(dir.path()).unwrap().tick().unwrap_err();
    assert!(error.explanation.contains("SYSTEM_DISABLED"), "{}", error.explanation);
    assert!(error.explanation.contains("physics2d"), "{}", error.explanation);

    write_project_with_systems(dir.path(), IDLE_SCRIPT, r#"{"physics2d": false}"#);
    let mut disabled = EngineRuntime::load(dir.path()).unwrap();
    disabled.run(30, 42);
    let held = disabled.observe().entities["player"].transform.y;
    assert!((held - 10.0).abs() < 1e-9, "physics still advanced: {held}");

    write_project_with_systems(dir.path(), IDLE_SCRIPT, "{}");
    let mut enabled = EngineRuntime::load(dir.path()).unwrap();
    enabled.run(30, 42);
    let fallen = enabled.observe().entities["player"].transform.y;
    assert!(fallen < 10.0, "physics did not advance: {fallen}");
}

const PRESENTATION_SCRIPT: &str = r#"--!strict
local Game = {}
local handle: string? = nil
function Game.start(_api) end
function Game.update(api, _dt)
api.animation.play("player", "spin", {asset = "spine://reel", loop = false, speed = 2.0})
if handle == nil then
    handle = api.effect.spawn("effekseer://win", {x = 1.0, y = 2.0, scale = 1.5})
end
end
return Game
"#;

#[test]
fn animation_and_effect_state_reach_the_snapshot_for_a_host_to_play() {
    let dir = tempdir().unwrap();
    write_project_with_systems(dir.path(), PRESENTATION_SCRIPT, r#"{"spine": true, "effekseer": true}"#);
    let mut runtime = EngineRuntime::load(dir.path()).unwrap();
    runtime.run(3, 42);
    let snapshot = runtime.observe();

    let animation = snapshot.entities["player"].animation.as_ref().unwrap();
    assert_eq!(animation.asset, "spine://reel");
    assert_eq!(animation.animation, "spin");
    assert!(!animation.looping);
    assert!((animation.speed - 2.0).abs() < f64::EPSILON);
    // Replaying the same clip must not restart it every frame.
    assert_eq!(animation.started_frame, 0);

    assert_eq!(snapshot.effects.len(), 1);
    let effect = &snapshot.effects[0];
    assert_eq!(effect.handle, "effect-1");
    assert_eq!(effect.asset, "effekseer://win");
    assert!((effect.position.x - 1.0).abs() < f64::EPSILON);
    assert!((effect.scale - 1.5).abs() < f64::EPSILON);
}

#[test]
fn presentation_systems_are_off_until_a_game_declares_them() {
    let dir = tempdir().unwrap();
    write_project_with_systems(dir.path(), PRESENTATION_SCRIPT, "{}");
    let error = EngineRuntime::load(dir.path()).unwrap().tick().unwrap_err();
    assert!(error.explanation.contains("SYSTEM_DISABLED"), "{}", error.explanation);
    assert!(error.explanation.contains("spine"), "{}", error.explanation);
}

const SAVE_SCRIPT: &str = r#"--!strict
local Game = {}
local restored: any = nil
function Game.start(api)
restored = api.save.get()
api.observation.set("restored_in_start", restored)
end
function Game.update(api, _dt)
api.observation.set("restored_in_start", restored)
end
return Game
"#;

const ANCHOR_SCRIPT: &str = r#"--!strict
local Game = {}
local function publish(api)
api.ui.setRoot({
    kind = "screen", id = "s", node = "s",
    children = {
        { kind = "button", id = "spin", text = "Spin", action = "Spin",
          anchor = "bottom_right", offset = { x = 4, y = 4 },
          size = { width = 30, height = 10 } },
    },
})
end
function Game.start(api) publish(api) end
function Game.update(api, _dt) publish(api) end
return Game
"#;

#[test]
fn virtual_ui_materializes_without_a_game_tick_and_rejects_stale_work() {
    let source = r#"
local Game={}
local items={}
for i=1,10000 do items[i]={id='key_'..i,name='Item '..i} end
function Game.start(api)
 local list=api.ui.virtualList({id='list',viewport={left=10,top=10,width=80,height=70},
  items=items,key='id',rowHeight=4,gapY=.5,
  renderItem=function(item,index,key)
   return {{kind='button',id='row_'..key,text=item.name,action='Inspect_'..key,
rect={x=0,y=0,width=80,height=4}}}
  end})
 api.ui.setRoot({kind='screen',id='s',node='list',children={list}})
end
function Game.update(api,dt)
 api.observation.set('sample',api.random.nextFloat())
end
return Game
"#;
    let dir = tempdir().unwrap();
    write_project_with_systems(dir.path(), source, r#"{"ui":true,"random":true}"#);
    let mut runtime = EngineRuntime::load(dir.path()).unwrap();
    let mut baseline = EngineRuntime::load(dir.path()).unwrap();
    let before = runtime.observe();
    let json = serde_json::to_value(before.ui.as_ref().unwrap()).unwrap();
    let node = &json["children"][0];
    assert_eq!(node["rect"]["y"].as_f64(), Some(20.0));
    assert_eq!(node["scroll"]["virtual_items"]["keys"].as_array().unwrap().len(), 10000);
    assert!(node["children"].as_array().unwrap().len() < 20);
    let revision = node["scroll"]["virtual_items"]["revision"].clone();
    runtime.ui_request(serde_json::json!({"id":"list","revision":revision,"first":9982,"last":10000})).unwrap();
    let after = runtime.observe();
    assert_eq!(after.frame, before.frame);
    assert_eq!(after.observations, before.observations);
    let ui = serde_json::to_value(after.ui.as_ref().unwrap()).unwrap();
    assert_eq!(ui["children"][0]["children"][0]["children"][0]["id"], "row_key_9982");
    runtime.ui_request(serde_json::json!({"id":"list","revision":0,"first":1,"last":20})).unwrap();
    assert_eq!(runtime.observe().ui, after.ui);
    assert!(
        runtime
            .ui_request(serde_json::json!({"id":"list","revision":revision,"first":1,"last":10000}))
            .unwrap_err()
            .contains("UI_VIRTUAL_RANGE")
    );
    assert_eq!(runtime.observe().ui, after.ui);
    assert_eq!(runtime.tick().unwrap().observations["sample"], baseline.tick().unwrap().observations["sample"]);
}

#[test]
fn scroll_helpers_cover_empty_data_nested_views_and_fail_loudly() {
    let source = r#"
local Game={}
function Game.start(api)
 local function empty() return {{kind='text',id='never',text='',rect={x=0,y=0,width=1,height=1}}} end
 local list=api.ui.virtualList({id='empty',viewport={left=0,top=0,width=10,height=10},items={},key='id',rowHeight=4,renderItem=empty,inertia=true,deceleration=12})
 local nested=api.ui.scrollView({id='nested',viewport={left=2,top=110,width=10,height=10},content={}})
 local outer=api.ui.scrollView({id='outer',viewport={left=10,top=10,width=80,height=70},content={nested,list}})
 api.ui.setRoot({kind='screen',id='s',node='empty',children={outer}})
 assert(not pcall(function()api.ui.scrollView({id='bad',viewport={x=0,y=0,width=10,height=10}})end))
 assert(not pcall(function()api.ui.scrollView({id='bad',viewport={left=0,top=0,width=10,height=10},contentHeight=10})end))
 assert(not pcall(function()api.ui.scrollView({id='bad',viewport={left=0,top=0,width=10,height=10},inertia='yes'})end))
 for _,bad in ipairs({0,-1,101,math.huge,0/0,'8'}) do
  assert(not pcall(function()api.ui.scrollView({id='bad',viewport={left=0,top=0,width=10,height=10},deceleration=bad})end))
 end
 assert(not pcall(function()api.ui.virtualGrid({id='bad',viewport={left=0,top=0,width=10,height=10},items={},key='id',columns=2,columnWidth=10,rowHeight=4,renderItem=empty})end))
 assert(not pcall(function()api.ui.virtualList({id='bad',viewport={left=0,top=0,width=10,height=10},items={{id='x'},{id='x'}},key='id',rowHeight=4,renderItem=empty})end))
end
function Game.update(api,dt)end
return Game
"#;
    let dir = tempdir().unwrap();
    write_project_with_systems(dir.path(), source, r#"{"ui":true}"#);
    let ui = EngineRuntime::load(dir.path()).unwrap().observe().ui.unwrap();
    let json = serde_json::to_value(ui).unwrap();
    assert_eq!(json["children"][0]["children"][0]["rect"]["y"].as_f64(), Some(110.0));
    assert_eq!(json["children"][0]["children"][1]["scroll"]["virtual_items"]["keys"], serde_json::json!([]));
    assert_eq!(json["children"][0]["scroll"]["inertia"], false);
    assert_eq!(json["children"][0]["scroll"]["deceleration"], 8.0);
    assert_eq!(json["children"][0]["children"][1]["scroll"]["inertia"], true);
    assert_eq!(json["children"][0]["children"][1]["scroll"]["deceleration"], 12.0);
}

const NESTED_COMPONENT_UI_SCRIPT: &str = r#"
local Game = {}
function Game.start(api)
local child = { kind = "text", id = "leaf", text = "Leaf", rect = { x = 1, y = 1, width = 10, height = 5 } }
for index = 16, 1, -1 do
    child = { kind = "component", id = "layer" .. index, component = "ui.layer", rect = { x = 0, y = 0, width = 100, height = 100 }, children = { child } }
end
api.ui.setRoot({ kind = "screen", id = "nested", node = "nested", children = { child } })
end
function Game.update(_api, _dt) end
return Game
"#;

#[test]
fn nested_component_ui_survives_the_luau_json_boundary() {
    let dir = tempdir().unwrap();
    write_project_with_systems(dir.path(), NESTED_COMPONENT_UI_SCRIPT, "{}");
    let ui = EngineRuntime::load(dir.path()).unwrap().observe().ui.unwrap();
    let mut leaves = Vec::new();
    ui.children[0].leaf_nodes(&mut leaves);
    assert_eq!(leaves.len(), 1);
    assert_eq!(leaves[0].id(), "leaf");

    let too_deep_dir = tempdir().unwrap();
    let too_deep_script = NESTED_COMPONENT_UI_SCRIPT.replace("index = 16, 1", "index = 17, 1");
    write_project_with_systems(too_deep_dir.path(), &too_deep_script, "{}");
    let error = match EngineRuntime::load(too_deep_dir.path()) {
        Ok(_) => panic!("17 component wrappers should be rejected by Core"),
        Err(error) => error,
    };
    assert!(error.explanation.contains("maximum component nesting depth"), "{}", error.explanation);
}

#[test]
fn the_host_viewport_shape_decides_where_an_anchored_node_lands() {
    let dir = tempdir().unwrap();
    write_project_with_systems(dir.path(), ANCHOR_SCRIPT, "{}");

    let wide = EngineRuntime::load(dir.path()).unwrap().observe().ui.unwrap();
    let mut narrow_runtime = EngineRuntime::load(dir.path()).unwrap();
    narrow_runtime.set_viewport_aspect(9.0 / 16.0).unwrap();
    narrow_runtime.run(1, 42);
    let narrow = narrow_runtime.observe().ui.unwrap();

    let rect_of = |tree: &crate::ui::UiTree| *tree.children[0].rect();
    let wide_rect = rect_of(&wide);
    let narrow_rect = rect_of(&narrow);
    assert!(narrow_rect.width > wide_rect.width, "a narrow screen needs more design width: {wide_rect:?} vs {narrow_rect:?}");
    assert!((wide_rect.y - narrow_rect.y).abs() < 1e-9);

    assert_eq!(EngineRuntime::load(dir.path()).unwrap().set_viewport_aspect(0.0).unwrap_err().code, "VIEWPORT_ASPECT_INVALID");
}

#[test]
fn a_restored_save_is_visible_inside_game_start() {
    let dir = tempdir().unwrap();
    write_project_with_systems(dir.path(), SAVE_SCRIPT, "{}");
    let payload = serde_json::json!({"version": 1, "credits": 9});
    let mut runtime = EngineRuntime::load_with_seed_and_save(dir.path(), 42, Some(payload.clone())).unwrap();
    assert_eq!(runtime.observe().observations.get("restored_in_start"), Some(&payload), "Game.start could not see the restored save");
    runtime.run(1, 42);
    assert_eq!(runtime.observe().observations.get("restored_in_start"), Some(&payload));
}

#[test]
fn an_unknown_system_switch_fails_the_project_load() {
    let dir = tempdir().unwrap();
    write_project_with_systems(dir.path(), IDLE_SCRIPT, r#"{"physics4d": false}"#);
    let error = match EngineRuntime::load(dir.path()) {
        Ok(_) => panic!("unknown system id was accepted"),
        Err(error) => error,
    };
    assert_eq!(error.code, "SYSTEM_UNKNOWN");
}

#[test]
fn same_seed_and_input_produce_same_observation_digest() {
    let dir = tempdir().unwrap();
    write_project(dir.path(), SCRIPT);
    let mut left = EngineRuntime::load(dir.path()).unwrap();
    let mut right = EngineRuntime::load(dir.path()).unwrap();
    left.set_input("Right", true);
    right.set_input("Right", true);
    let left_report = left.run(60, 42).value.unwrap();
    let right_report = right.run(60, 42).value.unwrap();
    assert_eq!(left_report.observation_digest, right_report.observation_digest);
}

#[test]
fn observation_digest_matches_snapshot_bytes_and_does_not_mutate_snapshot() {
    let runtime = EngineRuntime::load_source("DigestSmoke", "main.luau", IDLE_SCRIPT, None).unwrap();
    let snapshot = runtime.observe();
    let before = serde_json::to_vec(&snapshot).unwrap();

    let digest = observation_digest(&snapshot).unwrap();
    assert_eq!(digest, format!("sha256:{}", hex_digest(&before)));

    let after = serde_json::to_vec(&runtime.observe()).unwrap();
    assert_eq!(after, before, "digesting must be read-only");

    let mut changed = snapshot.clone();
    changed.frame += 1;
    assert_ne!(observation_digest(&changed).unwrap(), digest, "different snapshot state must produce a different digest");
}

#[test]
fn observation_digest_of_a_world_many_chunks_long_matches_its_bytes() {
    let script = "return {start=function(api) local many={} for i=1,20000 do many[i]=i*0.5 end \
        api.observation.set('many', many) api.observation.set('long', string.rep('x', 200000)) end, update=function() end}";
    let runtime = EngineRuntime::load_source("DigestChunks", "main.luau", script, None).unwrap();
    let snapshot = runtime.observe();
    let bytes = serde_json::to_vec(&snapshot).unwrap();
    assert!(bytes.len() > 4 * super::digest::DIGEST_CHUNK_BYTES);
    assert_eq!(observation_digest(&snapshot).unwrap(), format!("sha256:{}", hex_digest(&bytes)));
}

#[test]
fn two_d_script_api_updates_visual_transform_and_preserves_position_shape() {
    let scene = serde_json::from_value::<SceneFile>(serde_json::json!({
        "entities": [{
            "id": "player",
            "transform": {"x": 2.0, "y": 3.0},
            "sprite": {"asset": "asset://player"}
        }]
    }))
    .unwrap();
    let source = r#"
local Game = {}
function Game.start(api)
local transform = api.entity.getTransform2D("player")
transform.position.x += 1
transform.rotation = 1.25
transform.scale = { x = 2, y = 0.5 }
api.entity.setTransform2D("player", transform)
end
function Game.update(_api, _dt) end
return Game
"#;

    let runtime = EngineRuntime::load_source("Transform2DSmoke", "main.luau", source, Some(scene)).unwrap();
    let snapshot = runtime.observe();
    let player = snapshot.entities.get("player").unwrap();

    assert_eq!(player.transform, Vec2 { x: 3.0, y: 3.0 });
    assert_eq!(player.rotation, 1.25);
    assert_eq!(player.scale, Vec2 { x: 2.0, y: 0.5 });
}

#[test]
fn visual_transform_changes_snapshot_but_not_same_seed_physics() {
    let scene = |visual: bool| {
        let bird_rotation = if visual { 1.25 } else { 0.0 };
        let bird_scale = if visual { serde_json::json!({"x": 2.0, "y": 0.5}) } else { serde_json::json!({"x": 1.0, "y": 1.0}) };
        let pig_rotation = if visual { -0.75 } else { 0.0 };
        let pig_scale = if visual { serde_json::json!({"x": 0.75, "y": 1.75}) } else { serde_json::json!({"x": 1.0, "y": 1.0}) };
        serde_json::from_value::<SceneFile>(serde_json::json!({
            "physics": {"ground_y": 0.0},
            "entities": [
                {
                    "id": "bird",
                    "transform": {"x": 0.0, "y": 3.0},
                    "rotation": bird_rotation,
                    "scale": bird_scale,
                    "sprite": {"asset": "asset://bird"},
                    "rigidbody": {"body_type": "dynamic", "velocity": {"x": 4.0, "y": 0.0}}
                },
                {
                    "id": "pig",
                    "transform": {"x": 0.8, "y": 3.0},
                    "rotation": pig_rotation,
                    "scale": pig_scale,
                    "sprite": {"asset": "asset://pig"},
                    "rigidbody": {"body_type": "dynamic"}
                }
            ]
        }))
        .unwrap()
    };
    let mut baseline =
        EngineRuntime::load_source_with_seed("TransformPhysicsBaseline", "main.luau", IDLE_SCRIPT, Some(scene(false)), 1337).unwrap();
    let mut visual_only =
        EngineRuntime::load_source_with_seed("TransformPhysicsVisualOnly", "main.luau", IDLE_SCRIPT, Some(scene(true)), 1337).unwrap();
    let input_sequence = vec![InputFrame::default(); 120];

    let baseline_report = baseline.run_with_input_sequence(120, 1337, &input_sequence).value.unwrap();
    let visual_report = visual_only.run_with_input_sequence(120, 1337, &input_sequence).value.unwrap();

    for id in ["bird", "pig"] {
        let expected = &baseline_report.world.entities[id];
        let actual = &visual_report.world.entities[id];
        assert_eq!(actual.transform, expected.transform, "position for {id}");
        assert_eq!(actual.rigidbody.as_ref().unwrap().velocity, expected.rigidbody.as_ref().unwrap().velocity, "velocity for {id}");
    }
    assert_eq!(visual_report.world.contacts, baseline_report.world.contacts);
    assert_eq!(visual_report.world.ground_contacts, baseline_report.world.ground_contacts);
    assert_ne!(visual_report.world.entities["bird"].rotation, baseline_report.world.entities["bird"].rotation);
    assert_ne!(visual_report.world.entities["bird"].scale, baseline_report.world.entities["bird"].scale);
    assert_ne!(
        visual_report.observation_digest, baseline_report.observation_digest,
        "full snapshot digest includes visual state, not a physics verdict"
    );
}

#[test]
fn failed_reload_keeps_previous_script_running() {
    let dir = tempdir().unwrap();
    write_project(dir.path(), SCRIPT);
    let mut runtime = EngineRuntime::load(dir.path()).unwrap();
    runtime.set_input("Right", true);
    runtime.run(30, 42);
    fs::write(dir.path().join("scripts/main.luau"), "return broken syntax").unwrap();
    assert!(runtime.reload().is_err());
    let report = runtime.run(30, 42).value.unwrap();
    let x = report.world.entities.get("player").unwrap().transform.x;
    assert!((x - 4.0).abs() < 0.000_001);
}

#[test]
fn failed_on_reload_rolls_back_all_owned_state_and_randomness() {
    const OLD: &str = r#"--!strict
local Game = {}
function Game.start(api)
api.observation.set("mode", "old")
api.ui.setRoot({
    kind = "screen", id = "root", node = "root",
    children = {
        [1] = { kind = "text", id = "label", text = "old",
                rect = { x = 0, y = 0, width = 10, height = 10 } },
    },
})
end
function Game.update(api, _dt)
api.observation.set("random", api.random.nextFloat())
end
return Game
"#;
    const BROKEN: &str = r#"--!strict
local Game = {}
function Game.start(_api) end
function Game.onReload(api)
api.entity.spawn("candidate")
api.save.set({ value = "changed" })
api.observation.set("mode", "changed")
api.ui.setRoot({
    kind = "screen", id = "root", node = "root",
    children = {
        [1] = { kind = "text", id = "label", text = "changed",
                rect = { x = 0, y = 0, width = 10, height = 10 } },
    },
})
api.random.nextFloat()
error("candidate reload failed")
end
function Game.update(_api, _dt) end
return Game
"#;

    let mut runtime = EngineRuntime::load_source_with_seed("Reload", "main.luau", OLD, None, 7).unwrap();
    let mut control = EngineRuntime::load_source_with_seed("Reload", "main.luau", OLD, None, 7).unwrap();
    let save = serde_json::json!({"value": "before"});
    runtime.set_save_payload(Some(save.clone()));
    control.set_save_payload(Some(save));

    let error = runtime.reload_source(BROKEN).unwrap_err();
    assert!(error.explanation.contains("candidate reload failed"), "{error:?}");
    assert_eq!(serde_json::to_value(runtime.observe().entities).unwrap(), serde_json::to_value(control.observe().entities).unwrap());
    assert_eq!(runtime.observe().observations, control.observe().observations);
    assert_eq!(runtime.observe().ui, control.observe().ui);
    assert_eq!(runtime.save_payload(), control.save_payload());

    let actual = runtime.run(1, 7).value.unwrap();
    let expected = control.run(1, 7).value.unwrap();
    assert_eq!(serde_json::to_value(actual.world).unwrap(), serde_json::to_value(expected.world).unwrap());
    assert_eq!(actual.observation_digest, expected.observation_digest);
    assert_eq!(actual.save_payload, expected.save_payload);
}

#[test]
fn reload_if_changed_swaps_script_and_preserves_world_state() {
    let dir = tempdir().unwrap();
    write_project(dir.path(), SCRIPT);
    let mut runtime = EngineRuntime::load(dir.path()).unwrap();
    runtime.set_input("Right", true);
    runtime.run(30, 42);

    let faster_script = SCRIPT.replace("speed: number = 4", "speed: number = 12");
    fs::write(dir.path().join("scripts/main.luau"), faster_script).unwrap();
    assert!(runtime.reload_if_changed().unwrap());

    let report = runtime.run(30, 42).value.unwrap();
    let x = report.world.entities.get("player").unwrap().transform.x;
    assert!((x - 8.0).abs() < 0.000_001);
}

#[test]
fn input_sequence_is_relative_to_run_and_clears_missing_frames() {
    let dir = tempdir().unwrap();
    write_project(dir.path(), SCRIPT);
    let mut runtime = EngineRuntime::load(dir.path()).unwrap();
    let mut actions = BTreeMap::new();
    actions.insert("Right".to_string(), true);
    let active = InputFrame { actions, pointer: None, ..InputFrame::default() };
    let sequence = vec![active; 30].into_iter().chain((0..30).map(|_| InputFrame::default())).collect::<Vec<_>>();

    let report = runtime.run_with_input_sequence(60, 42, &sequence).value.unwrap();
    let x = report.world.entities.get("player").unwrap().transform.x;
    assert!((x - 2.0).abs() < 0.000_001);
}

#[test]
fn only_an_ordinary_luau_error_is_recoverable() {
    let paths = crate::ProjectPaths {
        root: "<memory>".into(),
        config: "<memory>/project.unone.json".into(),
        entry_script: "main.luau".into(),
        main_scene: None,
        test_files: Vec::new(),
        bundle_manifest: None,
        asset_manifest: None,
    };
    let ordinary = mlua::Error::RuntimeError("main.luau:3: attempt to index nil".into());
    assert!(super::recoverable_update_error(&ordinary, &super::script_diagnostic(&paths, ordinary.to_string())));
    let memory = mlua::Error::MemoryError("not enough memory".into());
    assert!(!super::recoverable_update_error(&memory, &super::script_diagnostic(&paths, memory.to_string())));
    // mlua's CallbackError holds its cause in an Arc, whatever the error's thread safety.
    #[allow(clippy::arc_with_non_send_sync)]
    let wrapped = mlua::Error::CallbackError { traceback: String::new(), cause: std::sync::Arc::new(memory) };
    assert!(!super::recoverable_update_error(&wrapped, &super::script_diagnostic(&paths, wrapped.to_string())));
    let mut limit = super::script_diagnostic(&paths, ordinary.to_string());
    limit.code = "SCRIPT_TIME_LIMIT_EXCEEDED".into();
    assert!(!super::recoverable_update_error(&ordinary, &limit));
}

#[test]
fn tick_with_input_is_the_shared_host_frame_boundary() {
    let dir = tempdir().unwrap();
    let script = r#"--!strict
type Vec2 = { x: number, y: number }
type EntityApi = { getPosition: (id: string) -> Vec2, setPosition: (id: string, position: Vec2) -> () }
type InputApi = { getPointerPosition: () -> Vec2, isPointerDown: () -> boolean }
type EngineApi = { entity: EntityApi, input: InputApi }
local Game = {}
function Game.start(_api: EngineApi) end
function Game.update(api: EngineApi, _dt: number)
if api.input.isPointerDown() then
    api.entity.setPosition("player", api.input.getPointerPosition())
end
end
return Game
"#;
    write_project(dir.path(), script);
    let mut runtime = EngineRuntime::load(dir.path()).unwrap();
    let frame = InputFrame {
        actions: BTreeMap::new(),
        pointer: Some(crate::project::PointerInput { position: crate::values::Vec2 { x: 3.0, y: 4.0 }, down: true, screen_position: None }),
        ..InputFrame::default()
    };

    let snapshot = runtime.tick_with_input(&frame).unwrap();

    assert_eq!(snapshot.entities.get("player").unwrap().transform, crate::values::Vec2 { x: 3.0, y: 4.0 });
}

#[test]
fn memory_runtime_runs_without_project_files() {
    let source = r#"
local Game = {}
function Game.start(api)
api.entity.spawn("player")
end
function Game.update(api, dt)
local position = api.entity.getPosition("player")
position.x += dt
api.entity.setPosition("player", position)
end
return Game
"#;
    let mut runtime = EngineRuntime::load_source("WebSmoke", "main.luau", source, None).unwrap();
    let report = runtime.run(60, 42).value.unwrap();
    let x = report.world.entities.get("player").unwrap().transform.x;
    assert!((x - 1.0).abs() < 0.000_001);
}

#[test]
fn three_d_script_api_updates_transform_and_camera_without_game_specific_rules() {
    let scene: SceneFile = serde_json::from_value(serde_json::json!({
        "camera3d": {
            "position": {"x": 0, "y": 2, "z": 6},
            "target": {"x": 0, "y": 0, "z": 0},
            "fov_degrees": 60
        },
        "entities": [{
            "id": "car",
            "transform3d": {
                "position": {"x": 0, "y": 0, "z": 0},
                "rotation": {"x": 0, "y": 0, "z": 0},
                "scale": {"x": 1, "y": 1, "z": 2}
            },
            "mesh3d": {"asset": "mesh://car"}
        }]
    }))
    .unwrap();
    let source = r#"
local Game = {}
function Game.start(api)
local transform = api.entity.getTransform3D("car")
transform.position.z -= 3
transform.rotation.y = 0.25
api.entity.setTransform3D("car", transform)
api.camera3d.setPosition({ x = 0, y = 3, z = 8 })
api.camera3d.setTarget({ x = 0, y = 0, z = -3 })
end
function Game.update(_api, _dt) end
return Game
"#;

    let runtime = EngineRuntime::load_source("3DContract", "main.luau", source, Some(scene)).unwrap();
    let snapshot = runtime.observe();

    let car = snapshot.entities.get("car").unwrap();
    assert_eq!(car.transform3d.as_ref().unwrap().position.z, -3.0);
    assert_eq!(car.transform3d.as_ref().unwrap().rotation.y, 0.25);
    assert_eq!(snapshot.camera3d.as_ref().unwrap().target.z, -3.0);
}

#[test]
fn unified_camera_api_switches_projection_without_a_second_camera_contract() {
    let source = r#"
local Game = {}
function Game.start(api)
assert(api.camera.getProjection() == "orthographic")
api.camera.setTransform({
    projection = "perspective",
    position = { x = 0, y = 3, z = 8 },
    target = { x = 0, y = 0, z = 0 },
    fovDegrees = 55,
})
end
function Game.update(_api, _dt) end
return Game
"#;
    let runtime = EngineRuntime::load_source("UnifiedCamera", "main.luau", source, None).unwrap();
    let snapshot = runtime.observe();
    let camera = snapshot.camera3d.expect("perspective projection is visible to legacy hosts");
    assert_eq!(camera.position.z, 8.0);
    assert_eq!(camera.fov_degrees, 55.0);
}

#[test]
fn invalid_unified_camera_transform_does_not_switch_projection() {
    let source = r#"
local Game = {}
function Game.start(api)
local ok = pcall(function()
    api.camera.setTransform({
        projection = "perspective",
        position = { x = 0, y = 3, z = 8 },
        fovDegrees = 55,
    })
end)
api.observation.set("camera_attempt", {
    ok = ok,
    projection = api.camera.getProjection(),
})
end
function Game.update(_api, _dt) end
return Game
"#;
    let runtime = EngineRuntime::load_source("InvalidUnifiedCamera", "main.luau", source, None).unwrap();
    let observation = runtime.observe().observations["camera_attempt"].clone();
    assert_eq!(observation["ok"], false);
    assert_eq!(observation["projection"], "orthographic");
}

#[test]
fn observation_state_serializes_typed_view_model_for_ai() {
    let source = r#"
local Game = {}
function Game.start(api)
api.observation.set("view_model", {
    screen = "dialogue",
    node = "intro",
    choices = { "kind", "brave" },
    enabled = true,
})
end
function Game.update(_api, _dt) end
return Game
"#;
    let runtime = EngineRuntime::load_source("ObservationSmoke", "main.luau", source, None).unwrap();

    let snapshot = runtime.observe();

    assert_eq!(
        snapshot.observations.get("view_model"),
        Some(&serde_json::json!({
            "screen": "dialogue",
            "node": "intro",
            "choices": ["kind", "brave"],
            "enabled": true,
        }))
    );
}

#[test]
fn observation_rejects_non_serializable_values_with_runtime_diagnostic() {
    let source = r#"
local Game = {}
function Game.start(_api) end
function Game.update(api, _dt)
api.observation.set("invalid", { callback = function() end })
end
return Game
"#;
    let mut runtime = EngineRuntime::load_source("ObservationError", "main.luau", source, None).unwrap();

    let result = runtime.run(1, 42);

    assert!(!result.ok);
    assert_eq!(result.diagnostics[0].code, "LUAU_RUNTIME_ERROR");
    assert!(result.diagnostics[0].explanation.contains("not serializable"));
}

#[test]
fn observation_preserves_wide_binary64_numbers_without_widening_save_inputs() {
    let source = r#"
local Game = {}
function Game.start(_api) end
function Game.update(api, _dt)
api.observation.set("wide", {
    unsigned = 4294967295,
    safe = 9007199254740991,
    negative = -9007199254740991,
    binary64 = 1e20,
})
local saved, message = pcall(api.save.set, {value = 2147483648})
assert(not saved and string.find(tostring(message), "portable"))
end
return Game
"#;
    let mut runtime = EngineRuntime::load_source("ObservationBinary64", "main.luau", source, None).unwrap();

    let result = runtime.run(1, 42);

    assert!(result.ok, "{:?}", result.diagnostics);
    let values = &runtime.observe().observations["wide"];
    assert_eq!(values["unsigned"].as_f64(), Some(4_294_967_295.0));
    assert_eq!(values["safe"].as_f64(), Some(9_007_199_254_740_991.0));
    assert_eq!(values["negative"].as_f64(), Some(-9_007_199_254_740_991.0));
    assert_eq!(values["binary64"].as_f64(), Some(1e20));
}

#[test]
fn ui_set_root_validates_and_exposes_host_render_contract() {
    let source = r#"
local Game = {}
function Game.start(api)
api.ui.setRoot({
    kind = "screen",
    id = "dialogue",
    node = "intro",
    children = {
        { kind = "text", id = "speaker", rect = { x = 10, y = 70, width = 80, height = 10 }, text = "Mira" },
        { kind = "button", id = "choice", rect = { x = 10, y = 10, width = 35, height = 10 }, text = "Listen", action = "Continue" },
    },
})
end
function Game.update(_api, _dt) end
return Game
"#;
    let runtime = EngineRuntime::load_source("UiSmoke", "main.luau", source, None).unwrap();

    assert_eq!(
        runtime.observe().ui,
        Some(std::sync::Arc::new(UiTree::from_json(serde_json::json!({
            "kind": "screen",
            "id": "dialogue",
            "node": "intro",
            "children": [
                {"kind": "text", "id": "speaker", "rect": {"x": 10, "y": 70, "width": 80, "height": 10}, "text": "Mira"},
                {"kind": "button", "id": "choice", "rect": {"x": 10, "y": 10, "width": 35, "height": 10}, "text": "Listen", "action": "Continue"}
            ]
        })).unwrap()))
    );
}

#[test]
fn ui_set_root_rejects_unknown_nodes_with_runtime_diagnostic() {
    let source = r#"
local Game = {}
function Game.start(api)
api.ui.setRoot({
    kind = "screen", id = "screen", node = "intro",
    children = {{ kind = "not_a_ui_kind", id = "volume", rect = { x = 0, y = 0, width = 1, height = 1 }, text = "" }},
})
end
function Game.update(_api, _dt) end
return Game
"#;
    let error = match EngineRuntime::load_source("UiError", "main.luau", source, None) {
        Ok(_) => panic!("invalid UI root unexpectedly loaded"),
        Err(error) => error,
    };

    assert_eq!(error.code, "LUAU_RUNTIME_ERROR");
    assert!(error.explanation.contains("unsupported kind"));
}

#[test]
fn save_payload_round_trips_between_host_and_luau() {
    let source = r#"
local Game = {}
function Game.start(_api) end
function Game.update(api, _dt)
local loaded = api.save.get()
if loaded ~= nil then
    api.observation.set("loaded_node", loaded.node)
end
if api.input.isDown("Save") then
    api.save.set({ version = 1, node = "kind" })
end
end
return Game
"#;
    let mut runtime = EngineRuntime::load_source_with_seed("SaveSmoke", "main.luau", source, None, 42).unwrap();
    runtime.set_save_payload(Some(serde_json::json!({
        "version": 1,
        "node": "brave",
    })));
    runtime.set_input("Save", true);

    let report = runtime.run(1, 42).value.unwrap();

    assert_eq!(report.world.observations.get("loaded_node"), Some(&serde_json::json!("brave")));
    assert_eq!(
        report.save_payload,
        Some(serde_json::json!({
            "version": 1,
            "node": "kind",
        }))
    );
}

#[test]
fn seed_controls_luau_random_sequence() {
    let source = r#"
local Game = {}
function Game.start(api)
api.entity.spawn("player")
end
function Game.update(api, _dt)
local position = api.entity.getPosition("player")
position.x = api.random.nextFloat()
api.entity.setPosition("player", position)
end
return Game
"#;
    let mut left = EngineRuntime::load_source_with_seed("RandomSmoke", "main.luau", source, None, 7).unwrap();
    let mut right = EngineRuntime::load_source_with_seed("RandomSmoke", "main.luau", source, None, 7).unwrap();
    let mut different = EngineRuntime::load_source_with_seed("RandomSmoke", "main.luau", source, None, 8).unwrap();
    let left_digest = left.run(3, 7).value.unwrap().observation_digest;
    let right_digest = right.run(3, 7).value.unwrap().observation_digest;
    let different_digest = different.run(3, 8).value.unwrap().observation_digest;
    assert_eq!(left_digest, right_digest);
    assert_ne!(left_digest, different_digest);
}

fn write_audio_project(dir: &std::path::Path, script: &str, audio: &str) {
    fs::create_dir_all(dir.join("scripts")).unwrap();
    fs::write(
        dir.join("project.unone.json"),
        format!(
            r#"{{
            "name": "AudioTest",
            "entry_script": "scripts/main.luau",
            "audio": {audio}
        }}"#
        ),
    )
    .unwrap();
    fs::write(dir.join("scripts/main.luau"), script).unwrap();
}

/// A sound fired in `start` has no frame of its own to be observed on, so
/// clearing events before the first observation would lose it silently.
#[test]
fn a_sound_fired_in_start_is_still_heard_on_the_first_frame() {
    let dir = tempdir().unwrap();
    write_audio_project(
        dir.path(),
        r#"--!strict
local Game = {}
function Game.start(api)
api.audio.play("sfx://boot")
api.audio.loop("music://lobby", {category = "bgm"})
end
function Game.update(_api, _dt) end
return Game
"#,
        r#"{"categories": {"bgm": {"exclusive": true, "fade_out_frames": 30}}}"#,
    );
    let mut runtime = EngineRuntime::load(dir.path()).unwrap();

    let first = runtime.tick().unwrap();
    assert_eq!(first.audio_events.len(), 2, "{:?}", first.audio_events);
    assert_eq!(first.audio_events[0].asset, "sfx://boot");
    assert!(!first.audio_events[0].looping);
    assert_eq!(first.audio_loops.len(), 1);
    assert_eq!(first.audio_loops[0].phase, crate::audio::AudioPhase::Playing);

    let second = runtime.tick().unwrap();
    assert!(second.audio_events.is_empty(), "an event belongs to one frame only: {:?}", second.audio_events);
    assert_eq!(second.audio_loops.len(), 1, "a loop is state and survives the frame");
}

/// The rule a game cannot implement itself: the engine decides which track
/// survives the switch and on which frame the old one leaves.
#[test]
fn an_exclusive_switch_and_its_fade_are_decided_by_the_engine() {
    let dir = tempdir().unwrap();
    write_audio_project(
        dir.path(),
        r#"--!strict
local Game = {}
local frame = 0
function Game.start(api)
api.audio.loop("music://lobby", {category = "bgm"})
end
function Game.update(api, _dt)
frame += 1
if frame == 2 then
    api.audio.loop("music://game", {category = "bgm"})
end
end
return Game
"#,
        r#"{"categories": {"bgm": {"exclusive": true, "fade_out_frames": 3}}}"#,
    );
    let mut runtime = EngineRuntime::load(dir.path()).unwrap();

    runtime.tick().unwrap();
    let switched = runtime.tick().unwrap();
    assert_eq!(switched.audio_loops.len(), 2, "the old track is still fading");
    assert_eq!(switched.audio_loops[0].phase, crate::audio::AudioPhase::FadingOut);
    assert_eq!(switched.audio_loops[0].asset, "music://lobby");
    assert_eq!(switched.audio_loops[1].asset, "music://game");

    let mut assets = Vec::new();
    for _ in 0..4 {
        assets.push(runtime.tick().unwrap().audio_loops.iter().map(|source| source.asset.clone()).collect::<Vec<_>>());
    }
    assert_eq!(
        assets,
        vec![
            vec!["music://lobby".to_string(), "music://game".to_string()],
            vec!["music://game".to_string()],
            vec!["music://game".to_string()],
            vec!["music://game".to_string()],
        ],
        "fade starts at simulation frame 1 and completes at frame 4; completed-frame observations must not retain an expired loop"
    );
}

/// Adding audio must not change what a silent game observes, or every
/// existing baseline digest breaks for no reason.
#[test]
fn a_game_that_makes_no_sound_observes_exactly_what_it_did_before() {
    let mut runtime = EngineRuntime::load_source("SilentSmoke", "main.luau", IDLE_SCRIPT, None).unwrap();
    let snapshot = runtime.tick().unwrap();
    let json = serde_json::to_string(&snapshot).unwrap();
    assert!(!json.contains("audio_events"), "{json}");
    assert!(!json.contains("audio_loops"), "{json}");
}

/// A rule this build reserves but does not act on must fail the load; a
/// game that believes it configured ducking has no way to find out.
#[test]
fn a_reserved_audio_rule_fails_the_load_and_names_what_is_implemented() {
    let dir = tempdir().unwrap();
    write_audio_project(dir.path(), IDLE_SCRIPT, r#"{"categories": {"sfx": {"ducking": true}}}"#);
    let error = match EngineRuntime::load(dir.path()) {
        Ok(_) => panic!("a reserved rule must not load"),
        Err(error) => error,
    };
    assert_eq!(error.code, "AUDIO_RULE_NOT_IMPLEMENTED");
    assert!(error.explanation.contains("ducking"), "{}", error.explanation);
    assert!(error.explanation.contains("fade_out_frames"), "{}", error.explanation);
}

#[test]
fn a_disabled_audio_system_says_which_switch_turned_it_off() {
    let dir = tempdir().unwrap();
    fs::create_dir_all(dir.path().join("scripts")).unwrap();
    fs::write(
        dir.path().join("project.unone.json"),
        r#"{
            "name": "AudioOff",
            "entry_script": "scripts/main.luau",
            "systems": {"audio": false}
        }"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("scripts/main.luau"),
        r#"--!strict
local Game = {}
function Game.start(_api) end
function Game.update(api, _dt)
api.audio.play("sfx://click")
end
return Game
"#,
    )
    .unwrap();
    let error = EngineRuntime::load(dir.path()).unwrap().tick().unwrap_err();
    assert!(error.explanation.contains("SYSTEM_DISABLED") && error.explanation.contains("--id audio"), "{}", error.explanation);
}

#[test]
fn random_int_is_inclusive_and_rejects_invalid_range() {
    let mut rng = DeterministicRng::new(42);
    for _ in 0..100 {
        let value = rng.next_int(-2, 2).unwrap();
        assert!((-2..=2).contains(&value));
    }
    assert!(rng.next_int(2, -2).is_err());
}
