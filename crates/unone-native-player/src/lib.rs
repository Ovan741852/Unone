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
#[cfg(any(target_os = "ios", test))]
mod bundle_package;
#[cfg(target_os = "ios")]
pub mod embed;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    cell::{OnceCell, RefCell},
    collections::BTreeMap,
    io::Write,
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant},
};
use unone_engine::{EngineRuntime, HostProject, WindowsGpuMemory, WorldSnapshot};
use host::{HostLoop, SharedWindow};
#[cfg(target_os = "windows")]
use winit::platform::windows::WindowAttributesExtWindows;
use winit::{
    application::ApplicationHandler,
    event::{ElementState, WindowEvent},
    event_loop::{ActiveEventLoop, EventLoop},
    keyboard::{KeyCode, PhysicalKey},
    window::{Window, WindowId},
};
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
const NATIVE_RENDERER: &str = "wgpu-native-instanced";
const READY_CONTRACT: &str = "unone.native-ready.v1";

// Physical host keys are neutral action names; games map them to controls.
fn key_action(key: PhysicalKey) -> Option<&'static str> {
    match key {
        PhysicalKey::Code(code) => match code {
            KeyCode::ArrowLeft => Some("Left"), KeyCode::ArrowRight => Some("Right"),
            KeyCode::ArrowUp => Some("Up"), KeyCode::ArrowDown => Some("Down"),
            KeyCode::Delete => Some("Delete"), KeyCode::PageDown => Some("PageDown"),
            KeyCode::ShiftLeft => Some("ShiftLeft"), KeyCode::ShiftRight => Some("ShiftRight"),
            KeyCode::ControlLeft => Some("ControlLeft"), KeyCode::ControlRight => Some("ControlRight"),
            KeyCode::AltLeft => Some("AltLeft"), KeyCode::AltRight => Some("AltRight"),
            KeyCode::Numpad8 => Some("Numpad8"), KeyCode::Numpad2 => Some("Numpad2"),
            KeyCode::Numpad4 => Some("Numpad4"), KeyCode::Numpad6 => Some("Numpad6"),
            KeyCode::Numpad7 => Some("Numpad7"), KeyCode::Numpad9 => Some("Numpad9"),
            KeyCode::Minus => Some("Minus"), KeyCode::Equal => Some("Equal"),
            KeyCode::KeyA => Some("A"), KeyCode::KeyB => Some("B"), KeyCode::KeyC => Some("C"),
            KeyCode::KeyD => Some("D"), KeyCode::KeyE => Some("E"), KeyCode::KeyF => Some("F"),
            KeyCode::KeyG => Some("G"), KeyCode::KeyH => Some("H"), KeyCode::KeyI => Some("I"),
            KeyCode::KeyJ => Some("J"), KeyCode::KeyK => Some("K"), KeyCode::KeyL => Some("L"),
            KeyCode::KeyM => Some("M"), KeyCode::KeyN => Some("N"), KeyCode::KeyO => Some("O"),
            KeyCode::KeyP => Some("P"), KeyCode::KeyQ => Some("Q"), KeyCode::KeyR => Some("R"),
            KeyCode::KeyS => Some("S"), KeyCode::KeyT => Some("T"), KeyCode::KeyU => Some("U"),
            KeyCode::KeyV => Some("V"), KeyCode::KeyW => Some("W"), KeyCode::KeyX => Some("X"),
            KeyCode::KeyY => Some("Y"), KeyCode::KeyZ => Some("Z"),
            KeyCode::Digit0 => Some("0"), KeyCode::Digit1 => Some("1"), KeyCode::Digit2 => Some("2"),
            KeyCode::Digit3 => Some("3"), KeyCode::Digit4 => Some("4"), KeyCode::Digit5 => Some("5"),
            KeyCode::Digit6 => Some("6"), KeyCode::Digit7 => Some("7"), KeyCode::Digit8 => Some("8"),
            KeyCode::Digit9 => Some("9"), KeyCode::Space => Some("Space"), KeyCode::Enter => Some("Enter"),
            KeyCode::Escape => Some("Escape"), KeyCode::Insert => Some("Insert"),
            KeyCode::Home => Some("Home"), KeyCode::PageUp => Some("PageUp"),
            _ => None,
        },
        _ => None,
    }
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
/// Reads and verifies a package's content files against its manifest, a few
/// at a time, so the startup screen can show how far it has got.
pub(crate) struct PackageLoader<F> {
    read: F,
    digest: String,
    /// Content entries in manifest order: path, declared bytes, declared sha256.
    entries: Vec<(String, Value, Value)>,
    next: usize,
    files: BTreeMap<String, Vec<u8>>,
    loaded_bytes: u64,
    total_bytes: u64,
    deferred: BTreeMap<String, (Value, Value)>,
    startup: Option<Vec<String>>,
}
impl<F: FnMut(&str) -> R<Vec<u8>>> PackageLoader<F> {
    pub(crate) fn open(read: F) -> R<Self> {
        Self::open_with_startup(read, None)
    }
    pub(crate) fn open_with_startup(mut read: F, startup: Option<Vec<String>>) -> R<Self> {
        let manifest = read("export.json")?;
        let value: Value = serde_json::from_slice(&manifest).map_err(|e| e.to_string())?;
        let mut entries = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        for file in value["files"].as_array().ok_or("NATIVE_PACKAGE_INVALID")? {
            let path = file["path"].as_str().ok_or("NATIVE_PATH_MISSING")?;
            if !safe(path) {
                return Err("NATIVE_PATH_INVALID".into());
            }
            if !path.starts_with("content/") {
                continue;
            }
            if !seen.insert(path.to_owned()) {
                return Err("NATIVE_DUPLICATE_PATH".into());
            }
            entries.push((path.to_owned(), file["bytes"].clone(), file["sha256"].clone()));
        }
        let total_bytes = entries.iter().map(|entry| entry.1.as_u64().unwrap_or(0)).sum();
        let mut loader = Self {
            read, digest: hash(&manifest), entries, next: 0, files: BTreeMap::new(),
            loaded_bytes: 0, total_bytes, deferred: BTreeMap::new(), startup,
        };
        loader.select_deferred()?;
        Ok(loader)
    }
    fn select_deferred(&mut self) -> R<()> {
        #[derive(Deserialize)]
        struct Header {
            #[serde(default)]
            data_assets: Vec<unone_engine::DataAssetDecl>,
            script_bytecode: Option<unone_engine::ScriptBytecodeDecl>,
            script_module_bytecode: Option<unone_engine::ScriptModuleBytecodeDecl>,
        }
        let Some(index) = self
            .entries
            .iter()
            .position(|e| e.0 == "content/project.json")
        else {
            return Ok(());
        };
        self.load_entry(index)?;
        let header: Header = serde_json::from_slice(&self.files["content/project.json"])
            .map_err(|e| e.to_string())?;
        let mut paths: std::collections::BTreeSet<_> = header
            .data_assets
            .iter()
            .filter(|d| d.on_demand)
            .map(|d| d.source.clone())
            .collect();
        if paths.is_empty() {
            return Ok(());
        }
        for d in header.data_assets.iter().filter(|d| !d.on_demand) {
            paths.remove(&d.source);
        }
        if let Some(d) = header.script_bytecode {
            paths.remove(&d.source);
        }
        if let Some(d) = header.script_module_bytecode {
            paths.remove(&d.source);
        }
        // One physical file may also serve a startup texture, font or another
        // presentation resource. Keep it eager for that independent consumer.
        fn protect(value: &Value, paths: &mut std::collections::BTreeSet<String>) {
            match value {
                Value::String(s) => {
                    paths.remove(s);
                }
                Value::Array(items) => {
                    for item in items {
                        protect(item, paths);
                    }
                }
                Value::Object(fields) => {
                    for value in fields.values() {
                        protect(value, paths);
                    }
                }
                _ => {}
            }
        }
        for file in ["content/assets.json", "content/presentation.json"] {
            let Some(index) = self.entries.iter().position(|e| e.0 == file) else {
                continue;
            };
            self.load_entry(index)?;
            let mut json: Value =
                serde_json::from_slice(&self.files[file]).map_err(|e| e.to_string())?;
            if file == "content/assets.json"
                && let Some(assets) = json["assets"].as_array_mut()
            {
                for a in assets {
                    if a["kind"] == "data" && a["encoding"]["on_demand"] == true {
                        a.as_object_mut().unwrap().remove("source");
                    }
                }
            }
            protect(&json, &mut paths);
        }
        self.entries.retain(|(path, size, sha)| {
            if path
                .strip_prefix("content/")
                .is_some_and(|source| paths.contains(source))
                && !self.files.contains_key(path)
            {
                self.deferred
                    .insert(path.clone(), (size.clone(), sha.clone()));
                self.total_bytes -= size.as_u64().unwrap_or(0);
                false
            } else {
                true
            }
        });
        Ok(())
    }
    fn load_entry(&mut self, index: usize) -> R<()> {
        let (path, bytes_declared, sha_declared) = &self.entries[index];
        if self.files.contains_key(path) {
            return Ok(());
        }
        let bytes = (self.read)(path)?;
        if *sha_declared != hash(&bytes) || *bytes_declared != bytes.len() as u64 {
            return Err(format!("NATIVE_HASH_MISMATCH: {path}"));
        }
        self.loaded_bytes += bytes.len() as u64;
        self.files.insert(path.clone(), bytes);
        Ok(())
    }
    /// One verified file ahead of the rest; None when the manifest lacks it.
    pub(crate) fn file(&mut self, path: &str) -> R<Option<Vec<u8>>> {
        let Some(index) = self.entries.iter().position(|entry| entry.0 == path) else { return Ok(None) };
        self.load_entry(index)?;
        Ok(self.files.get(path).cloned())
    }
    /// Loads files until `budget` has passed (at least one); true when all are in.
    pub(crate) fn advance(&mut self, budget: Duration) -> R<bool> {
        if let Some(startup) = self.startup.take() {
            // Core metadata and the first screen's declared files are read before boot;
            // all other consumers resolve their bytes from the same pinned package.
            self.startup = Some(Vec::new());
            for path in ["content/project.json", "content/presentation.json", "content/assets.json", "content/image-assets.json"]
                .into_iter().chain(startup.iter().map(String::as_str)) {
                self.file(path)?;
            }
            return Ok(true);
        }
        let started = Instant::now();
        while self.next < self.entries.len() {
            self.load_entry(self.next)?;
            self.next += 1;
            if started.elapsed() >= budget {
                break;
            }
        }
        Ok(self.next == self.entries.len())
    }
    /// Loaded and declared bytes, then loaded and declared files.
    pub(crate) fn progress(&self) -> (u64, u64, usize, usize) {
        (self.loaded_bytes, self.total_bytes, self.files.len(), self.entries.len())
    }
    pub(crate) fn finish(mut self) -> R<LoadedPackage>
    where
        F: 'static,
    {
        while !self.advance(Duration::MAX)? {}
        presentation_raster::validate(
            self.files
                .get("content/presentation.json")
                .map(Vec::as_slice),
        )?;
        let deferred = self.deferred;
        let read: DataReaderCell = Rc::new(RefCell::new(Box::new(self.read)));
        let on_demand = self.startup.is_some().then(|| OnDemandFiles {
            entries: self.entries.into_iter()
                .filter(|(path, _, _)| !self.files.contains_key(path))
                .map(|(path, size, sha)| (path, (size, sha, OnceCell::new())))
                .collect(),
            read: Rc::clone(&read),
        });
        let lazy: DataReader = Box::new(move |source| {
            let path = format!("content/{source}");
            let (size, sha) = deferred
                .get(&path)
                .ok_or_else(|| format!("NATIVE_FILE_MISSING: {path}"))?;
            let bytes = (read.borrow_mut())(&path)?;
            if *sha != hash(&bytes) || *size != bytes.len() as u64 {
                return Err(format!("NATIVE_HASH_MISMATCH: {path}"));
            }
            Ok(bytes)
        });
        Ok(LoadedPackage(
            Package {
                files: self.files,
                digest: self.digest,
                on_demand,
            },
            Some(lazy),
        ))
    }
}
impl Package {
    fn load(read: impl FnMut(&str) -> R<Vec<u8>> + 'static) -> R<LoadedPackage> {
        PackageLoader::open(read)?.finish()
    }
    fn get(&self, path: &str) -> R<&[u8]> {
        if let Some(bytes) = self.files.get(path) { return Ok(bytes); }
        let on_demand = self.on_demand.as_ref().ok_or_else(|| format!("NATIVE_FILE_MISSING: {path}"))?;
        let (size, sha, cell) = on_demand.entries.get(path).ok_or_else(|| format!("NATIVE_FILE_MISSING: {path}"))?;
        if let Some(bytes) = cell.get() { return Ok(bytes); }
        let bytes = (on_demand.read.borrow_mut())(path)?;
        if *sha != hash(&bytes) || *size != bytes.len() as u64 {
            return Err(format!("NATIVE_HASH_MISMATCH: {path}"));
        }
        Ok(cell.get_or_init(|| bytes))
    }
    #[cfg(test)]
    fn runtime(&self, seed: u64) -> R<EngineRuntime> {
        let project=self.host_project()?;
        let data=self.data_assets(&project)?;
        Self::start(project,seed,None,data)
    }
    fn host_project(&self) -> R<HostProject> {
        let mut project=HostProject::parse(self.get("content/project.json")?).map_err(|e|e.explanation)?;
        // Core validates prepare() before Renderer exists. Resolve its catalog
        // from the same verified package manifest that the GPU adapter uses.
        if let Some(bytes)=self.files.get("content/assets.json") {
            let manifest:Value=serde_json::from_slice(bytes).map_err(|e|e.to_string())?;
            project.asset_catalog=manifest["assets"].as_array().ok_or("ASSET_MANIFEST_INVALID")?.iter()
                .filter(|asset| asset["kind"]=="texture2d").map(|asset| {
                Ok(unone_engine::AssetCatalogEntry {id:asset["id"].as_str().ok_or("ASSET_ID_MISSING")?.into(),
                    kind:asset["kind"].as_str().ok_or("ASSET_KIND_MISSING")?.into()})
            }).collect::<R<_>>()?;
        }
        Ok(project)
    }
    /// Hand eager data assets and precompiled scripts to the runtime by id.
    fn data_assets(&self, project:&HostProject) -> R<BTreeMap<String,Vec<u8>>> {
        project.staged_files().into_iter()
            .map(|(id, source)| Ok((id.to_string(), self.get(&format!("content/{source}"))?.to_vec())))
            .collect()
    }
    fn start(mut project:HostProject, seed:u64, viewport:Option<[u32;2]>, data:BTreeMap<String,Vec<u8>>)->R<EngineRuntime> {
        if let Some(size)=viewport {project.viewport_size=Some(size);}
        let runtime=project.into_runtime_with_data(seed, data)
            .map_err(|e| e.explanation)?;
        ensure_shader_backend(&runtime.observe())?;
        Ok(runtime)
    }
}
/// Replay, headless, frame- or time-limited measurement and capture runs. They
/// keep a fixed seed and the strict error policy, and never touch the save.
fn tool_run(settings: &Settings) -> bool {
    settings.input_sequence.is_some() || settings.headless || settings.frames > 0
        || settings.measure_seconds > 0. || settings.capture_dir.is_some()
}
/// Interactive play draws a fresh seed per launch, like the official Web player,
/// so shipped games do not repeat the same api.random rolls. Tool runs (replay,
/// headless, frame- or time-limited measurement, capture) keep the fixed seed 42
/// so reports and digests stay comparable. An explicit seed always wins.
fn resolve_seed(settings: &Settings) -> u64 {
    if let Some(seed) = settings.seed {
        return seed;
    }
    if tool_run(settings) {
        return 42;
    }
    use std::hash::{BuildHasher, Hasher};
    // RandomState is keyed from OS randomness per process; no extra dependency.
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    hasher.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos()));
    hasher.finish()
}

#[cfg(test)]
mod seed_tests {
    use super::{Settings, resolve_seed};

    #[test]
    fn play_draws_a_session_seed_while_tool_runs_and_explicit_seeds_are_fixed() {
        let play = Settings::default();
        assert_ne!(resolve_seed(&play), resolve_seed(&play));
        assert_eq!(resolve_seed(&Settings { seed: Some(7), headless: true, ..Default::default() }), 7);
        for tool in [
            Settings { headless: true, ..Default::default() },
            Settings { frames: 180, ..Default::default() },
            Settings { measure_seconds: 5., ..Default::default() },
            Settings { input_sequence: Some("inputs.json".into()), ..Default::default() },
            Settings { capture_dir: Some("captures".into()), ..Default::default() },
        ] {
            assert_eq!(resolve_seed(&tool), 42);
        }
        // Exported packages no longer pin a seed, so shipped play is random.
        let exported: Settings = serde_json::from_str(r#"{"frames":0,"warmup":60,"headless":false,"fixed_tick":false}"#).unwrap();
        assert_eq!(exported.seed, None);
    }
}

#[test]
fn installed_package_checks_later_files_on_first_use() {
    let project = b"{}".to_vec();
    let menu = b"menu".to_vec();
    let level = b"level".to_vec();
    let manifest = json!({"files":[
        {"path":"content/project.json","bytes":project.len(),"sha256":hash(&project)},
        {"path":"content/assets/menu.png","bytes":menu.len(),"sha256":hash(&menu)},
        {"path":"content/assets/level.png","bytes":level.len(),"sha256":hash(&level)}
    ]}).to_string().into_bytes();
    let reads = Rc::new(RefCell::new(Vec::<String>::new()));
    let log = Rc::clone(&reads);
    let read = move |path: &str| {
        log.borrow_mut().push(path.to_owned());
        Ok(match path {
            "export.json" => manifest.clone(),
            "content/project.json" => project.clone(),
            "content/assets/menu.png" => menu.clone(),
            "content/assets/level.png" => b"other".to_vec(),
            _ => return Err("unexpected read".into()),
        })
    };
    let LoadedPackage(package, _) = PackageLoader::open_with_startup(
        read, Some(vec!["content/assets/menu.png".into()])
    ).unwrap().finish().unwrap();
    assert_eq!(reads.borrow().as_slice(), ["export.json", "content/project.json", "content/assets/menu.png"]);
    assert_eq!(package.get("content/assets/menu.png").unwrap(), b"menu");
    assert!(package.get("content/assets/level.png").unwrap_err().starts_with("NATIVE_HASH_MISMATCH"));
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

fn windows_gpu_memory(presentation: &Value) -> R<WindowsGpuMemory> {
    let Some(profile) = presentation.get(WindowsGpuMemory::CONFIG_KEY) else {
        return Ok(WindowsGpuMemory::default());
    };
    if !cfg!(target_os = "windows") {
        return Err("WINDOWS_GPU_MEMORY_UNSUPPORTED: this player is not running on Windows".into());
    }
    WindowsGpuMemory::deserialize(profile)
        .map_err(|error| format!("WINDOWS_GPU_MEMORY_INVALID: {error}"))
}

#[cfg(test)]
#[test]
fn windows_gpu_memory_requires_an_explicit_supported_profile() {
    assert_eq!(windows_gpu_memory(&json!({})).unwrap(), WindowsGpuMemory::Performance);
    let compact = windows_gpu_memory(&json!({"windows_gpu_memory":"memory_usage"}));
    if cfg!(target_os = "windows") {
        assert_eq!(compact.unwrap(), WindowsGpuMemory::MemoryUsage);
        assert_eq!(windows_gpu_memory(&json!({"windows_gpu_memory":"performance"})).unwrap(), WindowsGpuMemory::Performance);
        for invalid in [Value::Null, json!(true), json!("balanced")] {
            assert!(windows_gpu_memory(&json!({"windows_gpu_memory":invalid})).unwrap_err().starts_with("WINDOWS_GPU_MEMORY_INVALID"));
        }
    } else {
        assert!(compact.unwrap_err().starts_with("WINDOWS_GPU_MEMORY_UNSUPPORTED"));
    }
}
// Keep development observation bounded during indefinitely running players.
#[derive(Default, Serialize)]
struct SampleWindow {
    values: Vec<f64>,
    cursor: usize,
}
impl SampleWindow {
    fn push(&mut self, value: f64) {
        if self.values.len() < 16384 {
            self.values.push(value);
        } else {
            self.values[self.cursor] = value;
            self.cursor = (self.cursor + 1) % 16384;
        }
    }
}
impl std::ops::Deref for SampleWindow {
    type Target = [f64];
    fn deref(&self) -> &[f64] {
        &self.values
    }
}
#[derive(Default, Serialize)]
struct Samples {
    interval_ms: SampleWindow,
    tick_ms: SampleWindow,
    render_submit_ms: SampleWindow,
    renderer_phases: BTreeMap<&'static str, SampleWindow>,
}
fn stats(v: &[f64]) -> Value {
    if v.is_empty() {
        return Value::Null;
    }
    let mut s = v.to_vec();
    s.sort_by(f64::total_cmp);
    json!({"count":s.len(),"mean_ms":s.iter().sum::<f64>()/s.len() as f64,"p95_ms":s[((s.len() as f64*0.95).ceil() as usize-1).min(s.len()-1)],"max_ms":s.last()})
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

fn readiness_declaration() -> Value {
    json!({
        "contract": READY_CONTRACT,
        "stdout_prefix": "UNONE_NATIVE_READY ",
        "emission": "once_after_first_render_ok_true",
        "requires_surface": true,
        "headless": "never_emits",
        "fields": [
            "contract",
            "package_sha256",
            "host",
            "renderer",
            "adapter",
            "resolution",
            "process_id"
        ]
    })
}

fn emit_ready(package_sha256: &str, renderer: &render::Renderer) {
    let value = json!({
        "contract": READY_CONTRACT,
        "package_sha256": package_sha256,
        "host": std::env::consts::OS,
        "renderer": NATIVE_RENDERER,
        "adapter": renderer.adapter(),
        "resolution": renderer.resolution(),
        "process_id": std::process::id()
    });
    println!("UNONE_NATIVE_READY {}", serde_json::to_string(&value).unwrap());
    let _ = std::io::stdout().flush();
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
impl App {
    fn sync_sprite_resources(&mut self)->R<()> {
        if let Some(renderer)=&mut self.renderer {
            let plan=self.runtime.sprite_resource_plan_since(renderer.sprite_plan_revision());
            renderer.sync_sprite_resources(&self.snapshot,plan,&self.package)?;
        }
        Ok(())
    }
    #[cfg(any(target_os = "ios", test))]
    fn set_host_data(&mut self, channel: &str, value: &str) -> bool {
        use unone_engine::{valid_host_data_channel, HOST_DATA_MAX_BYTES, HOST_DATA_MAX_CHANNELS};
        if self.input_replay.is_some() || !valid_host_data_channel(channel) || value.len() > HOST_DATA_MAX_BYTES
            || (!self.pending_host_data.contains_key(channel) && self.pending_host_data.len() >= HOST_DATA_MAX_CHANNELS)
            || serde_json::from_str::<serde_json::Value>(value).is_err() {
            return false;
        }
        self.pending_host_data.insert(channel.to_owned(), value.to_owned());
        true
    }

    /// Both GUI and headless replay use the kernel's normalized input entry point.
    fn advance_tick(&mut self) -> R<()> {
        self.sync_sprite_resources()?;
        let mut input = if let Some(replay) = &self.input_replay {
            replay.frame()
        } else {
            self.ui_input.reconcile(self.snapshot.ui.as_deref());
            if let Some(error) = self.ui_input.take_error() { return Err(error); }
            if let Some((action, down)) = self.ui_input.next_edge() {
                self.host_input.actions.insert(action, down);
            }
            let mut input = self.host_input.clone();
            input.host_data = std::mem::take(&mut self.pending_host_data);
            #[cfg(target_os="ios")]
            self.embedded_pads.apply(&mut input);
            // Independent held sources with the same action name combine by OR.
            for action in self.keyboard_input.tick_actions() {
                input.actions.insert(action.into(), true);
            }
            input.ui_sliders = self.ui_input.drain_sliders();
            let primary_edge = self.pointer_edges.pop_front();
            let (right_down,middle_down,secondary_screen)=mouse::tick_secondary(primary_edge.is_some(),&mut self.mouse_right_input,&mut self.mouse_middle_input);
            if right_down { input.actions.insert("MouseRight".into(), true); }
            if middle_down {input.actions.insert("MouseMiddle".into(),true);}
            // Measurement and report runs read no controllers, so their
            // results never depend on what is plugged in.
            if self.report.is_none() && !self.settings.headless {
                let pads = self.gamepads.get_or_insert_with(gamepad::Gamepads::new).poll();
                gamepad::apply(&pads, &mut input);
            }
            if let Some(pointer) = primary_edge {
                input.pointer = Some(pointer);
            } else if let Some([x, y]) = secondary_screen {
                // Secondary buttons expose coordinates without changing the
                // primary (left mouse/touch) pointer's down/pressed semantics.
                let down = input.pointer.as_ref().is_some_and(|pointer| pointer.down);
                input.pointer = Some(self.pointer_at(x, y, down));
            }
            input
        };
        // Presentation readiness is recorded input. A replay's own receipts
        // remain authoritative; never replace them with this machine's GPU.
        if self.input_replay.is_none() && let Some(renderer)=&mut self.renderer {
            input.presentation_resources=renderer.sprite_feedback(&self.snapshot);
        }
        self.snapshot = self.runtime.tick_with_input(&input).map_err(|error| error.explanation)?;
        for line in self.recovery.observe(self.snapshot.recovered_errors.as_ref(), Instant::now()) {
            recovery::warn(&line);
        }
        if let Some(replay) = &mut self.input_replay { replay.applied(); }
        self.save.persist(&self.runtime)
    }

    fn reset_input(&mut self) {
        self.ui_input.reset();
        self.keyboard_input.reset();
        self.mouse_right_input.reset();
        self.mouse_middle_input.reset();
        self.host_input = Default::default();
        self.pointer_edges.clear();
        self.world_pointer_owner = None;
    }
    // Same Camera2D mapping as the Web host; gameplay owns any 3D raycast policy.
    fn pointer_at(&self, x: f64, y: f64, down: bool) -> unone_engine::PointerInput {
        let c = &self.snapshot.camera;
        let size = self.window.as_ref().unwrap().inner_size();
        let h = c.view_height / c.zoom;
        unone_engine::PointerInput {
            position: unone_engine::Vec2 {
                x: c.position.x
                    + (x - 50.) / 100. * h * size.width as f64 / size.height.max(1) as f64,
                y: c.position.y + (y - 50.) / 100. * h,
            },
            down,
            screen_position: Some(unone_engine::Vec2 { x, y }),
        }
    }
    fn world_pointer(&mut self, x: f64, y: f64, down: bool, edge: bool) {
        let p = self.pointer_at(x, y, down);
        self.host_input.pointer = Some(p.clone());
        if edge {
            self.pointer_edges.push_back(p);
        }
    }
    fn new(
        package: impl Into<LoadedPackage>,
        mut settings: Settings,
        report: Option<PathBuf>,
        boot: Instant,
        store: save::Store,
    ) -> R<Self> {
        let LoadedPackage(package, lazy) = package.into();
        let package = Rc::new(package);
        if !settings.measure_seconds.is_finite() || settings.measure_seconds < 0. {
            return Err("INVALID_MEASUREMENT_DURATION".into());
        }
        let seed = resolve_seed(&settings);
        settings.seed = Some(seed);
        let presentation: Value = package.files.get("content/presentation.json")
            .map(|bytes| serde_json::from_slice(bytes)).transpose()
            .map_err(|e| e.to_string())?.unwrap_or_else(|| json!({}));
        let gpu_memory = windows_gpu_memory(&presentation)?;
        let spatial_backend = settings.spatial_backend.as_deref()
            .or_else(|| presentation.get("spatial_backend").and_then(Value::as_str)).unwrap_or("cpu");
        replay::validate_spatial_backend(settings.input_sequence.is_some(),spatial_backend)?;
        let input_replay = if let Some(path) = &settings.input_sequence {
            replay::validate_options(settings.fixed_tick, settings.warmup, settings.prewarm_ticks,
                settings.freeze_simulation, settings.frames, settings.measure_seconds)?;
            Some(replay::InputSequence::load(path)?)
        } else { None };
        let mut project = package.host_project()?;
        if let Some(safe_area) = settings.host_safe_area {
            project.viewport_safe_area = Some(safe_area);
        }
        let error_policy = recovery::resolve(settings.error_policy.as_deref(), tool_run(&settings), &presentation)?;
        project.error_policy = error_policy.0;
        let mut save = save::SaveFile::open(&settings, store, &project)?;
        project.restored_save = save.take_restored();
        let data = package.data_assets(&project)?;
        // The first window size: the command line's, else the project's design size, else 1280 x 720.
        if settings.width.is_none() && settings.height.is_none()
            && let Some(display) = project.config.display
        {
            settings.width = Some(display.width.get());
            settings.height = Some(display.height.get());
        }
        let mut runtime = Package::start(project,seed,Some([settings.width.unwrap_or(1280),settings.height.unwrap_or(720)]),data)?;
        if let Some(mut read) = lazy {
            let shared = Rc::clone(&package);
            runtime.set_data_asset_reader(move |source| match shared.files.get(&format!("content/{source}")) {
                Some(bytes) => Ok(bytes.clone()),
                None => read(source),
            });
        }
        match spatial_backend {
            "cpu" => {},
            "gpu" => runtime.set_spatial_executor(Box::new(unone_spatial_gpu::SpatialGpuExecutor::new()?))?,
            "auto" => {
                if let Ok(executor) = unone_spatial_gpu::SpatialGpuExecutor::new() {
                    runtime.set_spatial_executor(Box::new(executor))?;
                }
            },
            _ => return Err("SPATIAL_BACKEND_INVALID: expected cpu, gpu or auto".into()),
        }
        let mut snapshot = runtime.observe();
        for _ in 0..settings.prewarm_ticks {
            if snapshot.application.quit_requested { break; }
            snapshot = runtime.tick().map_err(|e| e.explanation)?;
        }
        // Game.start may already have replaced the restored payload.
        save.persist(&runtime)?;
        let audio = audio::NativeAudio::new(Rc::clone(&package));
        Ok(Self {
            gpu_memory,
            input_replay,
            save,
            replay_pending_presentation: false,
            package,
            ui_input: Default::default(),
            cursor: [0., 0.],
            host_input: Default::default(),
            pending_host_data: Default::default(),
            #[cfg(target_os="ios")]
            embedded_pads: Default::default(),
            gamepads: None,
            keyboard_input: Default::default(),
            mouse_right_input: Default::default(),
            mouse_middle_input:Default::default(),
            pointer_edges: Default::default(),
            world_pointer_owner: None,
            runtime,
            snapshot,
            settings,
            report,
            window: None,
            renderer: None,
            ready_emitted: false,
            audio,
            last: None,
            units: 0,
            dropped: 0,
            drawn: 0,
            samples: Default::default(),
            boot,
            boot_ms: 0.,
            error: None,
            paused: false,
            capture_start: None,
            measured_ms: 0.,
            measured_initial_frame: None,
            captures: Vec::new(),
            presentation_warnings: Default::default(),
            quit_request_presented: false,
            error_policy,
            recovery: Default::default(),
            stopped: None,
        })
    }
    /// Takes over the window and renderer that a startup screen or `resumed` opened.
    fn adopt(&mut self, window: SharedWindow, mut renderer: render::Renderer) -> R<()> {
        if renderer.memory_profile() != self.gpu_memory {
            return Err("WINDOWS_GPU_MEMORY_MISMATCH: startup and game device settings differ".into());
        }
        renderer.set_lod_enabled(!self.settings.disable_lod);
        let size = window.inner_size();
        replay::update_runtime_viewport(&mut self.runtime, self.input_replay.is_some(), size.width, size.height)?;
        self.snapshot = self.runtime.observe();
        self.window = Some(window);
        self.renderer = Some(renderer);
        self.audio.resume();
        self.boot_ms = self.boot.elapsed().as_secs_f64() * 1000.;
        Ok(())
    }
    fn draw_stopped(&mut self) {
        if let (Some(stopped), Some(renderer), Some(window)) = (&mut self.stopped, &self.renderer, &self.window)
            && let Err(error) = stopped.draw(renderer, window.scale_factor())
        {
            eprintln!("{error}");
        }
    }
    fn capture_frame(&mut self) -> R<()> {
        let Some(dir) = &self.settings.capture_dir else {
            return Ok(());
        };
        let now = Instant::now();
        let start = *self.capture_start.get_or_insert(now);
        let time = now.duration_since(start).as_secs_f64();
        if self.captures.last().is_some_and(|(_, t)| time - *t < 0.1) {
            return Ok(());
        }
        if self.captures.is_empty() {
            std::fs::create_dir(dir).map_err(|e| format!("CAPTURE_DIRECTORY: {e}"))?;
        }
        let name = format!("frame-{:06}.png", self.captures.len());
        self.renderer
            .as_mut()
            .ok_or("CAPTURE_REQUIRES_RENDERER")?
            .capture(&dir.join(&name))?;
        self.captures.push((name, time));
        Ok(())
    }
    fn finish(&mut self) {
        // Read the renderer's pool before report capture allocates its own
        // render target and staging buffer. This is not process memory or VRAM.
        let gpu_allocator = if self.report.is_some() {
            self.renderer.as_ref().and_then(render::Renderer::gpu_allocator_report)
        } else {
            None
        };
        if let Some(dir) = self
            .settings
            .capture_dir
            .as_ref()
            .filter(|_| !self.captures.is_empty())
        {
            let result=std::fs::write(dir.join("frames.json"),serde_json::to_vec_pretty(&json!({"frames":self.captures,"timing":"wall clock seconds from first capture; includes readback/PNG overhead"})).unwrap());
            if let Err(e) = result {
                self.error = Some(format!("CAPTURE_MANIFEST: {e}"));
            }
        }

        if let (Some(r), Some(path)) = (&mut self.renderer, &self.report) {
            if let Err(e) = r.capture(&path.with_extension("png")) {
                self.error = Some(e);
            }
        }
        let r = self.renderer.as_ref();
        let mut value = json!({"host":std::env::consts::OS,"renderer":if self.settings.headless{"none"}else{"wgpu-native-instanced"},"native_codegen_compiled":cfg!(feature="native-codegen"),"profile":if cfg!(debug_assertions){"debug"}else{"release"},"adapter":r.map(|r|r.adapter()),"resolution":r.map(|r|r.resolution()),"bloom_enabled":r.map(|r|r.bloom_enabled()),"simulation_hz_measured":self.measured_initial_frame.map(|f|(self.snapshot.frame-f) as f64*1000./self.measured_ms.max(0.001)),"measured_seconds":self.measured_ms/1000.,"package_sha256":self.package.digest,"boot_ms":self.boot_ms,"frame":self.snapshot.frame,"observation_digest":unone_engine::observation_digest(&self.snapshot).ok(),"battle":self.snapshot.observations.get("battle"),"fx":self.snapshot.observations.get("fx"),"particle_count":self.snapshot.particles.len(),"camera3d":self.snapshot.camera3d,"observations":self.snapshot.observations,"heightfield_revisions":self.snapshot.heightfields.iter().map(|(id,field)|(id,field.revision())).collect::<BTreeMap<_,_>>(),"drawn":self.drawn,"dropped_ticks":self.dropped,"submitted_instances_last_frame":r.map(|r|r.stats.submitted),"draw_calls_last_frame":r.map(|r|r.stats.draws),"upload_bytes_last_frame":r.map(|r|r.stats.uploaded),"mesh_triangles_last_frame":r.map(|r|r.stats.triangles),"lod_instances_last_frame":r.map(|r|r.stats.lod_counts),"presentation_batches":r.map(|r|r.presentation_report(&self.snapshot)),"projected_buffer_bytes_last_frame":r.map(|r|r.projected_buffer_bytes()),"instance_prepare_ms_last_frame":r.map(|r|r.stats.lod_ms),"presentation_warnings":self.presentation_warnings,"interval":stats(&self.samples.interval_ms),"tick":stats(&self.samples.tick_ms),"render_submit":stats(&self.samples.render_submit_ms),"renderer_cpu_phases":self.samples.renderer_phases.iter().map(|(k,v)|(*k,stats(v))).collect::<BTreeMap<_,_>>(),"fps":if self.samples.interval_ms.is_empty(){0.}else{1000.*self.samples.interval_ms.len() as f64/self.samples.interval_ms.iter().sum::<f64>()},"error":self.error,"measurement":{"timing_window_capacity":16384,"seed":self.settings.seed,"warmup_presentations":self.settings.warmup,"prewarm_ticks":self.settings.prewarm_ticks,"fixed_tick":self.settings.fixed_tick,"gpu_time_available":false,"submitted_is_not_visible_count":true,"render_submit_includes_driver_wait":true,"digest_outside_timing":true,"capture_enabled":self.settings.capture_dir.is_some(),"freeze_simulation":self.settings.freeze_simulation,"lod_enabled":!self.settings.disable_lod}});
        value["audio"] = self.audio.report();
        value["application"] = json!(self.snapshot.application);
        value["quit_request_presented"] = json!(self.quit_request_presented);
        value["spatial"] = self.runtime.spatial_report();
        value["save"] = self.save.report();
        value["error_policy"] = recovery::report(self.error_policy.0.as_ref(), self.error_policy.1, self.snapshot.recovered_errors.as_ref());
        value["sprite_resources"] = r.map(|r|r.sprite_resource_report()).unwrap_or(Value::Null);
        value["windows_gpu_memory"] = if cfg!(target_os = "windows") {
            json!(r.map(|r| r.memory_profile()))
        } else {
            Value::Null
        };
        value["gpu_allocator"] = json!(gpu_allocator);
        if let Some(replay) = &self.input_replay {
            value["input_replay"] = replay.report();
            value["input_replay"]["successful_presentations"] = json!(self.drawn);
            value["input_replay"]["gpu_readiness_emitted"] = json!(self.ready_emitted);
        }
        if let Some(path) = &self.report {
            if let Err(e) = std::fs::write(path, serde_json::to_vec_pretty(&value).unwrap()) {
                self.error = Some(format!("NATIVE_REPORT_WRITE_FAILED: {e}"));
                value["error"] = json!(self.error);
            }
        }
        emit(&value);
    }
    fn fail(&mut self, e: String, event_loop: &dyn HostLoop) {
        // Interactive play keeps the window open on the error, like the Web
        // player; tool runs exit at once with it.
        if !tool_run(&self.settings) && self.renderer.is_some() && self.stopped.is_none() {
            self.stopped = Some(startup::Stopped::new(&self.package, &e));
            self.error = Some(e);
            self.finish();
            self.draw_stopped();
            return;
        }
        self.error = Some(e);
        self.finish();
        event_loop.exit();
    }
}
// The player's reactions to its host, shared by winit's event loop (below) and embed.rs.
impl App {
    pub(crate) fn on_resumed(&mut self, event_loop: &dyn HostLoop) {
        keep_awake();
        if self.window.is_some() {
            self.paused = false;
            self.last = None;
            return;
        }
        let result = (|| -> R<_> {
            let mut attributes = Window::default_attributes().with_title("Unone Native Player");
            // A phone's window is its whole screen: on iOS a requested size shrinks it to a corner.
            if !cfg!(target_os = "ios") {
                attributes = attributes.with_inner_size(winit::dpi::PhysicalSize::new(
                    self.settings.width.unwrap_or(1280), self.settings.height.unwrap_or(720)));
            }
            // The native player has no file-import contract. Keep Windows OLE
            // drag/drop registration disabled; this does not affect rendering.
            #[cfg(target_os = "windows")]
            {
                attributes = attributes.with_drag_and_drop(false);
                if self.input_replay.is_some() {
                    attributes = attributes.with_active(false);
                }
            }
            let window = event_loop.create_window(attributes)?;
            let renderer =
                pollster::block_on(render::Renderer::new(window.clone(), &self.package, self.gpu_memory))?;
            Ok((window, renderer))
        })();
        match result.and_then(|(window, renderer)| self.adopt(window, renderer)) {
            // Back from a suspend (the window was dropped): play on from now, without
            // catching up the time spent in the background. Leaving paused set froze
            // the game after the app returned to the foreground.
            Ok(()) => {
                self.paused = false;
                self.last = None;
            }
            Err(e) => self.fail(e, event_loop),
        }
    }
    pub(crate) fn on_suspended(&mut self) {
        self.reset_input();
        self.renderer = None;
        self.window = None;
        self.last = None;
        self.units = 0;
        self.paused = true;
        self.audio.pause();
    }
    pub(crate) fn on_window_event(&mut self, event_loop: &dyn HostLoop, id: WindowId, event: WindowEvent) {
        if self.window.as_ref().is_none_or(|w| w.id() != id) {
            return;
        }
        if self.stopped.is_some() {
            match event {
                WindowEvent::CloseRequested => event_loop.exit(),
                WindowEvent::Resized(size) => {
                    if let Some(renderer) = &mut self.renderer { renderer.resize(size.width, size.height); }
                    self.draw_stopped();
                }
                WindowEvent::RedrawRequested => self.draw_stopped(),
                _ => {}
            }
            return;
        }
        match event {
            WindowEvent::CloseRequested => {
                self.finish();
                event_loop.exit();
            }
            WindowEvent::Resized(s) => {
                // A game that keeps its design shape holds the window to it, following
                // the side the user dragged (a height-only drag sets the width); the
                // corrected size arrives as another Resized.
                if let Some(display) = self.runtime.display().filter(|display| display.aspect == unone_engine::AspectMode::Keep)
                    && s.width > 0 && s.height > 0 && self.input_replay.is_none()
                {
                    let aspect = display.aspect_ratio();
                    let [was_width, was_height] = self.renderer.as_ref().map_or([s.width, s.height], |r| r.resolution());
                    let (width, height) = if s.width.abs_diff(was_width) >= s.height.abs_diff(was_height) {
                        (s.width, (f64::from(s.width) / aspect).round().max(1.0) as u32)
                    } else {
                        ((f64::from(s.height) * aspect).round().max(1.0) as u32, s.height)
                    };
                    if (width.abs_diff(s.width) > 1 || height.abs_diff(s.height) > 1) && let Some(window) = &self.window {
                        let _ = window.request_inner_size(winit::dpi::PhysicalSize::new(width, height));
                    }
                }
                if let Err(e) = replay::update_runtime_viewport(&mut self.runtime,self.input_replay.is_some(),s.width,s.height) {
                    self.fail(e, event_loop);
                    return;
                }
                if let Some(r) = &mut self.renderer {
                    r.resize(s.width, s.height);
                }
            }
            WindowEvent::KeyboardInput { event, .. } if self.input_replay.is_none() => {
                let pressed = event.state == ElementState::Pressed;
                if application::escape_quits(&self.snapshot.application, event.physical_key, pressed) {
                    self.finish();
                    event_loop.exit();
                    return;
                }
                let action = key_action(event.physical_key);
                if let Some(a) = action {
                    // Always accept a release, including an Escape held while
                    // the game switches back to the legacy quit policy.
                    if a != "Escape" || self.snapshot.application.escape_behavior == unone_engine::EscapeBehavior::Action || !pressed {
                        self.keyboard_input.event(a, pressed);
                    }
                }
            }
            WindowEvent::CursorMoved { position, .. } if self.input_replay.is_none() => {
                let size = self.window.as_ref().unwrap().inner_size();
                self.cursor = [
                    position.x / size.width.max(1) as f64 * 100.,
                    100. - position.y / size.height.max(1) as f64 * 100.,
                ];
                if !self.ui_input.move_pointer(0, self.cursor[0], self.cursor[1])
                    && self.world_pointer_owner.is_none_or(|id| id == 0) {
                    self.world_pointer(
                        self.cursor[0],
                        self.cursor[1],
                        self.world_pointer_owner == Some(0),
                        false,
                    );
                }
            }
            WindowEvent::MouseInput {
                state,
                button: winit::event::MouseButton::Left,
                ..
            } if self.input_replay.is_none() => {
                if state == ElementState::Pressed {
                    if !self.ui_input.down(
                        self.snapshot.ui.as_deref(),
                        0,
                        self.cursor[0],
                        self.cursor[1],
                    ) && self.world_pointer_owner.is_none()
                    {
                        self.world_pointer_owner = Some(0);
                        self.world_pointer(self.cursor[0], self.cursor[1], true, true);
                    }
                } else if !self.ui_input.up_at(0, self.cursor[0], self.cursor[1]) && self.world_pointer_owner == Some(0) {
                    self.world_pointer_owner = None;
                    self.world_pointer(self.cursor[0], self.cursor[1], false, true);
                }
            }
            WindowEvent::MouseInput {
                state,
                button: winit::event::MouseButton::Right,
                ..
            } if self.input_replay.is_none() => {
                // Do not send secondary clicks through the primary UI router.
                self.mouse_right_input.event(state == ElementState::Pressed, self.cursor);
            }
            WindowEvent::MouseInput {state,button:winit::event::MouseButton::Middle,..} if self.input_replay.is_none()=>{
                self.mouse_middle_input.event(state==ElementState::Pressed,self.cursor);
            }
            WindowEvent::Touch(touch) if self.input_replay.is_none() => {
                let size = self.window.as_ref().unwrap().inner_size();
                let x = touch.location.x / size.width.max(1) as f64 * 100.;
                let y = 100. - touch.location.y / size.height.max(1) as f64 * 100.;
                let id = touch.id.wrapping_add(1);
                match touch.phase {
                    winit::event::TouchPhase::Started => {
                        if !self.ui_input.down(self.snapshot.ui.as_deref(), id, x, y)
                            && self.world_pointer_owner.is_none()
                        {
                            self.world_pointer_owner = Some(id);
                            self.world_pointer(x, y, true, true);
                        }
                    }
                    winit::event::TouchPhase::Ended | winit::event::TouchPhase::Cancelled => {
                        let captured = if touch.phase == winit::event::TouchPhase::Cancelled {
                            self.ui_input.cancel(id)
                        } else { self.ui_input.up_at(id, x, y) };
                        if !captured && self.world_pointer_owner == Some(id) {
                            self.world_pointer_owner = None;
                            self.world_pointer(x, y, false, true);
                        }
                    }
                    winit::event::TouchPhase::Moved => {
                        if !self.ui_input.move_pointer(id, x, y) && self.world_pointer_owner == Some(id) {
                            self.world_pointer(x, y, true, false);
                        }
                    }
                }
            }
            WindowEvent::Focused(false) => self.reset_input(),
            WindowEvent::RedrawRequested => {
                if self.paused {
                    return;
                }
                // The UIKit safe rectangle can change while the drawable keeps the same size.
                #[cfg(target_os = "ios")]
                if self.input_replay.is_none()
                    && let Some(safe) = self.window.as_ref().and_then(|window| window.system_safe_area())
                    && self.settings.host_safe_area != Some(safe)
                {
                    let [left, top, right, bottom] = safe;
                    if let Err(e) = self.runtime.set_viewport_safe_area(left, top, right, bottom) {
                        self.fail(e.explanation, event_loop);
                        return;
                    }
                    self.settings.host_safe_area = Some(safe);
                }
                let now = Instant::now();
                let elapsed = self.last.replace(now).map_or(Duration::ZERO, |v| now - v);
                self.units += elapsed.as_nanos() * 60;
                let due = self.units / 1_000_000_000;
                self.units %= 1_000_000_000;
                let steps = if self.settings.freeze_simulation || self.snapshot.application.quit_requested {
                    0
                } else if self.input_replay.is_some() && self.replay_pending_presentation {
                    // Retry a lost/timeout surface without consuming another input.
                    0
                } else if self.settings.fixed_tick {
                    1
                } else {
                    self.dropped += due.saturating_sub(5) as u64;
                    due.min(5) as usize
                };
                let measuring = self.drawn >= self.settings.warmup;
                if measuring {
                    self.measured_initial_frame
                        .get_or_insert(self.snapshot.frame);
                }
                for _ in 0..steps {
                    let t = Instant::now();
                    if let Err(error) = self.advance_tick() {
                        self.fail(error, event_loop);
                        return;
                    }
                    self.replay_pending_presentation = self.input_replay.is_some();
                    if measuring {
                        self.samples.tick_ms.push(t.elapsed().as_secs_f64() * 1000.);
                    }
                    if self.snapshot.application.quit_requested { break; }
                }
                self.audio.sync(&self.snapshot);
                for effect in &self.snapshot.effects {
                    self.presentation_warnings.insert(format!(
                        "NATIVE_PRESENTATION_UNSUPPORTED: Effekseer effect '{}' is not rendered by this host",
                        effect.asset
                    ));
                }
                for entity in self.snapshot.entities.values() {
                    if let Some(animation) = &entity.animation {
                        self.presentation_warnings.insert(format!(
                            "NATIVE_PRESENTATION_UNSUPPORTED: Spine animation '{}' on '{}' is not rendered by this host",
                            animation.animation, entity.id
                        ));
                    }
                }
                if let Err(error)=self.sync_sprite_resources() {
                    self.fail(error,event_loop);return;
                }
                let start = Instant::now();
                let rendered = self.renderer.as_mut().unwrap().render(&self.snapshot, &self.package);
                match rendered {
                    Ok(true) => {
                        self.replay_pending_presentation = false;
                        if !self.ready_emitted {
                            emit_ready(&self.package.digest, self.renderer.as_ref().unwrap());
                            self.ready_emitted = true;
                        }
                        self.drawn += 1;
                        if let Err(e) = self.capture_frame() {
                            self.fail(e, event_loop);
                            return;
                        }
                        if measuring {
                            for (name, ms) in self.renderer.as_ref().unwrap().cpu_phases() {
                                self.samples
                                    .renderer_phases
                                    .entry(name)
                                    .or_default()
                                    .push(ms);
                            }
                            self.measured_ms += elapsed.as_secs_f64() * 1000.;
                            self.samples.interval_ms.push(elapsed.as_secs_f64() * 1000.);
                            self.samples
                                .render_submit_ms
                                .push(start.elapsed().as_secs_f64() * 1000.);
                        }
                        if application::finish_requested(&self.snapshot.application, true, self.settings.headless) {
                            self.quit_request_presented = true;
                            self.finish();
                            event_loop.exit();
                            return;
                        }
                    }
                    Ok(false) => {}
                    Err(e) => {
                        self.fail(e, event_loop);
                        return;
                    }
                }
                if (self.settings.frames > 0
                    && self.drawn >= self.settings.frames + self.settings.warmup)
                    || (self.settings.measure_seconds > 0.
                        && self.measured_ms >= self.settings.measure_seconds * 1000.)
                {
                    self.finish();
                    event_loop.exit();
                    // winit cannot leave the iOS event loop: a finished measurement or
                    // capture run would keep drawing and report again on every frame.
                    #[cfg(target_os = "ios")]
                    std::process::exit(0);
                }
            }
            _ => {}
        }
    }
    pub(crate) fn on_about_to_wait(&mut self) {
        if !self.paused && self.stopped.is_none() {
            if let Some(w) = &self.window {
                w.request_redraw();
            }
        }
    }
}
impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        self.on_resumed(event_loop)
    }
    fn suspended(&mut self, _: &ActiveEventLoop) {
        self.on_suspended()
    }
    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        self.on_window_event(event_loop, id, event)
    }
    fn about_to_wait(&mut self, _: &ActiveEventLoop) {
        self.on_about_to_wait()
    }
}
pub fn desktop() -> R<()> {
    if std::env::args().nth(1).as_deref() == Some("--describe") {
        let mut descriptor =
            json!({"compiled_systems":unone_engine::compiled_systems(),"runtime_packages":unone_engine::compiled_runtime_packages(&unone_engine::SystemSettings::default()),"renderer":NATIVE_RENDERER,"readiness":readiness_declaration(),"decoders":["unone-mesh-json","png-rgb-rgba","jpeg-rgba","webp-rgba","svg-static","audio-rodio"],"presentation":["mesh3d","instances3d","heightfield","sprite2d","particle","ui","bloom"],"bloom":{"implementation":"quarter-resolution threshold + separable blur + composite","configured_by":"player.presentation.json:bloom","static_until_relaunch":true},"ui":{"backend":"cpu-raster-wgpu-overlay","retained_image_batch":{"supported":false,"error":"UI_HOST_CAPABILITY_UNSUPPORTED","required_host":"official-web"},"image_batch_pixel_snap":{"supported":false,"error":"UI_HOST_CAPABILITY_UNSUPPORTED","required_host":"official-web"},"nodes":["text","button","image","panel","slider","combobox","component"],"images":["png","jpeg","svg-static"],"input":"mouse/touch semantic down-up; rectangular reverse-order hit testing","font":"system fallback or packaged presentation.ui.fonts TTF/OTF family/weight aliases; legacy font_source supported","styles":"typed leaf typography and box styles; vertical design units; explicit font size never shrinks","limitations":["UI redraws/uploads the full surface when the tree changes","File drag/drop is not a supported input contract; Windows OLE registration is disabled","Spine skeletal animation and Effekseer effects still require their native runtimes","Physical Android/iOS GPU coverage is device-specific; BlueStacks release evidence is tracked separately","Windows GUI launch rejects a canonical executable path of 260 or more UTF-16 code units; install the runtime shallow, while long --root data paths remain supported"]},"audio":{"implementation":"rodio/cpal native output","status":"host-adapter"},"dev_tools":false,"preview_tools":false,"native_codegen_compiled":cfg!(feature="native-codegen"),"profile":if cfg!(debug_assertions){"debug"}else{"release"}})
        ;
        descriptor["input_replay"] = replay::declaration();
        descriptor["save"] = save::declaration();
        descriptor["error_policy"] = recovery::declaration();
        descriptor["sprite_resources"] = sprite_resources::declaration();
        descriptor["input_replay"]["ordered_physical"]=json!({"live":"unsupported","normalized_core_replay":true,"text_ime":false});
        descriptor["projected_geometry"]=json!({"format":unone_engine::PROJECTED_FORMAT,"vertex_stride":40,"depth":"0..W","uv":"official mesh,bottom-left","color_mode":["linear","encoded"],"filter":["nearest","linear"],"sampling_space":["linear","encoded"],"address_mode":["clamp","repeat"],"alpha_cutoff":"0..1(default0.05);strict less-than discards","material_defaults":{"color_mode":"linear","filter":"nearest","sampling_space":"linear","address_mode":"clamp","alpha_cutoff":0.05},"blend":"opaque/cutout only; no blendlist","projection":"clip-space passthrough;no camera,culling,lighting or fog","world3d_visibility":true,"viewport":"physical pixels with revision"});
        descriptor["presentation"].as_array_mut().unwrap().push(json!("projected_geometry"));
        descriptor["projected_geometry"]["alpha_compare"]=json!(["greater_equal","greater"]);
        descriptor["projected_geometry"]["material_defaults"]["alpha_compare"]=json!("greater_equal");
        descriptor["projected_geometry"]["material_defaults"]["blend"]=json!("opaque");
        descriptor["projected_geometry"]["source_over"]=json!({"supported":false,"error":"PROJECTED_BLEND_UNSUPPORTED","phase":"before_GPU_prepare","reason":"native sRGB hardware blending does not implement encoded-color source-over parity"});
        descriptor["projected_geometry"]["add"]=json!({"supported":false,"error":"PROJECTED_BLEND_UNSUPPORTED","phase":"before_GPU_prepare","reason":"native sRGB hardware blending does not implement encoded-color additive parity"});
        descriptor["raster"]=json!({"sample_count":{"omitted":1,"false":1,"true":4},"antialias":{"omitted":"single_sample","false":"single_sample","true":"msaa_4x_world_and_sprites"},"unsupported_adapter":"single_sample","static_until_relaunch":true});
        descriptor["raster"]["projected_raster"]=json!({"omitted":"native_host_raster","explicit":"unsupported_package_admission","before_runtime_or_gpu":true});
        descriptor["raster"]["projected_material_profile"]=json!({"omitted":"legacy_unchanged","explicit":"unsupported_package_admission","snapshot":"unsupported_before_GPU_prepare"});
        descriptor["spatial"] = json!({"api_version":1,"backends":["cpu","wgpu"],"default":"cpu","configured_by":"player.presentation.json:spatial_backend or --spatial-backend cpu|gpu|auto"});
        if cfg!(target_os = "windows") {
            descriptor["windows_gpu_memory"] = json!({
                "config_key": WindowsGpuMemory::CONFIG_KEY,
                "profiles": [WindowsGpuMemory::Performance, WindowsGpuMemory::MemoryUsage],
                "default": WindowsGpuMemory::default(),
            });
        }
        println!("{descriptor}");
        return Ok(());
    }
    let boot = Instant::now();
    let mut root = std::env::current_exe()
        .map_err(|e| e.to_string())?
        .parent()
        .unwrap()
        .to_path_buf();
    let mut settings = Settings {
        warmup: 60,
        ..Default::default()
    };
    let mut report = None;
    let args: Vec<_> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--disable-lod" => settings.disable_lod = true,
            "--freeze-simulation" => settings.freeze_simulation = true,
            "--headless" => settings.headless = true,
            "--fixed-tick" => settings.fixed_tick = true,
            "--seconds" | "--capture-dir" | "--root" | "--frames" | "--warmup" | "--seed"
            | "--report" | "--prewarm-ticks" | "--width" | "--height" | "--input-sequence" | "--spatial-backend"
            | "--save" | "--error-policy" => {
                let key = &args[i];
                i += 1;
                let v = args.get(i).ok_or("NATIVE_ARGUMENT_VALUE_REQUIRED")?;
                match key.as_str() {
                    "--spatial-backend" => settings.spatial_backend = Some(v.clone()),
                    "--error-policy" => settings.error_policy = Some(v.clone()),
                    "--root" => root = v.into(),
                    "--report" => report = Some(PathBuf::from(v)),
                    "--save" => settings.save = Some(PathBuf::from(v)),
                    "--input-sequence" => settings.input_sequence = Some(PathBuf::from(v)),
                    "--width" | "--height" => {
                        let pixels: u32 = v.parse().map_err(|_| "INVALID_WINDOW_SIZE")?;
                        if !(180..=7680).contains(&pixels) { return Err("INVALID_WINDOW_SIZE: use 180..7680 pixels".into()); }
                        if key == "--width" { settings.width = Some(pixels); }
                        else { settings.height = Some(pixels); }
                    }
                    "--seconds" => {
                        settings.measure_seconds =
                            v.parse().map_err(|_| "INVALID_MEASUREMENT_DURATION")?
                    }
                    "--capture-dir" => settings.capture_dir = Some(PathBuf::from(v)),
                    "--prewarm-ticks" => {
                        settings.prewarm_ticks = v.parse().map_err(|_| "INVALID_PREWARM")?
                    }
                    "--frames" => settings.frames = v.parse().map_err(|_| "INVALID_FRAMES")?,
                    "--warmup" => settings.warmup = v.parse().map_err(|_| "INVALID_WARMUP")?,
                    _ => settings.seed = Some(v.parse().map_err(|_| "INVALID_SEED")?),
                }
            }
            _ => return Err(format!("NATIVE_ARGUMENT_UNKNOWN: {}", args[i])),
        }
        i += 1;
    }
    if settings.headless && settings.measure_seconds > 0. {
        return Err("HEADLESS_REQUIRES_FRAME_LIMIT: use --frames instead of --seconds".into());
    }
    if settings.capture_dir.is_some() && settings.frames == 0 && settings.measure_seconds == 0. {
        return Err("CAPTURE_REQUIRES_LIMIT: set --frames or --seconds".into());
    }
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
    fn physical_keys_have_game_neutral_names() {
        use winit::keyboard::{KeyCode, PhysicalKey};
        for (key, name) in [(KeyCode::KeyW,"W"), (KeyCode::KeyQ,"Q"),
            (KeyCode::KeyT,"T"), (KeyCode::KeyG,"G"), (KeyCode::ArrowUp,"Up"),
            (KeyCode::ArrowDown,"Down"), (KeyCode::ArrowLeft,"Left"),
            (KeyCode::Space,"Space"), (KeyCode::Digit1,"1"), (KeyCode::Escape,"Escape"),
            (KeyCode::Insert,"Insert"), (KeyCode::Home,"Home"), (KeyCode::PageUp,"PageUp")] {
            assert_eq!(super::key_action(PhysicalKey::Code(key)), Some(name));
        }
        assert_eq!(super::key_action(PhysicalKey::Code(KeyCode::F12)), None);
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
    fn readiness_declaration_freezes_host_contract() {
        let declaration = super::readiness_declaration();
        assert_eq!(declaration["contract"], super::READY_CONTRACT);
        assert_eq!(declaration["stdout_prefix"], "UNONE_NATIVE_READY ");
        assert_eq!(declaration["emission"], "once_after_first_render_ok_true");
        assert_eq!(declaration["requires_surface"], true);
        assert_eq!(declaration["headless"], "never_emits");
        assert_eq!(
            declaration["fields"],
            serde_json::json!([
                "contract",
                "package_sha256",
                "host",
                "renderer",
                "adapter",
                "resolution",
                "process_id"
            ])
        );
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
    fn timing_window_is_bounded_and_retains_recent_samples() {
        let mut samples = super::SampleWindow::default();
        for n in 0..20000 {
            samples.push(n as f64);
        }
        assert_eq!(samples.len(), 16384);
        assert_eq!(samples.iter().copied().min_by(f64::total_cmp), Some(3616.));
        assert_eq!(samples.iter().copied().max_by(f64::total_cmp), Some(19999.));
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
