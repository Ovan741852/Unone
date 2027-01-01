//! The native player's startup screen (docs/player-export.md#startup-screen):
//! the official Web player's logo, progress bar and error, drawn in the game's
//! window from its first frame. Interactive play opens the window and the GPU
//! before anything heavy, then loads the package, starts the game and builds
//! the renderer one step at a time, drawing the screen between steps. A
//! failure stays on screen until the window is closed. Tool runs (replay,
//! measurement, capture, headless) keep their direct start.
mod painter;
mod screen;

use crate::render::{Gpu, Renderer, ahead};
use crate::{App, Package, PackageLoader, R, Settings, gpu_code::{GpuDevice, ReadyCode}, save};
use painter::{Painter, Shown};
use screen::{Fonts, Look, Screen, read_presentation};
use std::{path::PathBuf, time::{Duration, Instant}};
use unone_engine::WindowsGpuMemory;
use crate::host::{HostLoop, SharedWindow, window_attributes};
use winit::{application::ApplicationHandler, event::WindowEvent, event_loop::ActiveEventLoop, window::WindowId};

/// The error screen of a game that stopped after its first frame.
pub(crate) struct Stopped {
    screen: Screen,
    look: Look,
    fonts: Fonts,
    painter: Painter,
}

impl Stopped {
    pub(crate) fn new(package: &Package, message: &str) -> Self {
        let presentation = package.files.get("content/presentation.json").map(Vec::as_slice);
        let look = Look::load(presentation, |path| package.get(path).map(std::borrow::Cow::into_owned)).unwrap_or_else(|_| Look::unone());
        Self { screen: Screen::stopped(message), look, fonts: Fonts::load(), painter: Painter::default() }
    }
    pub(crate) fn draw(&mut self, renderer: &mut Renderer, window: &SharedWindow) -> R<()> {
        let shown = self.painter.draw(renderer.target(), window.scale_factor(), &self.screen, &self.look, &mut self.fonts)?;
        redraw_if_skipped(shown, || renderer.recreate_surface(), || window.request_redraw())
    }
}

/// Builds what the screen is drawn with, where nobody sees it: for the code that is made ready for players (gpu_code/make.rs).
pub(crate) fn build(device: &GpuDevice, format: wgpu::TextureFormat) {
    Painter::new(device, format);
}

/// After a startup or error screen frame: make a lost surface again with
/// `recreate`, and `redraw` unless the frame was shown. A failed screen asks
/// for no other frame, so a skipped one would otherwise leave it blank.
fn redraw_if_skipped(shown: Shown, recreate: impl FnOnce() -> R<()>, redraw: impl FnOnce()) -> R<()> {
    if shown == Shown::Lost {
        recreate()?;
    }
    if shown != Shown::Yes {
        redraw();
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage { Content, Game, Renderer, Present, Running, Failed }

type Reader = Box<dyn FnMut(&str) -> R<Vec<u8>> + Send>;

/// Interactive play's event loop handler until the game draws its first frame;
/// then it hands every event to the game's App.
pub(crate) struct Launcher {
    loader: Option<PackageLoader<Reader>>,
    launch: Option<(Settings, Option<PathBuf>, Instant, save::Store)>,
    size: [u32; 2],
    disable_lod: bool,
    gpu_memory: WindowsGpuMemory,
    code: ReadyCode,
    look: Look,
    fonts: Fonts,
    screen: Screen,
    stage: Stage,
    window: Option<SharedWindow>,
    gpu: Option<Gpu>,
    painter: Painter,
    package: Option<crate::package::LoadedPackage>,
    app: Option<App>,
    renderer: Option<Renderer>,
    error: Option<String>,
}

impl Launcher {
    /// A launcher that loads the whole package before the game starts.
    pub(crate) fn new(read: Reader, settings: Settings, report: Option<PathBuf>, boot: Instant, store: save::Store) -> Self {
        Self::new_with_startup(read, settings, report, boot, store, None)
    }

    /// Reads only what the first frame needs: the manifest, the presentation,
    /// the logo and the design size. A failure here shows on the screen too.
    /// `startup`, when given, names the files the first screen needs; the
    /// rest then load on first use (PackageLoader::open_with_startup).
    pub(crate) fn new_with_startup(read: Reader, mut settings: Settings, report: Option<PathBuf>, boot: Instant, store: save::Store, startup: Option<Vec<String>>) -> Self {
        let fonts = Fonts::load();
        let mut screen = Screen::new();
        screen.start("content");
        let opened = (|| -> R<(PackageLoader<Reader>, Look, WindowsGpuMemory)> {
            let mut loader = PackageLoader::open_with_startup(read, startup)?;
            let presentation = loader.file("content/presentation.json")?;
            let presentation = read_presentation(presentation.as_deref())?;
            let gpu_memory = crate::windows_gpu_memory(&presentation)?;
            if let Some(project) = loader.file("content/project.json")? {
                #[derive(serde::Deserialize, Default)]
                struct Head { #[serde(default)] config: Config }
                #[derive(serde::Deserialize, Default)]
                struct Config { #[serde(default)] display: Option<unone_engine::DisplayConfig> }
                let head: Head = serde_json::from_slice(&project).unwrap_or_default();
                if settings.width.is_none() && settings.height.is_none() && let Some(display) = head.config.display {
                    settings.width = Some(display.width.get());
                    settings.height = Some(display.height.get());
                }
            }
            let look = Look::from_presentation(&presentation, |path| loader.file(path)?.ok_or_else(|| format!("NATIVE_FILE_MISSING: {path}")))?;
            Ok((loader, look, gpu_memory))
        })();
        let code = opened.as_ref().map(|(loader, ..)| loader.code().clone()).unwrap_or_default();
        let size = settings.window_size();
        let disable_lod = settings.disable_lod;
        let (loader, look, gpu_memory, stage, error) = match opened {
            Ok((loader, look, gpu_memory)) => (Some(loader), look, gpu_memory, Stage::Content, None),
            Err(error) => { screen.fail(&error); (None, Look::unone(), WindowsGpuMemory::default(), Stage::Failed, Some(error)) }
        };
        Self { loader, launch: Some((settings, report, boot, store)), size, disable_lod, gpu_memory, code, look, fonts, screen, stage, window: None, gpu: None,
            painter: Painter::default(), package: None, app: None, renderer: None, error }
    }
    /// The startup error, or the game's, once the event loop has ended.
    pub(crate) fn error(self) -> Option<String> {
        self.current_error()
    }
    /// The same, while the player is still running (an embedded player keeps showing it).
    pub(crate) fn current_error(&self) -> Option<String> {
        self.error.clone().or_else(|| self.app.as_ref().and_then(|app| app.error().map(str::to_owned)))
    }
    #[cfg(embedded)]
    pub(crate) fn game(&self) -> Option<&App> { self.app.as_ref() }
    #[cfg(embedded)]
    pub(crate) fn game_mut(&mut self) -> Option<&mut App> { self.app.as_mut() }
    /// During startup the next App must see the host geometry in its very first script callback.
    #[cfg(embedded)]
    pub(crate) fn set_host_viewport(&mut self, size: winit::dpi::PhysicalSize<u32>, safe_area: [f64; 4]) -> bool {
        if let Some((settings, ..)) = &mut self.launch {
            if settings.input_sequence.is_none() {
                settings.width = Some(size.width);
                settings.height = Some(size.height);
                settings.host_safe_area = Some(safe_area);
            }
            return true;
        }
        self.app.as_mut().is_some_and(|app| app.set_host_viewport(size, safe_area))
    }
    fn draw(&mut self) {
        let Some(window) = &self.window else { return };
        if self.gpu.is_none() && self.renderer.is_none() {
            // A renderer that failed to build took the context with it; open another for the error.
            // Without one the window stays blank, so say why.
            match pollster::block_on(Gpu::new(window.clone(), self.gpu_memory, &self.code)) {
                Ok(gpu) => { self.gpu = Some(gpu); self.painter.reset(); }
                Err(error) => { eprintln!("NATIVE_STARTUP_SCREEN_FAILED: no GPU context for the error screen: {error}"); return }
            }
        }
        let target = match (&self.renderer, &self.gpu) { (Some(renderer), _) => renderer.target(), (None, Some(gpu)) => gpu.target(), _ => return };
        let shown = self.painter.draw(target, window.scale_factor(), &self.screen, &self.look, &mut self.fonts);
        let (renderer, gpu) = (&mut self.renderer, &mut self.gpu);
        let recreate = || match (renderer, gpu) {
            (Some(renderer), _) => renderer.recreate_surface(),
            (None, Some(gpu)) => gpu.recreate_surface(),
            _ => Ok(()),
        };
        if let Err(error) = shown.and_then(|shown| redraw_if_skipped(shown, recreate, || window.request_redraw())) {
            eprintln!("{error}");
        }
    }
    fn fail(&mut self, error: String) {
        self.screen.fail(&error);
        self.error = Some(error);
        self.stage = Stage::Failed;
        self.draw();
    }
    /// One step of startup; the screen was drawn just before it.
    fn work(&mut self) -> R<()> {
        match self.stage {
            Stage::Content => {
                let loader = self.loader.as_mut().ok_or("NATIVE_STARTUP_STATE")?;
                let done = loader.advance(Duration::from_millis(30))?;
                let (bytes, total_bytes, files, total_files) = loader.progress();
                self.screen.progress("content", bytes as f64 / total_bytes.max(1) as f64, Some(format!("{files}/{total_files}")));
                if done {
                    self.package = Some(self.loader.take().unwrap().finish()?);
                    self.screen.complete("content");
                    self.screen.start("game");
                    self.stage = Stage::Game;
                }
            }
            Stage::Game => {
                #[cfg(target_os = "ios")]
                if let Some(window) = &self.window && let Some(safe) = window.system_safe_area() {
                    self.set_host_viewport(window.inner_size(), safe);
                }
                let (settings, report, boot, store) = self.launch.take().ok_or("NATIVE_STARTUP_STATE")?;
                self.app = Some(App::new(self.package.take().ok_or("NATIVE_STARTUP_STATE")?, settings, report, boot, store)?);
                self.screen.complete("game");
                self.screen.start("renderer");
                self.stage = Stage::Renderer;
            }
            Stage::Renderer => {
                let gpu = self.gpu.take().ok_or("NATIVE_STARTUP_STATE")?;
                let mut renderer = Renderer::with_gpu(gpu, self.app.as_ref().ok_or("NATIVE_STARTUP_STATE")?.package())?;
                renderer.set_lod_enabled(!self.disable_lod);
                self.renderer = Some(renderer);
                self.screen.complete("renderer");
                self.screen.start("present");
                self.stage = Stage::Present;
            }
            Stage::Present => {
                let window = self.window.clone().ok_or("NATIVE_STARTUP_STATE")?;
                let renderer = self.renderer.take().ok_or("NATIVE_STARTUP_STATE")?;
                self.app.as_mut().ok_or("NATIVE_STARTUP_STATE")?.adopt(window, renderer)?;
                // Running events now go to App, which owns its own fault screen.
                // wgpu keeps submitted startup resources alive until GPU work retires.
                self.painter.reset();
                self.stage = Stage::Running;
            }
            Stage::Running | Stage::Failed => {}
        }
        Ok(())
    }
}

// The startup screen's reactions to its host, shared by winit's event loop (below) and embed.rs.
impl Launcher {
    pub(crate) fn on_resumed(&mut self, event_loop: &dyn HostLoop) -> bool {
        crate::keep_awake();
        if self.stage == Stage::Running {
            return self.app.as_mut().is_some_and(|app| app.on_resumed(event_loop));
        }
        if self.window.is_none() {
            // Hidden until the startup screen's first frame, so the window never
            // shows blank while the GPU starts.
            match event_loop.create_window(window_attributes(self.size).with_visible(false)) {
                Ok(window) => self.window = Some(window),
                Err(error) => { self.error = Some(error); event_loop.exit(); return false; }
            }
        }
        if self.gpu.is_none() && self.renderer.is_none() && let Some(window) = &self.window {
            // What the app has made ready for this package.
            let ready = self.loader.as_ref().and_then(|loader| ahead::take(loader.digest()));
            match pollster::block_on(Gpu::on(window.clone(), self.gpu_memory, &self.code, ready)) {
                Ok(gpu) => { self.gpu = Some(gpu); self.painter.reset(); }
                Err(error) => { self.error = Some(error); event_loop.exit(); return false; }
            }
        }
        self.draw();
        if let Some(window) = &self.window {
            window.set_visible(true);
            window.request_redraw();
        }
        false
    }
    /// See `App::on_rested`.
    pub(crate) fn on_rested(&mut self, event_loop: &dyn HostLoop) {
        match &mut self.app {
            Some(app) if self.stage == Stage::Running => app.on_rested(event_loop),
            _ => self.on_suspended(event_loop),
        }
    }
    #[cfg(embedded)]
    pub(crate) fn offer_pictures(&mut self) {
        if let Some(app) = &mut self.app {
            app.offer_pictures();
        }
    }
    pub(crate) fn on_suspended(&mut self, event_loop: &dyn HostLoop) {
        if self.stage == Stage::Running {
            if let Some(app) = &mut self.app { app.on_suspended(event_loop); }
            return;
        }
        // The surface is gone until the next resume; a built renderer is rebuilt then.
        if self.stage == Stage::Present { self.renderer = None; self.stage = Stage::Renderer; self.screen = Screen::resumed_at("renderer"); }
        self.gpu = None;
        self.painter.reset();
        self.window = None;
    }
    pub(crate) fn on_window_event(&mut self, event_loop: &dyn HostLoop, id: WindowId, event: WindowEvent) {
        if self.stage == Stage::Running {
            if let Some(app) = &mut self.app { app.on_window_event(event_loop, id, event); }
            return;
        }
        if self.window.as_ref().is_none_or(|window| window.id() != id) { return; }
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                if let Some(gpu) = &mut self.gpu { gpu.resize(size.width, size.height); }
                if let Some(renderer) = &mut self.renderer { renderer.resize(size.width, size.height); }
                if let Some(window) = &self.window { window.request_redraw(); }
            }
            WindowEvent::RedrawRequested => {
                self.draw();
                if self.stage == Stage::Failed { return; }
                match self.work() {
                    Err(error) => self.fail(error),
                    Ok(()) => if let Some(window) = &self.window { window.request_redraw(); },
                }
            }
            _ => {}
        }
    }
    pub(crate) fn on_about_to_wait(&mut self) {
        if self.stage == Stage::Running {
            if let Some(app) = &mut self.app { app.on_about_to_wait(); }
            return;
        }
        // Keep the startup work going from here too, as App does: iOS drops a redraw
        // requested from inside RedrawRequested, which left the startup screen frozen.
        if self.stage != Stage::Failed && let Some(window) = &self.window { window.request_redraw(); }
    }
}
impl ApplicationHandler for Launcher {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        self.on_resumed(event_loop);
    }
    fn suspended(&mut self, event_loop: &ActiveEventLoop) {
        self.on_rested(event_loop)
    }
    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        self.on_window_event(event_loop, id, event)
    }
    fn about_to_wait(&mut self, _: &ActiveEventLoop) {
        self.on_about_to_wait()
    }
}

#[cfg(test)]
mod tests {
    use super::{Shown, redraw_if_skipped};

    #[test]
    fn a_skipped_screen_frame_asks_again_and_a_lost_surface_is_made_again() {
        for (shown, remade, asked) in [(Shown::Yes, false, false), (Shown::Retry, false, true), (Shown::Lost, true, true)] {
            let (mut made, mut redrawn) = (false, false);
            redraw_if_skipped(shown, || { made = true; Ok(()) }, || redrawn = true).unwrap();
            assert_eq!((made, redrawn), (remade, asked), "{shown:?}");
        }
        let failed = redraw_if_skipped(Shown::Lost, || Err("NATIVE_SURFACE_LOST".into()), || panic!("no frame without a surface"));
        assert_eq!(failed.unwrap_err(), "NATIVE_SURFACE_LOST");
    }
}
