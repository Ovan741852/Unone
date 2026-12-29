use serde_json::json;
use unone_engine::HostProject;

#[test]
fn luau_can_follow_a_moving_emitter_and_finish_its_trail() {
    let script = r#"local Game={}
function Game.start(api)
 local handle=api.particle.play("trail",{x=0,y=0,z=0},42)
 assert(api.particle.move(handle,{x=5,y=0,z=0}))
 assert(api.particle.finish(handle))
 assert(not api.particle.move("unknown",{x=0,y=0,z=0}))
 api.observation.set("handle",handle)
end
function Game.update(api,dt) end
return Game"#;
    let mut definition: serde_json::Value = serde_json::from_str(include_str!("../../../tests/fixtures/spark.particle.json")).unwrap();
    definition["duration_frames"] = json!(12);
    definition["emitters"][0]["count"] = json!(1);
    definition["emitters"][0]["lifetime_frames"] = json!(3);
    definition["emitters"][0]["spread"] = json!({"x":0,"y":0,"z":0});
    definition["emitters"][0]["velocity_min"] = json!({"x":0,"y":0,"z":0});
    definition["emitters"][0]["velocity_max"] = json!({"x":0,"y":0,"z":0});
    definition["emitters"][0]["gravity"] = json!({"x":0,"y":0,"z":0});
    let payload = json!({
        "config":{"name":"particle-follow-test","entry_script":"main.luau"},
        "script":script,
        "scene":{"entities":[],"particle_effects":{"trail":definition}}
    });
    let mut runtime = HostProject::parse(&serde_json::to_vec(&payload).unwrap()).unwrap().into_runtime(42).unwrap();
    let first = runtime.tick().unwrap();
    assert_eq!(first.particles.len(), 1);
    assert_eq!(first.particles[0].position.x, 5.0);
    assert_eq!(runtime.tick().unwrap().particles.len(), 1);
    assert!(runtime.tick().unwrap().particles.is_empty());
}

/// Height is a place among the sprites of a flat scene, so nothing an emitter does may move a particle out of it.
#[test]
fn without_a_3d_camera_a_play_keeps_its_height() {
    let heights = |camera: serde_json::Value| {
        let script = r#"local Game={}
function Game.start(api) api.particle.play("ball",{x=0,y=0,z=0.4},42) end
function Game.update(api,dt) end
return Game"#;
        let mut definition: serde_json::Value = serde_json::from_str(include_str!("../../../tests/fixtures/spark.particle.json")).unwrap();
        definition["emitters"][0]["emission_shape"] = json!("sphere");
        definition["emitters"][0]["emission_radius"] = json!(20);
        definition["emitters"][0]["orbit_velocity"] = json!(4);
        definition["emitters"][0]["orbit_axis"] = json!({"x":0,"y":1,"z":0.3});
        let mut scene = json!({"entities":[],"particle_effects":{"ball":definition}});
        if !camera.is_null() {
            scene["camera3d"] = camera;
        }
        let payload = json!({"config":{"name":"flat-particles","entry_script":"main.luau"},"script":script,"scene":scene});
        let mut runtime = HostProject::parse(&serde_json::to_vec(&payload).unwrap()).unwrap().into_runtime(42).unwrap();
        runtime.tick().unwrap().particles.iter().map(|p| p.position.z).collect::<Vec<_>>()
    };
    let flat = heights(serde_json::Value::Null);
    assert!(flat.len() > 1 && flat.iter().all(|z| *z == 0.4), "{flat:?}");
    let deep = heights(json!({"position":{"x":0,"y":0,"z":50},"target":{"x":0,"y":0,"z":0}}));
    assert!(deep.iter().any(|z| (z - 0.4).abs() > 1.), "a 3D camera sees the depth: {deep:?}");
}
