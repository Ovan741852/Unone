use serde_json::json;
use unone_engine::HostProject;

#[test]
fn lua_batch_copies_buffer_and_rejects_invalid_calls_atomically() {
    let script = r#"local G={}
function G.start(api)
 local b=buffer.create(24);buffer.writef32(b,12,10)
 local h=api.particle.play_batch("spark",b,42)
 buffer.writef32(b,12,900)
 for _,n in ipairs({0,11,13,49164}) do
  assert(not pcall(function() api.particle.play_batch("spark",buffer.create(n)) end))
 end
 assert(not pcall(function() api.particle.play_batch("missing",b) end))
 assert(api.particle.stats().active_handles==1)
 api.observation.set("handle",h)
end
function G.update(api,dt) end
return G"#;
    let definition: serde_json::Value = serde_json::from_str(include_str!("../../../tests/fixtures/spark.particle.json")).unwrap();
    let payload = json!({"config":{"name":"particle-batch-test","entry_script":"main.luau"},"script":script,"scene":{"entities":[],"particle_effects":{"spark":definition}}});
    let mut runtime = HostProject::parse(&serde_json::to_vec(&payload).unwrap()).unwrap().into_runtime(42).unwrap();
    let snapshot = runtime.tick().unwrap();
    assert!(!snapshot.particles.is_empty());
    assert!(snapshot.particles.iter().all(|p| p.position.x < 100.));
    let mut second = HostProject::parse(&serde_json::to_vec(&payload).unwrap()).unwrap().into_runtime(42).unwrap();
    assert_eq!(unone_engine::observation_digest(&snapshot).unwrap(), unone_engine::observation_digest(&second.tick().unwrap()).unwrap());
}

/// A tint and an overlay layer reach the snapshot from Luau, bad tints are refused there, and a game that uses
/// neither has the same bytes as one that names their defaults.
#[test]
fn lua_plays_carry_a_tint_and_the_layer() {
    let run = |layer: Option<&str>, options: &str| {
        let script = format!(
            r#"local G={{}}
function G.start(api)
 local p={{x=50,y=50,z=0}}
 for _,bad in ipairs({{{{r=2,g=1,b=1}},{{r=1,g=1}},{{r=1,g=1,b=1,a=1}},5}}) do
  local ok,why=pcall(api.particle.play,"spark",p,1,{{tint=bad}})
  assert(not ok and tostring(why):find("tint",1,true),tostring(why))
 end
 api.particle.play("spark",p,1{options})
 local b=buffer.create(12)
 api.particle.play_batch("spark",b,1{options})
 assert(api.particle.stats().active_handles==2)
end
function G.update(api,dt) end
return G"#
        );
        let mut definition: serde_json::Value = serde_json::from_str(include_str!("../../../tests/fixtures/spark.particle.json")).unwrap();
        definition["emitters"][0]["color_start"] = json!([1.0, 0.8, 0.4, 0.5]);
        definition["emitters"][0]["color_end"] = json!([1.0, 0.8, 0.4, 0.5]);
        if let Some(layer) = layer {
            definition["layer"] = json!(layer);
        }
        let payload = json!({"config":{"name":"particle-tint-test","entry_script":"main.luau"},"script":script,"scene":{"entities":[],"particle_effects":{"spark":definition}}});
        HostProject::parse(&serde_json::to_vec(&payload).unwrap()).unwrap().into_runtime(42).unwrap().tick().unwrap()
    };
    let plain = run(None, "");
    assert!(!serde_json::to_string(&plain).unwrap().contains("\"layer\":"));
    for same in [run(Some("world"), ""), run(None, ",{tint={r=1,g=1,b=1}}")] {
        assert_eq!(serde_json::to_vec(&plain).unwrap(), serde_json::to_vec(&same).unwrap());
        assert_eq!(unone_engine::observation_digest(&plain).unwrap(), unone_engine::observation_digest(&same).unwrap());
    }
    let over = run(Some("overlay"), ",{tint={r=0.5,g=0.25,b=0}}");
    assert_eq!(over.particles.len(), plain.particles.len());
    assert!(over.particles.iter().all(|p| p.color == [0.5, 0.2, 0.0, 0.5] && p.layer == unone_engine::ParticleLayer::Overlay));
}
