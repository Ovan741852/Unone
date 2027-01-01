#![recursion_limit = "256"]
mod lod;
mod application;
mod asset_groups;
mod away;
mod beside;
mod staging;
mod keyboard;
mod lanes;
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
mod process_memory;
mod purgeable;
mod presentation_raster;
mod recovery;
mod rules;
mod sprites;
mod sprite_resources;
mod startup;
mod support;
mod telemetry;
#[cfg(test)]
mod tests;
mod system_fonts;
mod thread_time;
mod ui;
mod host;
mod app;
mod describe;
mod captures;
mod controls;
mod frame_log;
mod game;
mod gpu_code;
mod heap_dumps;
mod pace;
mod package;
#[cfg(any(embedded, target_os = "macos", test))]
mod prepare;
mod settings;
#[cfg(any(embedded, test))]
mod bundle_package;
#[cfg(embedded)]
pub mod embed;
#[cfg(target_os = "macos")]
mod offscreen;
use serde_json::Value;
#[cfg(any(target_os = "ios", target_os = "android"))]
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    path::Path,
    time::Instant,
};
use app::App;
pub use package::Package;
use package::PackageLoader;
use settings::{Settings, parse_args, tool_run, windows_gpu_memory};
use support::ensure_native_supported;
use winit::event_loop::EventLoop;
type R<T> = Result<T, String>;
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

/// Reads the files of the package in `root`, and none outside it.
fn package_reader(root: &Path) -> R<impl FnMut(&str) -> R<Vec<u8>> + Send + use<>> {
    let base = root.canonicalize().map_err(|e| e.to_string())?;
    Ok(move |p: &str| {
        let path = base.join(p).canonicalize().map_err(|e| e.to_string())?;
        if !path.starts_with(&base) {
            return Err("NATIVE_PATH_ESCAPE".into());
        }
        std::fs::read(path).map_err(|e| e.to_string())
    })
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
    if let Some(file) = &settings.ready_code {
        #[cfg(target_os = "macos")]
        return gpu_code::make::make(&root, settings.ready_code_sdk.as_deref().unwrap_or("iphoneos"), file);
        #[cfg(not(target_os = "macos"))]
        return Err(format!("READY_CODE_UNSUPPORTED: {}: only a Mac has the compiler", file.display()));
    }
    let read = package_reader(&root)?;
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
    if app.settings().headless {
        return app.run_headless();
    }
    if app.settings().offscreen {
        #[cfg(target_os = "macos")]
        return offscreen::run(&mut app);
        #[cfg(not(target_os = "macos"))]
        return Err("OFFSCREEN_UNSUPPORTED: only the macOS player draws without a window".into());
    }
    #[cfg(target_os = "windows")]
    check_gui_executable_path()?;
    let event_loop = EventLoop::new().map_err(|e| e.to_string())?;
    event_loop.run_app(&mut app).map_err(|e| e.to_string())?;
    app.error().map_or(Ok(()), |error| Err(error.to_owned()))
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
