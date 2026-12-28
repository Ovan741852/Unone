#![recursion_limit = "256"]
mod lod;
mod application;
mod asset_groups;
mod keyboard;
mod mouse;
mod physical;
mod replay;
mod save;
mod audio;
mod particles;
mod render;
mod ktx2;
mod lighting;
mod gamepad;
mod environment;
mod projected;
mod presentation_raster;
mod recovery;
mod sprites;
mod sprite_resources;
mod startup;
mod system_fonts;
mod ui;
mod host;
mod app;
mod describe;
mod events;
mod package;
#[cfg(any(embedded, test))]
mod prepare;
mod report;
mod settings;
#[cfg(any(embedded, test))]
mod bundle_package;
#[cfg(embedded)]
pub mod embed;
#[cfg(target_os = "macos")]
mod offscreen;
use serde_json::Value;
#[cfg(any(target_os = "ios", target_os = "android", test))]
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    path::Path,
    time::Instant,
};
use unone_engine::WorldSnapshot;
use app::App;
pub use package::Package;
use package::PackageLoader;
use settings::{Settings, parse_args, tool_run, windows_gpu_memory};
use winit::event_loop::EventLoop;
type R<T> = Result<T, String>;
/// Fail on what this host cannot present: Web-only UI, geometry, textures,
/// camera projections, blending and render pass extensions.
pub(crate) fn ensure_native_supported(snapshot: &WorldSnapshot) -> R<()> {
    if let Some(tree)=&snapshot.ui {ui::ensure_images_supported(tree)?;}
    if snapshot.projected_frame.is_some(){return Err("HOST_PROJECTED_FRAME_UNSUPPORTED: encoded reference Frame requires official WebGL2 profile".into());}
    render::ensure_scene_supported(snapshot)?;
    if snapshot.camera3d.as_ref().is_some_and(|c|c.curvature!=0.0||c.rect.is_some()||c.handedness!=unone_engine::CameraHandedness::Right){
        return Err("HOST_CAMERA_PROJECTION_UNSUPPORTED: camera curvature, rect and left handedness require the official Web player; export Web".into());
    }
    if snapshot.projected_geometry.values().any(|batch|batch.blend!=unone_engine::ProjectedBlend::Opaque) {
        return Err("PROJECTED_BLEND_UNSUPPORTED: source_over and add require the official WebGL projected renderer; native sRGB hardware blending does not implement the encoded-color contract".into());
    }
    // Native executes every built-in pass kind (ADR 0048); host extensions
    // are Web JavaScript modules, left out here when the game says it can do without them.
    if let Some(pipeline) = &snapshot.render_pipeline {
        let unsupported: Vec<_> = pipeline.passes.iter()
            .filter(|pass| !pass.optional && !unone_engine::BUILTIN_RENDER_PASSES.contains(&pass.kind.as_str()))
            .map(|pass| format!("{} ({})", pass.id, pass.kind)).collect();
        if !unsupported.is_empty() {
            return Err(format!("NATIVE_RENDER_PASS_UNSUPPORTED: native wgpu executes the built-in passes ({}) but not host extensions, which are Web modules; mark them \"optional\": true, remove them or export Web for {}", unone_engine::BUILTIN_RENDER_PASSES.join(", "), unsupported.join(", ")));
        }
    }
    Ok(())
}

fn hash(b: &[u8]) -> String {
    format!("{:x}", Sha256::digest(b))
}

fn ensure_gui_executable_path(path: &Path) -> R<()> {
    let length = path.to_string_lossy().encode_utf16().count();
    if length >= 260 {
        return Err(format!(
            "NATIVE_EXECUTABLE_PATH_TOO_LONG: canonical native executable path is {length} UTF-16 code units; Fix: install the native runtime in a shallow directory; --root data paths may remain long"
        ));
    }
    Ok(())
}

// Windows GUI startup only; headless and describe intentionally bypass this
// platform-specific executable-path guard.
#[cfg(target_os = "windows")]
fn check_gui_executable_path() -> R<()> {
    let executable = std::env::current_exe()
        .map_err(|error| format!("NATIVE_EXECUTABLE_PATH_UNAVAILABLE: {error}"))?
        .canonicalize()
        .map_err(|error| format!("NATIVE_EXECUTABLE_PATH_UNAVAILABLE: {error}"))?;
    ensure_gui_executable_path(&executable)
}

/// A relative package path with no drive, backslash, `.` or `..` part.
fn safe_package_path(s: &str) -> bool {
    !s.is_empty()
        && !s.contains(':')
        && !s.contains('\\')
        && !s.starts_with('/')
        && !s.split('/').any(|p| p == ".." || p == "." || p.is_empty())
}

fn emit(v: &Value) {
    let text = serde_json::to_string(v).unwrap();
    println!("UNONE_NATIVE_REPORT {text}");
    #[cfg(target_os = "android")]
    unsafe {
        unsafe extern "C" {
            fn __android_log_write(priority: i32, tag: *const std::ffi::c_char, text: *const std::ffi::c_char) -> i32;
        }
        let chars: Vec<_> = text.chars().collect();
        let parts = chars.len().div_ceil(800);
        for (i, chunk) in chars.chunks(800).enumerate() {
            let piece: String = chunk.iter().collect();
            let message = if parts == 1 {
                piece
            } else {
                format!("[part {}/{}] {}", i + 1, parts, piece)
            };
            let t = std::ffi::CString::new(message).unwrap();
            __android_log_write(4, c"UnoneNativePlayer".as_ptr(), t.as_ptr());
        }
    }
}

pub fn desktop() -> R<()> {
    if std::env::args().nth(1).as_deref() == Some("--describe") {
        let descriptor = describe::descriptor();
        println!("{descriptor}");
        return Ok(());
    }
    let boot = Instant::now();
    let root = std::env::current_exe()
        .map_err(|e| e.to_string())?
        .parent()
        .unwrap()
        .to_path_buf();
    let args: Vec<_> = std::env::args().skip(1).collect();
    let (root, settings, report) = parse_args(root, &args)?;
    let base = root.canonicalize().map_err(|e| e.to_string())?;
    let read = move |p: &str| -> R<Vec<u8>> {
        let path = base.join(p).canonicalize().map_err(|e| e.to_string())?;
        if !path.starts_with(&base) {
            return Err("NATIVE_PATH_ESCAPE".into());
        }
        std::fs::read(path).map_err(|e| e.to_string())
    };
    // Interactive play opens its window first and shows the startup screen
    // while it loads; tool runs start directly and exit with any error.
    if !tool_run(&settings) {
        #[cfg(target_os = "windows")]
        check_gui_executable_path()?;
        let mut launcher = startup::Launcher::new(Box::new(read), settings, report, boot, save::Store::desktop());
        let event_loop = EventLoop::new().map_err(|e| e.to_string())?;
        event_loop.run_app(&mut launcher).map_err(|e| e.to_string())?;
        return launcher.error().map_or(Ok(()), Err);
    }
    let package = Package::load(read)?;
    let mut app = App::new(package, settings, report, boot, save::Store::desktop())?;
    if app.settings.headless {
        return run_headless(&mut app, boot);
    }
    if app.settings.offscreen {
        #[cfg(target_os = "macos")]
        return offscreen::run(&mut app);
        #[cfg(not(target_os = "macos"))]
        return Err("OFFSCREEN_UNSUPPORTED: only the macOS player draws without a window".into());
    }
    #[cfg(target_os = "windows")]
    check_gui_executable_path()?;
    let event_loop = EventLoop::new().map_err(|e| e.to_string())?;
    event_loop.run_app(&mut app).map_err(|e| e.to_string())?;
    if let Some(e) = app.error {
        return Err(e);
    }
    Ok(())
}
/// A --headless run: the warmup and measured ticks without a window, then
/// the report. It ends like a GUI tool run: a failed tick stops it, and
/// that error, or one writing the report, is in the report and the result.
fn run_headless(app: &mut App, boot: Instant) -> R<()> {
    app.boot_ms = boot.elapsed().as_secs_f64() * 1000.;
    for i in 0..app.settings.frames + app.settings.warmup {
        let t = Instant::now();
        if let Err(error) = app.advance_tick() {
            app.error = Some(error);
            break;
        }
        if i >= app.settings.warmup {
            app.samples.tick_ms.push(t.elapsed().as_secs_f64() * 1000.);
        }
    }
    app.finish();
    app.error.clone().map_or(Ok(()), Err)
}
/// Mobile players keep the screen on while a game is open (Unone's default): a game
/// played without touching the screen, or watched, must not dim and lock. Called on
/// every resume, since the app may have been in the background.
pub(crate) fn keep_awake() {
    #[cfg(target_os = "ios")]
    unsafe {
        use objc2::{class, msg_send, runtime::{AnyObject, Bool}};
        let app: *mut AnyObject = msg_send![class!(UIApplication), sharedApplication];
        if !app.is_null() {
            let _: () = msg_send![app, setIdleTimerDisabled: Bool::YES];
        }
    }
}

/// iOS entry point, called from `main`. The exported game ships inside the app
/// bundle under `player/` (content, export.json and native-player.json, as in
/// the Android package); saves go to the app's own container. winit's iOS event
/// loop takes over the main thread and does not return.
#[cfg(target_os = "ios")]
pub fn ios_main() {
    let boot = Instant::now();
    let result = (|| -> R<()> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let bundle = exe.parent().ok_or("IOS_BUNDLE_MISSING: the executable has no parent directory")?;
        let base = bundle.join("player").canonicalize().map_err(|e| format!("IOS_BUNDLE_MISSING: player/ ({e})"))?;
        let read = move |p: &str| -> R<Vec<u8>> {
            let path = base.join(p).canonicalize().map_err(|e| format!("IOS_ASSET_MISSING: {p} ({e})"))?;
            if !path.starts_with(&base) {
                return Err("NATIVE_PATH_ESCAPE".into());
            }
            std::fs::read(path).map_err(|e| e.to_string())
        };
        let mut settings: Settings =
            serde_json::from_slice(&read("native-player.json")?).map_err(|e| e.to_string())?;
        // HOME is the app's sandbox container; deleting the app removes the save with it.
        let home = std::env::var_os("HOME").map(std::path::PathBuf::from).ok_or("IOS_HOME_UNAVAILABLE")?;
        // A packaged capture run cannot know the container path: a relative capture_dir
        // lands in Documents, where `devicectl device copy from` can fetch it.
        if let Some(dir) = settings.capture_dir.take() {
            settings.capture_dir = Some(if dir.is_relative() { home.join("Documents").join(dir) } else { dir });
        }
        let data = home.join("Library").join("Application Support").join("Unone");
        let store = match std::fs::create_dir_all(&data) {
            Ok(()) => save::Store::App(data),
            Err(e) => save::Store::Unavailable(format!("the app container is not writable: {e}")),
        };
        let documents = home.join("Documents");
        std::fs::create_dir_all(&documents).map_err(|e| e.to_string())?;
        let report = Some(documents.join("benchmark.json"));
        let event_loop = EventLoop::new().map_err(|e| e.to_string())?;
        if !tool_run(&settings) {
            let mut launcher = startup::Launcher::new(Box::new(read), settings, report, boot, store);
            event_loop.run_app(&mut launcher).map_err(|e| e.to_string())?;
            return launcher.error().map_or(Ok(()), Err);
        }
        let package = Package::load(read)?;
        let mut app = App::new(package, settings, report, boot, store)?;
        event_loop.run_app(&mut app).map_err(|e| e.to_string())?;
        Ok(())
    })();
    if let Err(e) = result {
        emit(&json!({"error":e,"host":"ios"}));
    }
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
fn android_main(android: winit::platform::android::activity::AndroidApp) {
    use std::io::Read;
    use winit::platform::android::EventLoopBuilderExtAndroid;
    let boot = Instant::now();
    let result = (|| -> R<()> {
        let assets = android.asset_manager();
        let mut read = move |p: &str| -> R<Vec<u8>> {
            let path = std::ffi::CString::new(format!("player/{p}")).map_err(|e| e.to_string())?;
            let mut asset = assets
                .open(&path)
                .ok_or_else(|| format!("ANDROID_ASSET_MISSING: {p}"))?;
            let mut bytes = vec![];
            asset.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
            Ok(bytes)
        };
        let settings: Settings =
            serde_json::from_slice(&read("native-player.json")?).map_err(|e| e.to_string())?;
        let report_dir = android
            .external_data_path()
            .or_else(|| android.internal_data_path())
            .ok_or("ANDROID_REPORT_DIRECTORY_UNAVAILABLE")?;
        std::fs::create_dir_all(&report_dir).map_err(|e| e.to_string())?;
        let report = Some(report_dir.join("benchmark.json"));
        // App-private storage: uninstalling the app removes the save with it.
        let store = match android.internal_data_path() {
            Some(dir) => save::Store::App(dir),
            None => save::Store::Unavailable("the activity has no internal data path".into()),
        };
        let event_loop = EventLoop::builder()
            .with_android_app(android)
            .build()
            .map_err(|e| e.to_string())?;
        if !tool_run(&settings) {
            let mut launcher = startup::Launcher::new(Box::new(read), settings, report, boot, store);
            event_loop.run_app(&mut launcher).map_err(|e| e.to_string())?;
            return launcher.error().map_or(Ok(()), Err);
        }
        let package = Package::load(read)?;
        let mut app = App::new(package, settings, report, boot, store)?;
        event_loop.run_app(&mut app).map_err(|e| e.to_string())?;
        Ok(())
    })();
    if let Err(e) = result {
        emit(&json!({"error":e,"host":"android"}));
    }
}

#[cfg(test)]
mod telemetry_tests {
    #[test]
    fn deferred_native_package_reads_and_verifies_each_requested_payload() {
        use super::*;
        use std::{cell::Cell, rc::Rc};
        for (shared, payload, state) in [
            (false, b"abc", "ready"), (false, b"bad", "failed"), (true, b"abc", "ready"), (false, b"...", "loading"),
        ] {
            let mut declarations = vec![json!({
                "id":"data://x","source":"x.bin","loader":"bytes","on_demand":true
            })];
            if shared {
                declarations.push(json!({"id":"data://also-eager","source":"x.bin","loader":"bytes"}));
            }
            let project = json!({"config":{"name":"native-lazy"}, "data_assets":declarations,
                "script": r#"
                    return {start=function(a) a.assets.request('data://x') end, update=function(a)
                        local state = a.assets.status('data://x').state
                        a.observation.set('state', state)
                        if state=='ready' then a.observation.set('value',buffer.tostring(a.assets.load('data://x'))) end
                    end}
                "#
            }).to_string().into_bytes();
            let manifest = json!({"files":[
                {"path":"content/project.json","bytes":project.len(),"sha256":hash(&project)},
                {"path":"content/x.bin","bytes":3,"sha256":hash(b"abc")}
            ]}).to_string().into_bytes();
            let reads = Rc::new(Cell::new(0));
            let seen = Rc::clone(&reads);
            let package = Package::load(move |path| match path {
                "export.json" => Ok(manifest.clone()),
                "content/project.json" => Ok(project.clone()),
                "content/x.bin" => {
                    seen.set(seen.get() + 1);
                    if payload == b"..." { Err(format!("{}: x.bin", package::ARRIVING)) } else { Ok(payload.to_vec()) }
                },
                _ => Err(path.into()),
            }).unwrap();
            let settings = Settings { headless: true, ..Default::default() };
            let mut app = App::new(package, settings, None, Instant::now(), save::Store::desktop()).unwrap();
            assert_eq!(reads.get(), usize::from(shared));
            app.advance_tick().unwrap();
            assert_eq!(app.snapshot.observations["state"], state);
            assert_eq!(reads.get(), 1);
            if state == "ready" {
                assert_eq!(app.snapshot.observations["value"], "abc");
            }
        }
    }
    #[test]
    fn a_replay_gets_on_demand_data_as_recorded_or_live_when_asked() {
        use crate::{App, Package, Settings, hash, save};
        let project = serde_json::json!({"config":{"name":"replay-lazy"},
            "data_assets":[{"id":"data://x","source":"x.bin","loader":"bytes","on_demand":true}],
            "script": r#"
                return {start=function(a) a.assets.request('data://x') end, update=function(a)
                    a.observation.set('state', a.assets.status('data://x').state)
                end}
            "#
        }).to_string().into_bytes();
        let manifest = serde_json::json!({"files":[
            {"path":"content/project.json","bytes":project.len(),"sha256":hash(&project)},
            {"path":"content/x.bin","bytes":3,"sha256":hash(b"abc")}
        ]}).to_string().into_bytes();
        let inputs = std::env::temp_dir().join(format!("unone-native-replay-lazy-{}.json", std::process::id()));
        std::fs::write(&inputs, "[]").unwrap();
        for (live_resources, state) in [(false, "loading"), (true, "ready")] {
            let (project, manifest) = (project.clone(), manifest.clone());
            let package = Package::load(move |path| match path {
                "export.json" => Ok(manifest.clone()),
                "content/project.json" => Ok(project.clone()),
                "content/x.bin" => Ok(b"abc".to_vec()),
                _ => Err(path.into()),
            }).unwrap();
            let settings = Settings { input_sequence: Some(inputs.clone()), live_resources, headless: true, fixed_tick: true, frames: 3, ..Default::default() };
            let mut app = App::new(package, settings, None, std::time::Instant::now(), save::Store::desktop()).unwrap();
            for _ in 0..3 { app.advance_tick().unwrap(); }
            assert_eq!(app.snapshot.observations["state"], state);
            assert_eq!(app.input_replay.as_ref().unwrap().report()["live_resources"], live_resources);
        }
        std::fs::remove_file(inputs).unwrap();
    }

    #[test]
    fn gui_executable_path_limit_counts_utf16_code_units() {
        let path = std::path::PathBuf::from(format!("C:/{}", "😀".repeat(130)));
        let error = super::ensure_gui_executable_path(&path).unwrap_err();
        assert!(error.contains("NATIVE_EXECUTABLE_PATH_TOO_LONG"));
        assert!(error.contains("--root data paths may remain long"));
    }

    #[test]
    fn gui_executable_path_accepts_a_shallow_runtime() {
        super::ensure_gui_executable_path(std::path::Path::new(
            r"C:\Unone\runtime\unone-native-player.exe",
        ))
        .unwrap();
    }

    #[test]
    fn native_runtime_starts_with_declared_shader_materials_so_game_can_receive_their_status() {
        let make = |scene| super::Package {
            on_demand: None,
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
        let source = super::Package {
            on_demand: None,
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
        let precompiled = super::Package {
            on_demand: None,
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
        let package = |passes: serde_json::Value| super::Package {
            on_demand: None,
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
        assert!(super::ensure_native_supported(&snapshot).is_ok(),"opaque retains existing admission");
        snapshot.projected_geometry.insert("alpha".into(),batch.with_blend(unone_engine::ProjectedBlend::SourceOver).unwrap());
        assert!(super::ensure_native_supported(&snapshot).unwrap_err().starts_with("PROJECTED_BLEND_UNSUPPORTED:"));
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
        assert!(super::ensure_native_supported(&snapshot).is_ok());
        snapshot.camera3d=Some(serde_json::from_value(serde_json::json!({"position":{"x":0,"y":0,"z":5},"target":{"x":0,"y":0,"z":0}})).unwrap());
        assert!(super::ensure_native_supported(&snapshot).is_ok());
    }

    #[test]
    fn native_core_prepare_uses_verified_manifest_and_never_infers_gpu_readiness() {
        let package=super::Package {on_demand: None, files:std::collections::BTreeMap::from([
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
        super::ensure_native_supported(&runtime.observe()).unwrap();
    }

    #[test]
    fn native_pixel_snapped_ui_is_rejected_before_any_gpu_or_asset_preparation() {
        for snap in [false,true] {
            let source=r#"return {start=function(api)
                api.ui.setRoot({kind='screen',id='s',node='s',children={{kind='component',id='nested',component='group',rect={x=0,y=0,width=10,height=10},children={{kind='image_batch',id='art',rect={x=0,y=0,width=10,height=10},pixel_snap=SNAP,quads={{asset='texture://missing',rect={x=0,y=0,width=10,height=10}}}}}}}})
                end,update=function()end}"#.replace("SNAP",if snap {"true"}else{"false"});
            let runtime=unone_engine::EngineRuntime::load_source("snapped-ui","main.luau",source,None).unwrap();
            let result=super::ensure_native_supported(&runtime.observe());
            if snap {assert!(result.unwrap_err().starts_with("UI_HOST_CAPABILITY_UNSUPPORTED: image_batch pixel_snap"));}
            else {assert!(result.is_ok(),"unsnapped inline batches retain existing admission");}
        }
    }

    #[test]
    fn replay_auto_backend_is_rejected_before_loading_script_or_input_file() {
        // Neither file exists: the stable backend gate must run before either
        // input decoding or Game.start can have observable side effects.
        let make=|presentation| super::Package {on_demand: None, digest:"fixture".into(),files:std::collections::BTreeMap::from([
            ("content/presentation.json".into(),serde_json::to_vec(&presentation).unwrap())])};
        for (configured,override_backend) in [("auto",None),("cpu",Some("auto".to_owned()))] {
            let settings=super::Settings {input_sequence:Some("absent-input-sequence.json".into()),
                spatial_backend:override_backend,fixed_tick:true,frames:1,..Default::default()};
            let error=super::App::new(make(serde_json::json!({"spatial_backend":configured})),settings,None,std::time::Instant::now(),
                super::save::Store::Unavailable("replay never resolves storage".into())).err().unwrap();
            assert!(error.contains("NATIVE_INPUT_SEQUENCE_SPATIAL_BACKEND"),"{error}");
        }
    }

    #[test]
    fn embedded_host_data_is_validated_replaced_and_consumed_once() {
        let payload = serde_json::json!({
            "config": {"name":"host-bridge","entry_script":"main.luau","systems":{"save":false,"physics2d":false,"physics3d":false}},
            "script": "local count=0; return {start=function() end, update=function(api) local v=api.input.getHostData('room'); if v then count+=1; api.observation.set('last',v.n) end; api.observation.set('count',count) end}"
        });
        let package = super::Package { on_demand: None, digest: "fixture".into(), files: std::collections::BTreeMap::from([
            ("content/project.json".into(), serde_json::to_vec(&payload).unwrap())
        ]) };
        let mut app = super::App::new(package, Default::default(), None, std::time::Instant::now(),
            super::save::Store::Unavailable("disabled".into())).unwrap();
        assert!(!app.set_host_data(" ", "{}"));
        assert!(!app.set_host_data("room", "{"));
        assert!(app.set_host_data("room", r#"{"n":1}"#));
        assert!(app.set_host_data("room", r#"{"n":2}"#));
        for _ in 0..3 { app.advance_tick().unwrap(); }
        assert_eq!(app.snapshot.observations["last"], 2);
        assert_eq!(app.snapshot.observations["count"], 1);
    }

    #[test]
    fn interactive_play_runs_the_package_error_policy_and_tool_runs_fail_fast() {
        // Ticks 2..3 publish over the screen's budget; tick 4 raises.
        let package=||super::Package {on_demand: None, digest:"fixture".into(),files:std::collections::BTreeMap::from([
            ("content/project.json".into(),serde_json::to_vec(&serde_json::json!({
                "config":{"name":"native-error-policy","entry_script":"main.luau","systems":{"save":false,"physics2d":false,"physics3d":false}},
                "script":r#"
local frame=0
local function screen(count)
    local children={}
    for i=1,count do children[i]={kind='panel',id='panel-'..i,rect={x=0,y=0,width=10,height=10}} end
    return {kind='screen',id='screen',node='screen',budget={max_nodes=2},children=children}
end
return {start=function(api) api.ui.setRoot(screen(1)) end,update=function(api)
    frame+=1
    api.observation.set('published',api.ui.setRoot(screen((frame==2 or frame==3) and 3 or 1)))
    if frame==4 then error('native boom') end
end}"#})).unwrap()),
            ("content/presentation.json".into(),serde_json::to_vec(&serde_json::json!({"error_policy":
                {"ui_capacity":"keep_previous","script_errors":"continue","max_consecutive_script_errors":60}})).unwrap())])};
        let boot=|settings:super::Settings|super::App::new(package(),settings,None,std::time::Instant::now(),
            super::save::Store::Unavailable("save disabled".into())).unwrap();
        let run=|app:&mut super::App,ticks:usize|(0..ticks).try_for_each(|_|app.advance_tick());
        let mut play=boot(Default::default());
        run(&mut play,6).unwrap();
        assert_eq!(play.snapshot.frame,6,"interactive play kept running");
        let report=super::recovery::report(play.error_policy.0.as_ref(),play.error_policy.1,super::recovery::all(play.snapshot.recovered_errors.as_ref(),&Default::default()));
        assert_eq!(report["source"],"package");
        assert_eq!(report["policy"]["ui_capacity"],"keep_previous");
        assert_eq!((report["recovered_errors"]["ui_rejections"].clone(),report["recovered_errors"]["script_errors"].clone()),(serde_json::json!(2),serde_json::json!(1)));
        assert_eq!(report["recovered_errors"]["last_ui_rejection"]["node"],"panel-3");
        assert_eq!(play.snapshot.ui.as_ref().unwrap().children.len(),1,"the previous screen stayed published");
        let mut tool=boot(super::Settings{headless:true,frames:6,..Default::default()});
        assert_eq!(tool.error_policy,(None,"tool_run"));
        let error=run(&mut tool,6).unwrap_err();
        assert!(error.contains("UI_NODE_LIMIT"),"{error}");
        let mut forced=boot(super::Settings{headless:true,frames:6,error_policy:Some("package".into()),..Default::default()});
        run(&mut forced,6).unwrap();
        assert_eq!(forced.snapshot.recovered_errors.as_ref().unwrap().script_errors,1);
        let mut strict=boot(super::Settings{error_policy:Some("strict".into()),..Default::default()});
        assert!(run(&mut strict,6).unwrap_err().contains("UI_NODE_LIMIT"));
    }

    #[test]
    fn native_save_is_written_restored_on_the_next_boot_and_untouched_by_replay() {
        let dir=std::env::temp_dir().join(format!("unone-native-save-boot-{}",std::process::id()));
        let _=std::fs::remove_dir_all(&dir);
        let package=||super::Package {on_demand: None, digest:"fixture".into(),files:std::collections::BTreeMap::from([("content/project.json".into(),serde_json::to_vec(&serde_json::json!({
            "config":{"name":"native-save","entry_script":"main.luau","systems":{"physics2d":false,"physics3d":false}},
            "scene":{"entities":[]},
            "script":r#"
local base,ticks=0,0
return {start=function(api)
    local saved=api.save.get()
    base=saved and saved.count or 0
    api.observation.set('restored',base)
end,update=function(api)
    ticks+=1
    -- From the third tick on, an identical payload is set again every tick.
    api.save.set({count=base+math.min(ticks,2)})
end}"#})).unwrap())])};
        let boot=|settings:super::Settings,store|{
            let mut app=super::App::new(package(),settings,None,std::time::Instant::now(),store).unwrap();
            for _ in 0..5 {app.advance_tick().unwrap();}
            (app.snapshot.observations["restored"].clone(),app.save.report())
        };
        let file=dir.join("nested/save.json");
        let explicit=||super::Settings {headless:true,frames:5,save:Some(file.clone()),..Default::default()};
        let no_store=||super::save::Store::Unavailable("--save is explicit".into());
        let (restored,report)=boot(explicit(),no_store());
        assert_eq!((restored,&report["restored"],&report["writes"]),(serde_json::json!(0),&serde_json::json!(false),&serde_json::json!(2)),"{report}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(),r#"{"count":2}"#);
        assert!(!dir.join("nested/save.json.tmp").exists());
        let (restored,report)=boot(explicit(),no_store());
        assert_eq!((restored,&report["restored"],&report["writes"]),(serde_json::json!(2),&serde_json::json!(true),&serde_json::json!(2)),"{report}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(),r#"{"count":4}"#);

        // Replay must ignore a save at the platform location ordinary play uses.
        let default_file=dir.join("Unone/native-save/save.json");
        std::fs::create_dir_all(default_file.parent().unwrap()).unwrap();
        std::fs::copy(&file,&default_file).unwrap();
        let inputs=dir.join("inputs.json");
        std::fs::write(&inputs,"[]").unwrap();
        let replay=|save|super::Settings {input_sequence:Some(inputs.clone()),fixed_tick:true,frames:5,save,..Default::default()};
        let (restored,report)=boot(replay(None),super::save::Store::PerProject(dir.join("Unone")));
        assert_eq!((restored,&report["enabled"],&report["disabled_reason"]),(serde_json::json!(0),&serde_json::json!(false),&serde_json::json!("input_replay")),"{report}");
        // One it is given is where it starts, every time: it writes nothing.
        for _ in 0..2 {
            let (restored,report)=boot(replay(Some(default_file.clone())),no_store());
            assert_eq!((restored,&report["enabled"],&report["restored"]),(serde_json::json!(4),&serde_json::json!(false),&serde_json::json!(true)),"{report}");
        }
        assert_eq!(std::fs::read_to_string(&default_file).unwrap(),r#"{"count":4}"#);
        // Ordinary play restores that same file.
        let (restored,report)=boot(Default::default(),super::save::Store::PerProject(dir.join("Unone")));
        assert_eq!((restored,&report["source"]),(serde_json::json!(4),&serde_json::json!("platform_default")),"{report}");
        assert_eq!(std::fs::read_to_string(&default_file).unwrap(),r#"{"count":6}"#);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_failed_headless_run_still_writes_its_report() {
        let dir=std::env::temp_dir().join(format!("unone-native-headless-fail-{}",std::process::id()));
        let _=std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let package=super::Package {on_demand: None, digest:"fixture".into(),files:std::collections::BTreeMap::from([("content/project.json".into(),serde_json::to_vec(&serde_json::json!({
            "config":{"name":"native-headless-fail","entry_script":"main.luau","systems":{"save":false,"physics2d":false,"physics3d":false}},
            "script":"local frame=0\nreturn {start=function(api) end,update=function(api) frame+=1 if frame==2 then error('headless boom') end end}"})).unwrap())])};
        let report=dir.join("report.json");
        let settings=super::Settings {headless:true,frames:3,..Default::default()};
        let mut app=super::App::new(package,settings,Some(report.clone()),std::time::Instant::now(),
            super::save::Store::Unavailable("save disabled".into())).unwrap();
        let error=super::run_headless(&mut app,std::time::Instant::now()).unwrap_err();
        assert!(error.contains("headless boom"),"{error}");
        // Like a failed GUI tool run: the report is written and names the error.
        let written:serde_json::Value=serde_json::from_slice(&std::fs::read(&report).unwrap()).unwrap();
        assert!(written["error"].as_str().unwrap().contains("headless boom"),"{written}");
        assert_eq!(written["frame"],1);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
