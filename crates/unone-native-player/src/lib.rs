#![recursion_limit = "256"]
mod lod;
mod application;
mod keyboard;
mod mouse;
mod replay;
mod save;
mod audio;
mod particles;
mod render;
mod lighting;
mod gamepad;
mod environment;
mod projected;
mod presentation_raster;
mod recovery;
mod sprites;
mod sprite_resources;
mod startup;
mod ui;
mod host;
mod app;
mod describe;
mod events;
mod package;
mod report;
mod settings;
#[cfg(any(target_os = "ios", test))]
mod bundle_package;
#[cfg(target_os = "ios")]
pub mod embed;
use serde::Deserialize;
use serde_json::Value;
#[cfg(any(target_os = "ios", target_os = "android", test))]
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    cell::{OnceCell, RefCell},
    collections::BTreeMap,
    path::{Path, PathBuf},
    rc::Rc,
    time::Instant,
};
use unone_engine::{EngineRuntime, WindowsGpuMemory, WorldSnapshot};
use host::SharedWindow;
use package::PackageLoader;
use report::Samples;
use settings::{parse_args, tool_run, windows_gpu_memory};
use winit::event_loop::EventLoop;
type R<T> = Result<T, String>;
pub(crate) fn ensure_shader_backend(snapshot: &WorldSnapshot) -> R<()> {
    if let Some(tree)=&snapshot.ui {ui::ensure_retained_images_supported(tree)?;}
    if snapshot.projected_frame.is_some(){return Err("HOST_PROJECTED_FRAME_UNSUPPORTED: encoded reference Frame requires official WebGL2 profile".into());}
    // Retained meshes and camera curvature/rect are drawn by the official Web player only so far.
    if !snapshot.geometry3d.is_empty(){return Err("HOST_GEOMETRY3D_UNSUPPORTED: api.geometry3d meshes require the official Web player; export Web".into());}
    if !snapshot.data_textures.is_empty(){return Err("HOST_DATA_TEXTURE_UNSUPPORTED: api.texture data textures require the official Web player; export Web".into());}
    if snapshot.camera3d.as_ref().is_some_and(|c|c.curvature!=0.0||c.rect.is_some()||c.handedness!=unone_engine::CameraHandedness::Right){
        return Err("HOST_CAMERA_PROJECTION_UNSUPPORTED: camera curvature, rect and left handedness require the official Web player; export Web".into());
    }
    if snapshot.projected_geometry.values().any(|batch|batch.blend!=unone_engine::ProjectedBlend::Opaque) {
        return Err("PROJECTED_BLEND_UNSUPPORTED: source_over and add require the official WebGL projected renderer; native sRGB hardware blending does not implement the encoded-color contract".into());
    }
    // Native executes every built-in pass kind (ADR 0048); host extensions
    // are Web JavaScript modules.
    if let Some(pipeline) = &snapshot.render_pipeline {
        let unsupported: Vec<_> = pipeline.passes.iter()
            .filter(|pass| !unone_engine::BUILTIN_RENDER_PASSES.contains(&pass.kind.as_str()))
            .map(|pass| format!("{} ({})", pass.id, pass.kind)).collect();
        if !unsupported.is_empty() {
            return Err(format!("NATIVE_RENDER_PASS_UNSUPPORTED: native wgpu executes the built-in passes ({}) but not host extensions, which are Web modules; remove or export Web for {}", unone_engine::BUILTIN_RENDER_PASSES.join(", "), unsupported.join(", ")));
        }
    }
    // Declared or prepared unsupported materials are resource errors, rather
    // than a startup error before Game can receive their status. Direct visible
    // shader sprites still fail closed; managed ones never reach the draw list.
    if snapshot.entities.values().any(|entity| entity.sprite.as_ref().is_some_and(|s|s.visible)
        && entity.shader_material.is_some() && entity.sprite_appearance.is_none()) {
        return Err(sprite_resources::SHADER_UNSUPPORTED.into());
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

fn safe(s: &str) -> bool {
    !s.is_empty()
        && !s.contains(':')
        && !s.contains('\\')
        && !s.starts_with('/')
        && !s.split('/').any(|p| p == ".." || p == "." || p.is_empty())
}
pub struct Package {
    files: BTreeMap<String, Vec<u8>>,
    digest: String,
    on_demand: Option<OnDemandFiles>,
}
type DataReader = Box<dyn FnMut(&str) -> R<Vec<u8>>>;
struct LoadedPackage(Package, Option<DataReader>);

struct OnDemandFiles {
    entries: BTreeMap<String, (Value, Value, OnceCell<Vec<u8>>)>,
    read: DataReaderCell,
}
type DataReaderCell = Rc<RefCell<DataReader>>;

#[cfg(test)]
impl From<Package> for LoadedPackage {
    fn from(package: Package) -> Self {
        Self(package, None)
    }
}
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Settings {
    spatial_backend: Option<String>,
    input_sequence: Option<PathBuf>,
    width: Option<u32>,
    height: Option<u32>,
    frames: u64,
    warmup: u64,
    /// Explicit RNG seed; see `resolve_seed` for the default.
    seed: Option<u64>,
    headless: bool,
    fixed_tick: bool,
    prewarm_ticks: u64,
    capture_dir: Option<PathBuf>,
    freeze_simulation: bool,
    disable_lod: bool,
    measure_seconds: f64,
    /// `--error-policy package|strict`; see `recovery::resolve` for the default.
    error_policy: Option<String>,
    /// Explicit `--save` file; packaged Android settings cannot redirect saves.
    #[serde(skip)]
    save: Option<PathBuf>,
    /// Set by the native host before the first script starts, in stage percentages (L/T/R/B).
    #[serde(skip)]
    host_safe_area: Option<[f64; 4]>,
}

fn emit(v: &Value) {
    let text = serde_json::to_string(v).unwrap();
    println!("UNONE_NATIVE_REPORT {text}");
    #[cfg(target_os = "android")]
    unsafe {
        unsafe extern "C" {
            fn __android_log_write(priority: i32, tag: *const i8, text: *const i8) -> i32;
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

struct App {
    gpu_memory: WindowsGpuMemory,
    input_replay: Option<replay::InputSequence>,
    save: save::SaveFile,
    replay_pending_presentation: bool,
    host_input: unone_engine::InputFrame,
    pending_host_data: std::collections::BTreeMap<String, String>,
    #[cfg(target_os="ios")]
    embedded_pads: gamepad::EmbeddedPads,
    /// Live controllers, created on the first interactive tick.
    gamepads: Option<gamepad::Gamepads>,
    keyboard_input: keyboard::ActionQueue,
    mouse_right_input: mouse::ScreenButtonQueue,
    mouse_middle_input: mouse::ScreenButtonQueue,
    pointer_edges: std::collections::VecDeque<unone_engine::PointerInput>,
    world_pointer_owner: Option<u64>,
    ui_input: ui::PointerRouter,
    cursor: [f64; 2],
    package: Rc<Package>,
    runtime: EngineRuntime,
    snapshot: WorldSnapshot,
    settings: Settings,
    report: Option<PathBuf>,
    window: Option<SharedWindow>,
    renderer: Option<render::Renderer>,
    ready_emitted: bool,
    audio: audio::NativeAudio,
    last: Option<Instant>,
    units: u128,
    dropped: u64,
    drawn: u64,
    samples: Samples,
    boot: Instant,
    boot_ms: f64,
    error: Option<String>,
    paused: bool,
    capture_start: Option<Instant>,
    measured_ms: f64,
    measured_initial_frame: Option<u64>,
    captures: Vec<(String, f64)>,
    presentation_warnings: std::collections::BTreeSet<String>,
    quit_request_presented: bool,
    /// The policy this run sent to the runtime (None is strict) and why.
    error_policy: (Option<unone_engine::ErrorPolicy>, &'static str),
    recovery: recovery::RecoveryLog,
    /// Interactive play that failed after its first frame shows the error
    /// until the window closes (startup::Stopped).
    stopped: Option<startup::Stopped>,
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
        app.boot_ms = boot.elapsed().as_secs_f64() * 1000.;
        for i in 0..app.settings.frames + app.settings.warmup {
            let t = Instant::now();
            app.advance_tick()?;
            if i >= app.settings.warmup {
                app.samples.tick_ms.push(t.elapsed().as_secs_f64() * 1000.);
            }
        }
        app.finish();
        return Ok(());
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
        let home = std::env::var_os("HOME").map(PathBuf::from).ok_or("IOS_HOME_UNAVAILABLE")?;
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
        use std::cell::Cell;
        for (shared, payload, state) in [
            (false, b"abc", "ready"), (false, b"bad", "failed"), (true, b"abc", "ready"),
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
                "content/x.bin" => { seen.set(seen.get() + 1); Ok(payload.to_vec()) },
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
        // Visible direct shader sprites still fail closed (see the admission test below).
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
        assert!(super::ensure_shader_backend(&snapshot).is_ok(),"opaque retains existing admission");
        snapshot.projected_geometry.insert("alpha".into(),batch.with_blend(unone_engine::ProjectedBlend::SourceOver).unwrap());
        assert!(super::ensure_shader_backend(&snapshot).unwrap_err().starts_with("PROJECTED_BLEND_UNSUPPORTED:"));
    }

    #[test]
    fn native_shader_declarations_can_receive_resource_errors_but_direct_visible_shaders_fail_closed() {
        let scene=serde_json::from_value(serde_json::json!({"entities":[{"id":"actor","sprite":{"asset":"atlas","visible":false}}]})).unwrap();
        let runtime=unone_engine::EngineRuntime::load_source("shader-admission","main.luau",
            "return {start=function()end,update=function()end}",Some(scene)).unwrap();
        let mut snapshot=runtime.observe();
        unone_engine::Shared::make_mut(&mut snapshot.shader_materials).insert("custom".into(),serde_json::from_value(serde_json::json!({
            "fragment":"vec4 unoneShade(vec2 uv,vec4 color){return color;}","uniforms":{}})).unwrap());
        snapshot.entities.get_mut("actor").unwrap().shader_material=Some("custom".into());
        assert!(super::ensure_shader_backend(&snapshot).is_ok(),"unused materials must reach resource status admission");
        snapshot.entities.get_mut("actor").unwrap().sprite.as_mut().unwrap().visible=true;
        assert!(super::ensure_shader_backend(&snapshot).unwrap_err().starts_with("SHADER_BACKEND_UNSUPPORTED:"));
        snapshot.entities.get_mut("actor").unwrap().sprite_appearance=Some(unone_engine::SpriteAppearanceMetadata {resource:"1".into(),revision:1});
        assert!(super::ensure_shader_backend(&snapshot).is_ok(),"managed unsupported appearances are filtered and receive explicit error receipts");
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
    fn native_retained_ui_is_rejected_before_any_gpu_or_asset_preparation() {
        let source=r#"return {start=function(api)
            api.ui.imageBatch.define('shared',{bounds={x=0,y=0,width=10,height=10},quads={{asset='texture://missing',rect={x=0,y=0,width=10,height=10}}}})
            api.ui.setRoot({kind='screen',id='s',node='s',children={{kind='component',id='nested',component='group',rect={x=0,y=0,width=10,height=10},children={{kind='image_batch',id='art',rect={x=0,y=0,width=10,height=10},content='shared'}}}}})
            end,update=function()end}"#;
        let runtime=unone_engine::EngineRuntime::load_source("retained-ui","main.luau",source,None).unwrap();
        let mut snapshot=runtime.observe();
        assert!(super::ensure_shader_backend(&snapshot).unwrap_err().starts_with("UI_HOST_CAPABILITY_UNSUPPORTED: retained image_batch"));
        snapshot.ui=None;
        assert!(super::ensure_shader_backend(&snapshot).is_ok(),"unused definitions require no host rendering");
    }

    #[test]
    fn native_pixel_snapped_ui_is_rejected_before_any_gpu_or_asset_preparation() {
        for snap in [false,true] {
            let source=r#"return {start=function(api)
                api.ui.setRoot({kind='screen',id='s',node='s',children={{kind='component',id='nested',component='group',rect={x=0,y=0,width=10,height=10},children={{kind='image_batch',id='art',rect={x=0,y=0,width=10,height=10},pixel_snap=SNAP,quads={{asset='texture://missing',rect={x=0,y=0,width=10,height=10}}}}}}}})
                end,update=function()end}"#.replace("SNAP",if snap {"true"}else{"false"});
            let runtime=unone_engine::EngineRuntime::load_source("snapped-ui","main.luau",source,None).unwrap();
            let result=super::ensure_shader_backend(&runtime.observe());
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
        let report=super::recovery::report(play.error_policy.0.as_ref(),play.error_policy.1,play.snapshot.recovered_errors.as_ref());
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
        let replay=super::Settings {input_sequence:Some(inputs),fixed_tick:true,frames:5,..Default::default()};
        let (restored,report)=boot(replay,super::save::Store::PerProject(dir.join("Unone")));
        assert_eq!((restored,&report["enabled"],&report["disabled_reason"]),(serde_json::json!(0),&serde_json::json!(false),&serde_json::json!("input_replay")),"{report}");
        assert_eq!(std::fs::read_to_string(&default_file).unwrap(),r#"{"count":4}"#);
        // Ordinary play restores that same file.
        let (restored,report)=boot(Default::default(),super::save::Store::PerProject(dir.join("Unone")));
        assert_eq!((restored,&report["source"]),(serde_json::json!(4),&serde_json::json!("platform_default")),"{report}");
        assert_eq!(std::fs::read_to_string(&default_file).unwrap(),r#"{"count":6}"#);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
