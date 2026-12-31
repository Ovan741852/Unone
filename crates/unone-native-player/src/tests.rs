//! What the player accepts of a package, before any window.
use crate::{Package, ensure_gui_executable_path, ensure_native_supported};

#[test]
fn gui_executable_path_limit_counts_utf16_code_units() {
    let path = std::path::PathBuf::from(format!("C:/{}", "😀".repeat(130)));
    let error = ensure_gui_executable_path(&path).unwrap_err();
    assert!(error.contains("NATIVE_EXECUTABLE_PATH_TOO_LONG"));
    assert!(error.contains("--root data paths may remain long"));
}

#[test]
fn gui_executable_path_accepts_a_shallow_runtime() {
    ensure_gui_executable_path(std::path::Path::new(
        r"C:\Unone\runtime\unone-native-player.exe",
    ))
    .unwrap();
}

#[test]
fn native_runtime_starts_with_declared_shader_materials_so_game_can_receive_their_status() {
    let make = |scene| Package {
        on_demand: None, code: Default::default(),
        files: std::collections::BTreeMap::from([("content/project.json".into(), serde_json::to_vec(&serde_json::json!({
            "config":{"name":"native-shader-gate","entry_script":"main.luau"},
            "script":"return {start=function(api) end,update=function(api,dt) end}",
            "scene":scene
        })).unwrap())]),
        digest: "fixture".into(),
    };
    assert!(make(serde_json::json!({"entities":[]})).runtime(42).is_ok());
    assert!(make(serde_json::json!({"entities":[],"shader_materials":{"tint":{
        "fragment":"vec4 unoneShade(vec2 uv,vec4 color){return color;}"
    }}})).runtime(42).is_ok());
}

#[test]
fn a_precompiled_package_runs_like_its_source() {
    let main = "local counter = require('./world/counter')\nreturn {start=function(api) end,\nupdate=function(api,dt) counter.step(dt) api.observation.set('n', counter.n) end}";
    let modules = std::collections::BTreeMap::from([("world/counter.luau".to_string(),
        "local M = {n = 1}\nfunction M.step(dt) M.n = (M.n * 1.0001 + dt * 7) % 1000 end\nreturn M".to_string())]);
    let config = serde_json::json!({"name":"native-bytecode","entry_script":"scripts/main.luau"});
    let source = Package {
        on_demand: None, code: Default::default(),
        files: std::collections::BTreeMap::from([("content/project.json".into(),
            serde_json::to_vec(&serde_json::json!({"config":config,"script":main,"script_modules":modules})).unwrap())]),
        digest: "source".into(),
    };
    let codegen = cfg!(feature = "native-codegen");
    let entry = unone_engine::compile_production_script(main, codegen).unwrap();
    let compiled = unone_engine::compile_production_modules(&modules, codegen).unwrap();
    let payload = serde_json::json!({"config":config,
        "script_bytecode":{"source":"script.luaubc","format":entry.format,"byte_length":entry.bytes.len()},
        "script_module_bytecode":{"source":"script-modules.luaubc","format":compiled.format,"byte_length":compiled.bytes.len(),"modules":compiled.modules}});
    let precompiled = Package {
        on_demand: None, code: Default::default(),
        files: std::collections::BTreeMap::from([("content/project.json".into(), serde_json::to_vec(&payload).unwrap()),
            ("content/script.luaubc".into(), entry.bytes), ("content/script-modules.luaubc".into(), compiled.bytes)]),
        digest: "precompiled".into(),
    };
    let (mut a, mut b) = (source.runtime(42).unwrap(), precompiled.runtime(42).unwrap());
    for _ in 0..60 {
        a.tick_with_input(&Default::default()).unwrap();
        b.tick_with_input(&Default::default()).unwrap();
    }
    assert_eq!(unone_engine::observation_digest(&a.observe()).unwrap(), unone_engine::observation_digest(&b.observe()).unwrap());
}

#[test]
fn native_runtime_executes_builtin_passes_and_rejects_extensions() {
    let package = |passes: serde_json::Value| Package {
        on_demand: None, code: Default::default(),
        files: std::collections::BTreeMap::from([("content/project.json".into(), serde_json::to_vec(&serde_json::json!({
            "config":{"name":"native-pipeline-gate","entry_script":"main.luau",
                "render_pipeline":{"version":1,"passes":passes}},
            "script":"return {start=function(api) end,update=function(api,dt) end}"
        })).unwrap())]),
        digest: "fixture".into(),
    };
    assert!(package(serde_json::json!([{"id":"world","kind":"scene"},{"id":"occlusion","kind":"ao"},{"id":"haze","kind":"fog"},{"id":"glow","kind":"bloom"},{"id":"tone","kind":"tonemap"},
        {"id":"look","kind":"grade"},{"id":"edge","kind":"vignette"},{"id":"aa","kind":"fxaa"},{"id":"p","kind":"projected"},{"id":"hud","kind":"ui"}])).runtime(42).is_ok());
    for (kind, id) in [("studio.tint","tint"),("studio.crt","crt")] {
        let error = package(serde_json::json!([{"id":"world","kind":"scene"},{"id":id,"kind":kind}])).runtime(42).err().expect("native pass gate");
        assert!(error.contains("NATIVE_RENDER_PASS_UNSUPPORTED") && error.contains(id), "{error}");
    }
    assert!(package(serde_json::json!([{"id":"world","kind":"scene"},{"id":"tint","kind":"studio.tint","optional":true}])).runtime(42).is_ok());
}

#[test]
fn native_source_over_is_rejected_before_any_gpu_or_texture_preparation() {
    let runtime=unone_engine::EngineRuntime::load_source("blend","main.luau",
        "return {start=function()end,update=function()end}",None).unwrap();
    let mut snapshot=runtime.observe();
    let vertices:Vec<u8>=[0f32,0.,0.5,1.,0.,0.,1.,1.,1.,1.].into_iter().flat_map(f32::to_le_bytes).collect::<Vec<_>>().repeat(3);
    let indices=[0u32,1,2].into_iter().flat_map(u32::to_le_bytes).collect();
    let batch=unone_engine::ProjectedBatch::new("missing-on-purpose".into(),vertices,indices,0,false,false).unwrap();
    snapshot.projected_geometry.insert("alpha".into(),batch.clone());
    assert!(ensure_native_supported(&snapshot).is_ok(),"opaque retains existing admission");
    snapshot.projected_geometry.insert("alpha".into(),batch.with_blend(unone_engine::ProjectedBlend::SourceOver).unwrap());
    assert!(ensure_native_supported(&snapshot).unwrap_err().starts_with("PROJECTED_BLEND_UNSUPPORTED:"));
}

#[test]
fn runtime_meshes_are_admitted_with_either_camera() {
    let runtime=unone_engine::EngineRuntime::load_source("mesh-admission","main.luau",
        "return {start=function()end,update=function()end}",None).unwrap();
    let mut snapshot=runtime.observe();
    let mut script=unone_engine::EngineRuntime::load_source("mesh","main.luau",
        "return {start=function(api) local v=buffer.create(108) local i=buffer.create(12) buffer.writeu32(i,4,1) buffer.writeu32(i,8,2) \
         api.geometry3d.set('leaf',{vertices=v,indices=i,material={blend='transparent',order=4}}) end,update=function()end}",None).unwrap();
    script.tick_with_input(&Default::default()).unwrap();
    snapshot.geometry3d=script.observe().geometry3d;
    assert_eq!(snapshot.geometry3d.len(),1);
    assert!(ensure_native_supported(&snapshot).is_ok());
    snapshot.camera3d=Some(serde_json::from_value(serde_json::json!({"position":{"x":0,"y":0,"z":5},"target":{"x":0,"y":0,"z":0}})).unwrap());
    assert!(ensure_native_supported(&snapshot).is_ok());
}

#[test]
fn native_core_prepare_uses_verified_manifest_and_never_infers_gpu_readiness() {
    let package=Package {on_demand: None, code: Default::default(), files:std::collections::BTreeMap::from([
        ("content/project.json".into(),serde_json::to_vec(&serde_json::json!({
            "config":{"name":"manifest-catalog","entry_script":"main.luau"},
            "asset_catalog":[{"id":"forged","kind":"texture2d"}],
            "script":"return {start=function(api) local resource=api.sprite.prepare('atlas'); api.observation.set('state',api.sprite.status(resource).state); local sound=pcall(function() api.sprite.prepare('sound') end); local fake=pcall(function() api.sprite.prepare('forged') end); assert(not sound and not fake) end,update=function()end}"
        })).unwrap()),
        ("content/assets.json".into(),br#"{"assets":[{"id":"atlas","kind":"texture2d","source":"atlas.png"},{"id":"sound","kind":"audio","source":"sound.wav"}]}"#.to_vec()),
    ]),digest:"fixture".into()};
    let runtime=package.runtime(42).unwrap();
    assert_eq!(runtime.observe().observations["state"],serde_json::json!("loading"));
}

#[test]
fn native_accepts_kept_image_batches() {
    let source=r#"return {start=function(api)
        api.ui.imageBatch.define('shared',{bounds={x=0,y=0,width=10,height=10},quads={{asset='texture://missing',rect={x=0,y=0,width=10,height=10}}}})
        api.ui.setRoot({kind='screen',id='s',node='s',children={{kind='component',id='nested',component='group',rect={x=0,y=0,width=10,height=10},children={{kind='image_batch',id='art',rect={x=0,y=0,width=10,height=10},content='shared'}}}}})
        end,update=function()end}"#;
    let runtime=unone_engine::EngineRuntime::load_source("retained-ui","main.luau",source,None).unwrap();
    ensure_native_supported(&runtime.observe()).unwrap();
}

#[test]
fn native_pixel_snapped_ui_is_rejected_before_any_gpu_or_asset_preparation() {
    for snap in [false,true] {
        let source=r#"return {start=function(api)
            api.ui.setRoot({kind='screen',id='s',node='s',children={{kind='component',id='nested',component='group',rect={x=0,y=0,width=10,height=10},children={{kind='image_batch',id='art',rect={x=0,y=0,width=10,height=10},pixel_snap=SNAP,quads={{asset='texture://missing',rect={x=0,y=0,width=10,height=10}}}}}}}})
            end,update=function()end}"#.replace("SNAP",if snap {"true"}else{"false"});
        let runtime=unone_engine::EngineRuntime::load_source("snapped-ui","main.luau",source,None).unwrap();
        let result=ensure_native_supported(&runtime.observe());
        if snap {assert!(result.unwrap_err().starts_with("UI_HOST_CAPABILITY_UNSUPPORTED: image_batch pixel_snap"));}
        else {assert!(result.is_ok(),"unsnapped inline batches retain existing admission");}
    }
}
