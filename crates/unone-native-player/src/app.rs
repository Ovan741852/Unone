//! The running player: the game, what the player does to it, and the window
//! and sound that show it. The parts own their state; this puts them together:
//! starting, one tick, stopping on failure. `events` reacts to the host,
//! `frame` draws one display frame and `report` says how a run went.
use std::{path::PathBuf, sync::Arc, time::{Duration, Instant}};

use unone_engine::WindowsGpuMemory;

use crate::{
    R, Settings, audio,
    captures::Captures,
    controls::{Controls, Sight},
    frame_log::{Frame, FrameLog},
    heap_dumps::HeapDumps,
    game::{Game, read_presentation},
    host::{HostLoop, SharedWindow},
    lanes::Lanes,
    pace::Pace,
    package::{LoadedPackage, Package},
    physical, recovery,
    render::Renderer,
    save,
    settings::{tool_run, windows_gpu_memory},
    startup::Stopped,
    support::Unsupported,
    telemetry::Telemetry,
};

mod events;
mod frame;
mod report;
#[cfg(test)]
mod tests;

pub(crate) struct App {
    settings: Settings,
    /// Where the run's report goes, when it writes one.
    report: Option<PathBuf>,
    gpu_memory: WindowsGpuMemory,
    game: Game,
    controls: Controls,
    pace: Pace,
    lanes: Lanes,
    audio: audio::NativeAudio,
    /// None in a headless run and while the app is in the background.
    display: Option<Display>,
    telemetry: Telemetry,
    frame_log: Option<FrameLog>,
    heap_dumps: Option<HeapDumps>,
    captures: Captures,
    unsupported: Unsupported,
    quit_request_presented: bool,
    /// Why the run failed.
    error: Option<String>,
    /// Interactive play that fails once its renderer exists shows the error
    /// until the window closes.
    stopped: Option<Stopped>,
}

/// The window, and what draws the game in it.
struct Display {
    // Goes first: its surface is the window's.
    renderer: Renderer,
    window: SharedWindow,
    /// Whether the system draws the mouse pointer over the window.
    system_pointer: bool,
}

impl Display {
    fn new(renderer: Renderer, window: SharedWindow) -> Self {
        window.set_pointer_visible(true);
        Self { renderer, window, system_pointer: true }
    }

    /// The system's pointer, unless the game has one of its own or wants none.
    fn show_pointer(&mut self, shown: bool) {
        if self.system_pointer != shown {
            self.system_pointer = shown;
            self.window.set_pointer_visible(shown);
        }
    }

    fn view(&self) -> physical::View {
        physical::View::of(&self.window)
    }
}

impl App {
    pub(crate) fn new(
        package: impl Into<LoadedPackage>,
        mut settings: Settings,
        report: Option<PathBuf>,
        boot: Instant,
        store: save::Store,
    ) -> R<Self> {
        let package = package.into();
        if !settings.measure_seconds.is_finite() || settings.measure_seconds < 0. {
            return Err("INVALID_MEASUREMENT_DURATION".into());
        }
        let presentation = read_presentation(&package.0)?;
        let gpu_memory = windows_gpu_memory(&presentation)?;
        let game = Game::start(package, &presentation, &mut settings, store)?;
        // A replay's frames carry their own rows.
        let physical = if game.is_replay() { None } else { physical::Queue::declared(&presentation) };
        // Measurement and report runs read no controllers, so their
        // results never depend on what is plugged in.
        let controls = Controls::new(physical, report.is_none() && !settings.headless);
        Ok(Self {
            report,
            gpu_memory,
            controls,
            pace: Default::default(),
            lanes: Lanes::new(settings.rules, tool_run(&settings)),
            audio: audio::NativeAudio::new(Arc::clone(game.package())),
            game,
            display: None,
            telemetry: Telemetry::new(boot, settings.warmup),
            frame_log: settings.frame_log.as_deref().map(FrameLog::create).transpose()?,
            heap_dumps: settings.heap_dumps.as_deref().map(HeapDumps::into).transpose()?,
            captures: Default::default(),
            unsupported: Default::default(),
            quit_request_presented: false,
            error: None,
            stopped: None,
            settings,
        })
    }

    /// Takes over the window and renderer that a startup screen or `resumed` opened.
    pub(crate) fn adopt(&mut self, window: SharedWindow, mut renderer: Renderer) -> R<()> {
        if renderer.memory_profile() != self.gpu_memory {
            return Err("WINDOWS_GPU_MEMORY_MISMATCH: startup and game device settings differ".into());
        }
        renderer.set_lod_enabled(!self.settings.disable_lod);
        renderer.leave_out_bad_pictures(self.game.is_lenient());
        if self.settings.goes_on_beside() {
            renderer.play_live();
        }
        if self.settings.gpu_times {
            renderer.time_frames();
        }
        // A tick that ran while the app went to the background.
        self.game.settle(None)?;
        let display = self.display.insert(Display::new(renderer, window));
        let view = display.view();
        self.game.set_viewport(view.width, view.height)?;
        self.game.observe();
        self.controls.shown(view);
        self.audio.resume();
        self.telemetry.booted();
        Ok(())
    }

    pub(crate) fn advance_tick(&mut self) -> R<()> {
        self.begin_tick(true)?;
        self.settle().map(drop)
    }

    /// Begins a tick with the input of now; `presenting` unless another follows before anything is drawn.
    fn begin_tick(&mut self, presenting: bool) -> R<()> {
        self.sync_pictures()?;
        let input = match self.game.recorded_input() {
            Some(input) => input,
            None => self.controls.frame(sight(&self.game, &self.display))?,
        };
        self.game.begin(input, presenting, self.display.as_mut().map(|display| &mut display.renderer));
        Ok(())
    }

    /// Takes over the tick under way, if there is one, and says how long it ran.
    fn settle(&mut self) -> R<Option<Duration>> {
        let ran = self.game.settle(self.display.as_mut().map(|display| &mut display.renderer))?;
        if let Some(dumps) = &mut self.heap_dumps {
            dumps.look(&self.game)?;
        }
        Ok(ran)
    }

    fn sync_pictures(&mut self) -> R<()> {
        self.display.as_mut().map_or(Ok(()), |display| self.game.sync_pictures(&mut display.renderer))
    }

    /// A --headless run: the warmup and measured ticks without a window, then
    /// the report. It ends like a GUI tool run: a failed tick stops it, and
    /// that error, or one writing the report, is in the report and the result.
    pub(crate) fn run_headless(&mut self) -> R<()> {
        self.telemetry.booted();
        for i in 0..self.settings.frames + self.settings.warmup {
            let ticking = Instant::now();
            if let Err(error) = self.advance_tick() {
                self.error = Some(error);
                break;
            }
            let took = ticking.elapsed();
            if i >= self.settings.warmup {
                self.telemetry.ticked(took);
            }
            if let Err(error) = self.log_frame(Frame { interval: took, rules: took, tick_wait: took, ..Default::default() }) {
                self.error = Some(error);
                break;
            }
        }
        self.finish();
        self.error.clone().map_or(Ok(()), Err)
    }

    fn fail(&mut self, error: String, event_loop: &dyn HostLoop) {
        // Interactive play keeps the window open on the error, like the Web
        // player; tool runs exit at once with it.
        if !tool_run(&self.settings) && self.display.is_some() && self.stopped.is_none() {
            self.stopped = Some(Stopped::new(self.game.package(), &error));
            self.error = Some(error);
            self.finish();
            self.draw_stopped();
            return;
        }
        self.error = Some(error);
        self.finish();
        event_loop.exit();
    }

    fn draw_stopped(&mut self) {
        if let Some(display) = &mut self.display {
            display.show_pointer(true);
        }
        if let (Some(stopped), Some(display)) = (&mut self.stopped, &mut self.display)
            && let Err(error) = stopped.draw(&mut display.renderer, &display.window)
        {
            eprintln!("{error}");
        }
    }
}

/// What the controls aim at. Of the two parts, so that the controls stay free to change.
fn sight<'a>(game: &'a Game, display: &Option<Display>) -> Sight<'a> {
    Sight { snapshot: game.snapshot(), window: display.as_ref().map(Display::view) }
}

/// What the program or the app around the player asks.
impl App {
    pub(crate) fn settings(&self) -> &Settings {
        &self.settings
    }

    pub(crate) fn package(&self) -> &Package {
        self.game.package()
    }

    /// Why the run failed, if it did.
    pub(crate) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// The UI pictures the game went on without.
    fn picture_errors(&self) -> recovery::PictureErrors {
        self.display.as_ref().map(|display| display.renderer.picture_errors()).unwrap_or_default()
    }
}

/// What only a host app asks.
#[cfg(any(embedded, test))]
impl App {
    /// What the game published last.
    pub(crate) fn snapshot(&self) -> &unone_engine::WorldSnapshot {
        self.game.snapshot()
    }

    pub(crate) fn set_host_data(&mut self, channel: &str, value: &str) -> bool {
        !self.game.is_replay() && self.controls.set_host_data(channel, value)
    }
}

#[cfg(embedded)]
impl App {
    /// Game frames that reached the screen.
    pub(crate) fn drawn(&self) -> u64 {
        self.telemetry.drawn()
    }

    /// The errors the game went on from.
    pub(crate) fn recovered_errors(&self) -> Option<serde_json::Value> {
        self.game.recovered_errors(&self.picture_errors())
    }

    pub(crate) fn set_host_pad(&mut self, slot: u8, connected: bool, state: crate::gamepad::XInputGamepad) {
        self.controls.set_host_pad(slot, connected, state);
    }

    /// The window's size and uncovered part, from a host that knows them. A replay keeps its own.
    pub(crate) fn set_host_viewport(&mut self, size: winit::dpi::PhysicalSize<u32>, safe_area: [f64; 4]) -> bool {
        self.game.is_replay()
            || (self.game.set_viewport(size.width, size.height).is_ok() && self.game.set_safe_area(safe_area).is_ok())
    }

    /// A picture for UI image nodes, by its `host://` id. False before the renderer exists.
    pub(crate) fn set_host_image(&mut self, id: &str, bytes: &[u8]) -> bool {
        self.display.as_mut().is_some_and(|display| display.renderer.set_host_image(id, bytes))
    }

    /// The files of the pictures the last frame lacked because the app was still downloading them.
    pub(crate) fn pictures_coming(&self) -> Vec<String> {
        self.display.as_ref().map_or_else(Vec::new, |display| display.renderer.pictures_coming())
    }
}
