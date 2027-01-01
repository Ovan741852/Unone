//! A player embedded in a host app that owns the view, the run loop and touch input (the iOS,
//! Android and Windows App shells), instead of winit's event loop, which takes over the whole app.
//! The host hands over a UIView (whose layer should be a CAMetalLayer), an ANativeWindow or an HWND,
//! calls `frame` from its display link or Choreographer, and forwards size changes, touches
//! and app lifecycle. The same Launcher and App as `ios_main` and `android_main` run inside:
//! startup screen, game, saves and errors.
//!
//! C ABI for the hosts (see include/unone_player.h): unone_player_start / frame / resize /
//! touch / suspend / resume / stop, and unone_player_free_string for error text.
use crate::{
    R, Settings,
    host::{HostLoop, PlayerWindow, SharedWindow},
    save,
    startup::Launcher,
};
use std::{
    cell::Cell,
    collections::BTreeSet,
    ffi::{CStr, CString, c_char, c_void},
    path::{Path, PathBuf},
    ptr::NonNull,
    sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}},
    time::Instant,
};
use winit::{
    dpi::{PhysicalPosition, PhysicalSize},
    event::{DeviceId, Touch, TouchPhase, WindowEvent},
    raw_window_handle::{DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle, WindowHandle},
    window::{WindowAttributes, WindowId},
};

/// The host's view, seen by the player as its window.
struct HostView {
    /// The UIView, the HWND, or the ANativeWindow, which Android replaces each time the app comes back to the front.
    view: Mutex<NonNull<c_void>>,
    size: Mutex<(PhysicalSize<u32>, f64)>,
    /// The game has a mouse pointer of its own, or wants none.
    pointer_hidden: AtomicBool,
}
// The view is only used from the host's player thread; wgpu needs the handle to be Send + Sync.
unsafe impl Send for HostView {}
unsafe impl Sync for HostView {}

impl HasWindowHandle for HostView {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let view = *self.view.lock().unwrap();
        #[cfg(target_os = "ios")]
        let raw = RawWindowHandle::UiKit(winit::raw_window_handle::UiKitWindowHandle::new(view));
        #[cfg(target_os = "android")]
        let raw = RawWindowHandle::AndroidNdk(winit::raw_window_handle::AndroidNdkWindowHandle::new(view));
        #[cfg(target_os = "windows")]
        let raw = {
            let hwnd = std::num::NonZeroIsize::new(view.as_ptr() as isize).ok_or(HandleError::Unavailable)?;
            let mut handle = winit::raw_window_handle::Win32WindowHandle::new(hwnd);
            // Without the program the window belongs to, this one, wgpu finds no Vulkan and is left with Direct3D's old shader compiler.
            unsafe extern "system" { fn GetModuleHandleW(name: *const u16) -> isize; }
            handle.hinstance = std::num::NonZeroIsize::new(unsafe { GetModuleHandleW(std::ptr::null()) });
            RawWindowHandle::Win32(handle)
        };
        Ok(unsafe { WindowHandle::borrow_raw(raw) })
    }
}
impl HasDisplayHandle for HostView {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        #[cfg(target_os = "ios")]
        let raw = RawDisplayHandle::UiKit(winit::raw_window_handle::UiKitDisplayHandle::new());
        #[cfg(target_os = "android")]
        let raw = RawDisplayHandle::Android(winit::raw_window_handle::AndroidDisplayHandle::new());
        #[cfg(target_os = "windows")]
        let raw = RawDisplayHandle::Windows(winit::raw_window_handle::WindowsDisplayHandle::new());
        Ok(unsafe { DisplayHandle::borrow_raw(raw) })
    }
}
impl PlayerWindow for HostView {
    fn id(&self) -> WindowId {
        WindowId::dummy()
    }
    fn inner_size(&self) -> PhysicalSize<u32> {
        self.size.lock().unwrap().0
    }
    fn scale_factor(&self) -> f64 {
        self.size.lock().unwrap().1
    }
    fn request_redraw(&self) {} // the host's display link draws every frame
    fn set_visible(&self, _: bool) {}
    fn set_pointer_visible(&self, visible: bool) {
        self.pointer_hidden.store(!visible, Ordering::Relaxed);
    }
    fn request_inner_size(&self, _: PhysicalSize<u32>) {} // the host lays out its view
}

/// The host's run loop as the player sees it: windows are the one view, exit is remembered.
struct HostRun<'a> {
    view: &'a Arc<HostView>,
    exited: &'a Cell<bool>,
}
impl HostLoop for HostRun<'_> {
    fn exit(&self) {
        self.exited.set(true);
    }
    fn create_window(&self, _: WindowAttributes) -> R<SharedWindow> {
        Ok(self.view.clone())
    }
}

/// Files the game asked for that the app is still downloading.
type Wanted = Arc<Mutex<BTreeSet<String>>>;

/// How a package on this device is read.
struct PackageFiles {
    read: Box<dyn FnMut(&str) -> R<Vec<u8>> + Send>,
    /// The files the first screen needs, of an installed package (PackageLoader::open_with_startup).
    startup: Option<Vec<String>>,
    settings: Settings,
    wanted: Wanted,
}

impl PackageFiles {
    /// `installed`: whether the package is an installed one, and then where its bundles are, if it has them.
    fn open(package: &Path, installed: Option<Option<PathBuf>>) -> R<Self> {
        let base = package.canonicalize().map_err(|e| format!("EMBED_PACKAGE_MISSING: {} ({e})", package.display()))?;
        let (mut bundles, startup) = match installed {
            Some(Some(cache)) => {
                let (bundles, startup) = crate::bundle_package::BundlePackage::open(&base, cache)?;
                (Some(bundles), Some(startup))
            }
            Some(None) => (None, Some(Vec::new())),
            None => (None, None),
        };
        let wanted = Wanted::default();
        let asked = Arc::clone(&wanted);
        let mut read = move |p: &str| -> R<Vec<u8>> {
            if p.starts_with("content/") && let Some(bundles) = &mut bundles {
                return bundles.read(p);
            }
            crate::package::read_installed(&base, p, &asked)
        };
        let settings = serde_json::from_slice(&read("native-player.json")?).map_err(|e| e.to_string())?;
        Ok(Self { read: Box::new(read), startup, settings, wanted })
    }
}

pub struct EmbeddedPlayer {
    launcher: Launcher,
    view: Arc<HostView>,
    exited: Cell<bool>,
    wanted: Wanted,
}

impl EmbeddedPlayer {
    /// Starts the exported game in `package` (content/, export.json, native-player.json),
    /// keeping its save and reports under `data`.
    pub fn start(view: NonNull<c_void>, size: PhysicalSize<u32>, scale: f64, package: &Path, data: &Path) -> R<Self> {
        Self::start_package(view, size, scale, package, data, None)
    }

    fn start_package(
        view: NonNull<c_void>, size: PhysicalSize<u32>, scale: f64, package: &Path, data: &Path,
        installed: Option<Option<PathBuf>>,
    ) -> R<Self> {
        let PackageFiles { read, startup, mut settings, wanted } = PackageFiles::open(package, installed)?;
        std::fs::create_dir_all(data).map_err(|e| format!("EMBED_DATA_UNAVAILABLE: {e}"))?;
        if let Some(dir) = settings.capture_dir.take() {
            settings.capture_dir = Some(if dir.is_relative() { data.join(dir) } else { dir });
        }
        let store = save::Store::App(data.to_path_buf());
        let report = Some(data.join("report.json"));
        let mut player = Self {
            launcher: Launcher::new_with_startup(read, settings, report, Instant::now(), store, startup),
            view: Arc::new(HostView { view: Mutex::new(view), size: Mutex::new((size, scale)), pointer_hidden: AtomicBool::new(false) }),
            exited: Cell::new(false),
            wanted,
        };
        player.resume();
        match player.exited.get() {
            true => Err(player.launcher.current_error().unwrap_or_else(|| "EMBED_START_FAILED".into())),
            false => Ok(player),
        }
    }
    fn with(&mut self, f: impl FnOnce(&mut Launcher, &HostRun)) {
        let run = HostRun { view: &self.view, exited: &self.exited };
        f(&mut self.launcher, &run);
    }
    /// Mouse, wheel, keyboard and focus of a host that has winit's events. Sizes go through `resize` or the viewport.
    pub fn event(&mut self, event: WindowEvent) {
        self.with(|launcher, run| launcher.on_window_event(run, WindowId::dummy(), event));
    }
    /// The game answers Esc itself. Else that key would end it here: a host with a way back of its own keeps it from the game.
    pub fn keeps_escape(&self) -> bool {
        self.launcher.game().is_some_and(|app| app.snapshot().application.escape_behavior == unone_engine::EscapeBehavior::Action)
    }
    /// The game draws the mouse pointer itself now, or wants none: a host with a mouse hides the system's over the view.
    pub fn hides_pointer(&self) -> bool {
        self.view.pointer_hidden.load(Ordering::Relaxed)
    }
    /// One display frame. False once the game has asked to quit or failed to start.
    pub fn frame(&mut self) -> bool {
        self.event(WindowEvent::RedrawRequested);
        self.launcher.on_about_to_wait();
        !self.exited.get()
    }
    pub fn resize(&mut self, size: PhysicalSize<u32>, scale: f64) {
        *self.view.size.lock().unwrap() = (size, scale);
        self.event(WindowEvent::Resized(size));
    }
    /// A touch in the view's physical pixels.
    pub fn touch(&mut self, id: u64, phase: TouchPhase, x: f64, y: f64) {
        self.event(WindowEvent::Touch(Touch {
            device_id: DeviceId::dummy(),
            phase,
            location: PhysicalPosition::new(x, y),
            force: None,
            id,
        }));
    }
    /// The app went to the background: the view's surface goes, and the game is there at once when it comes back.
    pub fn rest(&mut self) {
        self.with(|launcher, run| launcher.on_rested(run));
    }
    /// When the system needs memory, or is about to stop the app. At rest, it may take the game's pictures from now on. While the
    /// game is played, every picture it does not show goes, and is loaded when it is shown again.
    pub fn offer_pictures(&mut self) {
        self.launcher.offer_pictures();
    }
    /// Something else is in front of the game: everything it has on the GPU goes, the game itself is kept.
    pub fn suspend(&mut self) {
        self.with(|launcher, run| launcher.on_suspended(run));
    }
    /// True when the pictures of before are still there, the host's among them.
    pub fn resume(&mut self) -> bool {
        let mut kept = false;
        self.with(|launcher, run| kept = launcher.on_resumed(run));
        kept
    }
    pub fn error(&self) -> Option<String> {
        self.launcher.current_error()
    }
}

// ---------- C ABI ----------

fn set_error(out: *mut *mut c_char, message: String) {
    if !out.is_null() {
        let text = CString::new(message.replace('\0', " ")).unwrap_or_default();
        unsafe { *out = text.into_raw() };
    }
}

fn path_arg(p: *const c_char) -> Option<PathBuf> {
    (!p.is_null()).then(|| PathBuf::from(unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()))
}

/// Starts a player in `view` (a UIView*). Returns null and sets `*error` (free it with
/// unone_player_free_string) when the game cannot start.
#[unsafe(no_mangle)]
pub extern "C" fn unone_player_start(
    view: *mut c_void, width: u32, height: u32, scale: f64, package_dir: *const c_char, data_dir: *const c_char,
    error: *mut *mut c_char,
) -> *mut EmbeddedPlayer {
    let (Some(view), Some(package), Some(data)) = (NonNull::new(view), path_arg(package_dir), path_arg(data_dir)) else {
        set_error(error, "EMBED_ARGUMENT_MISSING: view, package_dir and data_dir are required".into());
        return std::ptr::null_mut();
    };
    match EmbeddedPlayer::start(view, PhysicalSize::new(width.max(1), height.max(1)), scale, &package, &data) {
        Ok(player) => Box::into_raw(Box::new(player)),
        Err(message) => {
            set_error(error, message);
            std::ptr::null_mut()
        }
    }
}

/// Start a verified local package and resolve the remaining assets on demand.
#[unsafe(no_mangle)]
pub extern "C" fn unone_player_start_installed(
    view: *mut c_void, width: u32, height: u32, scale: f64, package_dir: *const c_char, data_dir: *const c_char,
    bundle_cache: *const c_char, error: *mut *mut c_char,
) -> *mut EmbeddedPlayer {
    let (Some(view), Some(package), Some(data)) = (NonNull::new(view), path_arg(package_dir), path_arg(data_dir)) else {
        set_error(error, "EMBED_ARGUMENT_MISSING: view, package_dir and data_dir are required".into());
        return std::ptr::null_mut();
    };
    match EmbeddedPlayer::start_package(view, PhysicalSize::new(width.max(1), height.max(1)), scale, &package, &data, Some(path_arg(bundle_cache))) {
        Ok(player) => Box::into_raw(Box::new(player)),
        Err(message) => {
            set_error(error, message);
            std::ptr::null_mut()
        }
    }
}

/// Every player that starts from now on may use the fonts in this folder of the App's for text whose package names no font,
/// and for characters its own lack. Null: none any more.
#[unsafe(no_mangle)]
pub extern "C" fn unone_player_lend_fonts(folder: *const c_char) {
    crate::system_fonts::lend(path_arg(folder));
}

/// Makes an installed package ready before it is opened (crate::prepare). Called on a thread of the app's own; it takes
/// a second or more. False, with `*error` set, when the game could not be made ready; it opens all the same.
#[unsafe(no_mangle)]
pub extern "C" fn unone_player_prepare(
    package_dir: *const c_char, data_dir: *const c_char, bundle_cache: *const c_char, error: *mut *mut c_char,
) -> bool {
    let (Some(package), Some(data)) = (path_arg(package_dir), path_arg(data_dir)) else {
        set_error(error, "EMBED_ARGUMENT_MISSING: package_dir and data_dir are required".into());
        return false;
    };
    let bundle_cache = path_arg(bundle_cache);
    let make = move || {
        let PackageFiles { read, startup, settings, .. } = PackageFiles::open(&package, Some(bundle_cache))?;
        crate::prepare::prepare(read, settings, save::Store::ReadOnly(data), startup)
    };
    // Scripts may need the stack a main thread has, and the threads of a dispatch queue have little.
    let made = std::thread::Builder::new().name("unone-prepare".into()).stack_size(8 << 20).spawn(make).map(|making| making.join());
    let made = match made {
        Ok(Ok(made)) => made,
        Ok(Err(_)) => Err("EMBED_PREPARE_FAILED: the game stopped while it was made ready".into()),
        Err(error) => Err(format!("EMBED_PREPARE_FAILED: no thread to make the game ready on: {error}")),
    };
    match made {
        Ok(()) => true,
        Err(message) => {
            set_error(error, message);
            false
        }
    }
}

/// True after the first game frame has been submitted to the display surface.
#[unsafe(no_mangle)]
pub extern "C" fn unone_player_game_presented(player: *const EmbeddedPlayer) -> bool {
    unsafe { player.as_ref() }.and_then(|p| p.launcher.game()).is_some_and(|app| app.drawn() > 0)
}

/// Number of game frames successfully submitted to the display surface.
#[unsafe(no_mangle)]
pub extern "C" fn unone_player_presented_frames(player: *const EmbeddedPlayer) -> u64 {
    unsafe { player.as_ref() }
        .and_then(|player| player.launcher.game())
        .map_or(0, |app| app.drawn())
}

/// See include/unone_player.h.
#[unsafe(no_mangle)]
pub extern "C" fn unone_player_wanted_files(player: *mut EmbeddedPlayer) -> *mut c_char {
    let Some(player) = (unsafe { player.as_ref() }) else { return std::ptr::null_mut() };
    lines(std::mem::take(&mut *player.wanted.lock().unwrap()).into_iter().collect())
}

/// One a line for `unone_player_free_string`; NULL for none.
fn lines(list: Vec<String>) -> *mut c_char {
    if list.is_empty() { return std::ptr::null_mut(); }
    CString::new(list.join("\n")).map_or(std::ptr::null_mut(), CString::into_raw)
}

/// See include/unone_player.h.
#[unsafe(no_mangle)]
pub extern "C" fn unone_player_pictures_coming(player: *const EmbeddedPlayer) -> *mut c_char {
    lines(unsafe { player.as_ref() }.and_then(|player| player.launcher.game()).map_or_else(Vec::new, |app| app.pictures_coming()))
}

#[unsafe(no_mangle)]
pub extern "C" fn unone_player_frame(player: *mut EmbeddedPlayer) -> bool {
    unsafe { player.as_mut() }.is_some_and(|p| p.frame())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn unone_player_set_host_data(player: *mut EmbeddedPlayer, channel: *const c_char, json: *const c_char) -> bool {
    let Some(app) = (unsafe { player.as_mut() }).and_then(|p| p.launcher.game_mut()) else { return false };
    if channel.is_null() || json.is_null() { return false; }
    let (Ok(key), Ok(value)) = (unsafe { CStr::from_ptr(channel) }.to_str(), unsafe { CStr::from_ptr(json) }.to_str()) else { return false };
    app.set_host_data(key, value)
}

/// See include/unone_player.h. The bytes are copied; none removes the picture.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn unone_player_set_host_image(player: *mut EmbeddedPlayer, id: *const c_char, bytes: *const u8, length: usize) -> bool {
    let Some(app) = (unsafe { player.as_mut() }).and_then(|p| p.launcher.game_mut()) else { return false };
    if id.is_null() || (bytes.is_null() && length != 0) { return false; }
    let Ok(id) = (unsafe { CStr::from_ptr(id) }).to_str() else { return false };
    let bytes = if length == 0 { &[] } else { unsafe { std::slice::from_raw_parts(bytes, length) } };
    app.set_host_image(id, bytes)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn unone_player_observation(player: *const EmbeddedPlayer, key: *const c_char) -> *mut c_char {
    let Some(app) = (unsafe { player.as_ref() }).and_then(|p| p.launcher.game()) else { return std::ptr::null_mut() };
    if key.is_null() { return std::ptr::null_mut(); }
    let value = unsafe { CStr::from_ptr(key) }.to_str().ok().and_then(|name| app.snapshot().observations.get(name));
    value.and_then(|v| CString::new(v.to_string()).ok()).map_or(std::ptr::null_mut(), CString::into_raw)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn unone_player_tick(player: *const EmbeddedPlayer) -> u64 {
    (unsafe { player.as_ref() }).and_then(|p| p.launcher.game()).map_or(0, |app| app.snapshot().frame as u64)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn unone_player_gamepad(player: *mut EmbeddedPlayer, slot: u8, connected: bool, buttons: u16,
    lx: i16, ly: i16, rx: i16, ry: i16, lt: u8, rt: u8) {
    if let Some(app) = (unsafe { player.as_mut() }).and_then(|p| p.launcher.game_mut()) {
        app.set_host_pad(slot, connected, crate::gamepad::XInputGamepad {
            buttons, thumb_lx: lx, thumb_ly: ly, thumb_rx: rx, thumb_ry: ry, left_trigger: lt, right_trigger: rt,
        });
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn unone_player_resize(player: *mut EmbeddedPlayer, width: u32, height: u32, scale: f64) {
    if let Some(p) = unsafe { player.as_mut() } {
        p.resize(PhysicalSize::new(width.max(1), height.max(1)), scale);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn unone_player_set_viewport(
    player: *mut EmbeddedPlayer, width: u32, height: u32, scale: f64,
    left: f64, top: f64, right: f64, bottom: f64,
) -> bool {
    let Some(player) = (unsafe { player.as_mut() }) else { return false };
    let size = PhysicalSize::new(width, height);
    let Some(safe) = crate::host::safe_area_percent(size, [left, top, right, bottom]) else { return false };
    if !scale.is_finite() || scale <= 0. { return false; }
    if player.view.inner_size() != size || player.view.scale_factor() != scale {
        player.resize(size, scale);
    }
    player.launcher.set_host_viewport(size, safe)
}

/// phase: 0 began, 1 moved, 2 ended, 3 cancelled. x, y in the view's physical pixels.
#[unsafe(no_mangle)]
pub extern "C" fn unone_player_touch(player: *mut EmbeddedPlayer, id: u64, phase: u32, x: f64, y: f64) {
    let phase = match phase {
        0 => TouchPhase::Started,
        1 => TouchPhase::Moved,
        2 => TouchPhase::Ended,
        _ => TouchPhase::Cancelled,
    };
    if let Some(p) = unsafe { player.as_mut() } {
        p.touch(id, phase, x, y);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn unone_player_rest(player: *mut EmbeddedPlayer) {
    if let Some(p) = unsafe { player.as_mut() } {
        p.rest();
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn unone_player_offer_pictures(player: *mut EmbeddedPlayer) {
    if let Some(p) = unsafe { player.as_mut() } {
        p.offer_pictures();
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn unone_player_suspend(player: *mut EmbeddedPlayer) {
    if let Some(p) = unsafe { player.as_mut() } {
        p.suspend();
    }
}

/// Android gives a new window whenever the surface is created: hand it over between rest or suspend and resume.
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "C" fn unone_player_set_window(player: *mut EmbeddedPlayer, window: *mut c_void) {
    if let (Some(player), Some(window)) = (unsafe { player.as_mut() }, NonNull::new(window)) {
        *player.view.view.lock().unwrap() = window;
    }
}

/// Once per process, before the first player: the JavaVM* and a global reference to the application Context.
/// The sound output asks Android through them.
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn unone_player_android_context(java_vm: *mut c_void, context: *mut c_void) {
    unsafe { ndk_context::initialize_android_context(java_vm, context) };
}

#[unsafe(no_mangle)]
pub extern "C" fn unone_player_resume(player: *mut EmbeddedPlayer) -> bool {
    unsafe { player.as_mut() }.is_some_and(|p| p.resume())
}

/// The error that stopped the game, if any (free with unone_player_free_string), else null.
#[unsafe(no_mangle)]
pub extern "C" fn unone_player_error(player: *mut EmbeddedPlayer) -> *mut c_char {
    let mut out = std::ptr::null_mut();
    if let Some(error) = unsafe { player.as_ref() }.and_then(|p| p.error()) {
        set_error(&mut out, error);
    }
    out
}

/// The errors the game went on from, as JSON (free with unone_player_free_string), or null while there are none.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn unone_player_recovered_errors(player: *const EmbeddedPlayer) -> *mut c_char {
    let Some(app) = (unsafe { player.as_ref() }).and_then(|p| p.launcher.game()) else { return std::ptr::null_mut() };
    app.recovered_errors()
        .and_then(|recovered| CString::new(recovered.to_string()).ok()).map_or(std::ptr::null_mut(), CString::into_raw)
}

/// What the game asks of the device, as JSON (free with unone_player_free_string): `gpu_ms` and `gpu_ms_most` a frame since
/// it was asked last, `draws` of the last frame, `world_share` of the screen's
/// width a 3D world is drawn at, `gpu_speed` of the fastest the GPU can run (with little to do it slows down), `script_bytes`, `picture_and_buffer_bytes` and `process_bytes` now. Null
/// for what the system does not tell. One frame of four is timed from the first time on. Null while there is no game.
#[unsafe(no_mangle)]
pub extern "C" fn unone_player_load(player: *mut EmbeddedPlayer) -> *mut c_char {
    unsafe { player.as_mut() }
        .and_then(|p| p.launcher.game_mut()?.load())
        .and_then(|load| CString::new(load.to_string()).ok()).map_or(std::ptr::null_mut(), CString::into_raw)
}

/// Ends the player and releases its GPU resources; the pointer is invalid afterwards.
#[unsafe(no_mangle)]
pub extern "C" fn unone_player_stop(player: *mut EmbeddedPlayer) {
    if !player.is_null() {
        drop(unsafe { Box::from_raw(player) });
    }
}

/// Plan an immutable export update without accessing the player or touching the filesystem.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn unone_player_plan_update(
    next: *const c_char, installed: *const c_char, error: *mut *mut c_char,
) -> *mut c_char {
    let plan = || -> R<serde_json::Value> {
        if next.is_null() || installed.is_null() { return Err("missing export inventory".into()); }
        let next = unsafe { CStr::from_ptr(next) }.to_str().map_err(|e| e.to_string())?;
        let installed = unsafe { CStr::from_ptr(installed) }.to_bytes();
        let inventories: Vec<&serde_json::value::RawValue> =
            serde_json::from_slice(installed).map_err(|e| e.to_string())?;
        let inventories: Vec<_> = inventories.iter().map(|value| value.get()).collect();
        unone_engine::export_update::plan(next, &inventories).map_err(|e| e.to_string())
    };
    match plan() {
        Ok(value) => CString::new(value.to_string()).expect("JSON escapes NUL").into_raw(),
        Err(message) => {
            set_error(error, message);
            std::ptr::null_mut()
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn unone_player_free_string(text: *mut c_char) {
    if !text.is_null() {
        drop(unsafe { CString::from_raw(text) });
    }
}

#[cfg(all(test, target_os = "windows"))]
mod tests;
