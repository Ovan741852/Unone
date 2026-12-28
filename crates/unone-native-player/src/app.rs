//! The running game: starting it from a package, advancing its ticks, and
//! stopping it on failure.
use std::{path::PathBuf, rc::Rc, time::Instant};

use serde_json::{Value, json};
use unone_engine::{EngineRuntime, WindowsGpuMemory, WorldSnapshot};

use crate::{
    R, Settings, audio, gamepad,
    host::{HostLoop, SharedWindow},
    keyboard, mouse, physical,
    package::{LoadedPackage, Package, start_runtime},
    recovery, render, replay,
    report::Samples,
    save,
    settings::{resolve_seed, tool_run, windows_gpu_memory},
    startup, ui,
};

pub(crate) struct App {
    pub(crate) gpu_memory: WindowsGpuMemory,
    pub(crate) input_replay: Option<replay::InputSequence>,
    pub(crate) save: save::SaveFile,
    pub(crate) replay_pending_presentation: bool,
    pub(crate) host_input: unone_engine::InputFrame,
    pub(crate) pending_host_data: std::collections::BTreeMap<String, String>,
    #[cfg(embedded)]
    pub(crate) embedded_pads: gamepad::EmbeddedPads,
    /// Live controllers, created on the first interactive tick.
    pub(crate) gamepads: Option<gamepad::Gamepads>,
    pub(crate) keyboard_input: keyboard::ActionQueue,
    pub(crate) mouse_right_input: mouse::ScreenButtonQueue,
    pub(crate) mouse_middle_input: mouse::ScreenButtonQueue,
    pub(crate) pointer_edges: std::collections::VecDeque<unone_engine::PointerInput>,
    pub(crate) world_pointer_owner: Option<u64>,
    /// Ordered input rows, when the package declares physical_input.
    pub(crate) physical: Option<physical::Queue>,
    pub(crate) ui_input: ui::PointerRouter,
    pub(crate) cursor: [f64; 2],
    pub(crate) package: Rc<Package>,
    pub(crate) runtime: EngineRuntime,
    pub(crate) snapshot: WorldSnapshot,
    pub(crate) settings: Settings,
    pub(crate) report: Option<PathBuf>,
    pub(crate) window: Option<SharedWindow>,
    pub(crate) renderer: Option<render::Renderer>,
    pub(crate) ready_emitted: bool,
    pub(crate) audio: audio::NativeAudio,
    pub(crate) last: Option<Instant>,
    /// Elapsed nanoseconds times 60 not yet run as ticks; a tick is 10^9.
    pub(crate) tick_backlog: u128,
    pub(crate) dropped: u64,
    pub(crate) drawn: u64,
    pub(crate) samples: Samples,
    pub(crate) boot: Instant,
    pub(crate) boot_ms: f64,
    pub(crate) error: Option<String>,
    pub(crate) paused: bool,
    pub(crate) capture_start: Option<Instant>,
    pub(crate) measured_ms: f64,
    pub(crate) measured_initial_frame: Option<u64>,
    pub(crate) captures: Vec<(String, f64)>,
    pub(crate) presentation_warnings: std::collections::BTreeSet<String>,
    pub(crate) quit_request_presented: bool,
    /// The policy this run sent to the runtime (None is strict) and why.
    pub(crate) error_policy: (Option<unone_engine::ErrorPolicy>, &'static str),
    pub(crate) recovery: recovery::RecoveryLog,
    /// Interactive play that fails once its renderer exists shows the error
    /// until the window closes (startup::Stopped).
    pub(crate) stopped: Option<startup::Stopped>,
}

impl App {
    pub(crate) fn sync_sprite_resources(&mut self)->R<()> {
        if let Some(renderer)=&mut self.renderer {
            let groups=self.runtime.image_group_plan_since(renderer.asset_groups().revision());
            renderer.asset_groups().accept(groups);
            let plan=self.runtime.sprite_resource_plan_since(renderer.sprite_plan_revision());
            renderer.sync_sprite_resources(&self.snapshot,plan,&self.package)?;
        }
        Ok(())
    }
    #[cfg(any(embedded, test))]
    pub(crate) fn set_host_data(&mut self, channel: &str, value: &str) -> bool {
        use unone_engine::{valid_host_data_channel, HOST_DATA_MAX_BYTES, HOST_DATA_MAX_CHANNELS};
        if self.input_replay.is_some() || !valid_host_data_channel(channel) || value.len() > HOST_DATA_MAX_BYTES
            || (!self.pending_host_data.contains_key(channel) && self.pending_host_data.len() >= HOST_DATA_MAX_CHANNELS)
            || serde_json::from_str::<serde_json::Value>(value).is_err() {
            return false;
        }
        self.pending_host_data.insert(channel.to_owned(), value.to_owned());
        true
    }

    /// A picture for UI image nodes, by its `host://` id. False before the renderer exists.
    #[cfg(embedded)]
    pub(crate) fn set_host_image(&mut self, id: &str, bytes: &[u8]) -> bool {
        self.renderer.as_mut().is_some_and(|renderer| renderer.set_host_image(id, bytes))
    }

    /// The files of the pictures the last frame lacked because the app was still downloading them.
    #[cfg(embedded)]
    pub(crate) fn pictures_coming(&self) -> Vec<String> {
        self.renderer.as_ref().map_or_else(Vec::new, |renderer| renderer.pictures_coming())
    }

    /// Both GUI and headless replay use the kernel's normalized input entry point.
    pub(crate) fn advance_tick(&mut self) -> R<()> {
        self.sync_sprite_resources()?;
        let mut input = if let Some(replay) = &self.input_replay {
            replay.frame()
        } else {
            self.live_input()?
        };
        // Presentation readiness is recorded input. A replay's own receipts
        // remain authoritative unless it asked for this machine's.
        if self.input_replay.as_ref().is_none_or(|replay| replay.live_resources) && let Some(renderer)=&mut self.renderer {
            input.presentation_resources=renderer.sprite_feedback(&self.snapshot);
        }
        self.snapshot = self.runtime.tick_with_input(&input).map_err(|error| error.explanation)?;
        if self.snapshot.recovered_errors.is_some() && let Some(renderer)=&mut self.renderer {
            renderer.asset_groups().resend();
        }
        let pictures = self.picture_errors();
        for line in self.recovery.observe(self.snapshot.recovered_errors.as_ref(), &pictures, Instant::now()) {
            recovery::warn(&line);
        }
        if let Some(replay) = &mut self.input_replay { replay.applied(); }
        self.save.persist(&self.runtime)
    }

    /// The UI pictures the game went on without.
    pub(crate) fn picture_errors(&self) -> recovery::PictureErrors {
        self.renderer.as_ref().map(render::Renderer::picture_errors).unwrap_or_default()
    }

    /// This tick's input from the player's own devices and UI.
    fn live_input(&mut self) -> R<unone_engine::InputFrame> {
        self.ui_input.reconcile(self.snapshot.ui.as_deref());
        if let Some(error) = self.ui_input.take_error() { return Err(error); }
        if let Some((action, down)) = self.ui_input.next_edge() {
            self.host_input.actions.insert(action, down);
        }
        let mut input = self.host_input.clone();
        input.host_data = std::mem::take(&mut self.pending_host_data);
        #[cfg(embedded)]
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
        input.physical = self.physical.as_mut().map(physical::Queue::lease).transpose()?;
        Ok(input)
    }

    /// The declared input rows with the window as it is now; None without a declaration or a window.
    pub(crate) fn physical(&mut self) -> Option<&mut physical::Queue> {
        let window = self.window.as_ref()?;
        let (size, scale) = (window.inner_size(), window.scale_factor());
        let queue = self.physical.as_mut()?;
        queue.viewport(physical::View { width: size.width, height: size.height, scale });
        Some(queue)
    }

    pub(crate) fn reset_input(&mut self) {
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
    pub(crate) fn world_pointer(&mut self, x: f64, y: f64, down: bool, edge: bool) {
        let p = self.pointer_at(x, y, down);
        self.host_input.pointer = Some(p.clone());
        if edge {
            self.pointer_edges.push_back(p);
        }
    }
    pub(crate) fn new(
        package: impl Into<LoadedPackage>,
        settings: Settings,
        report: Option<PathBuf>,
        boot: Instant,
        store: save::Store,
    ) -> R<Self> {
        let Booted { package, settings, gpu_memory, input_replay, save, runtime, snapshot, error_policy, physical } =
            Booted::start(package.into(), settings, store)?;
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
            #[cfg(embedded)]
            embedded_pads: Default::default(),
            gamepads: None,
            keyboard_input: Default::default(),
            mouse_right_input: Default::default(),
            mouse_middle_input:Default::default(),
            pointer_edges: Default::default(),
            world_pointer_owner: None,
            physical,
            runtime,
            snapshot,
            settings,
            report,
            window: None,
            renderer: None,
            ready_emitted: false,
            audio,
            last: None,
            tick_backlog: 0,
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
    pub(crate) fn adopt(&mut self, window: SharedWindow, mut renderer: render::Renderer) -> R<()> {
        if renderer.memory_profile() != self.gpu_memory {
            return Err("WINDOWS_GPU_MEMORY_MISMATCH: startup and game device settings differ".into());
        }
        renderer.set_lod_enabled(!self.settings.disable_lod);
        renderer.leave_out_bad_pictures(self.error_policy.0.is_some());
        if self.settings.gpu_times {
            renderer.time_frames();
        }
        let size = window.inner_size();
        replay::update_runtime_viewport(&mut self.runtime, self.input_replay.is_some(), size.width, size.height)?;
        self.snapshot = self.runtime.observe();
        if let Some(physical) = &mut self.physical {
            physical.activate(physical::View { width: size.width, height: size.height, scale: window.scale_factor() });
        }
        self.window = Some(window);
        self.renderer = Some(renderer);
        self.audio.resume();
        self.boot_ms = self.boot.elapsed().as_secs_f64() * 1000.;
        Ok(())
    }
    pub(crate) fn draw_stopped(&mut self) {
        if let (Some(stopped), Some(renderer), Some(window)) = (&mut self.stopped, &mut self.renderer, &self.window)
            && let Err(error) = stopped.draw(renderer, window)
        {
            eprintln!("{error}");
        }
    }
    pub(crate) fn fail(&mut self, e: String, event_loop: &dyn HostLoop) {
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

/// What `App::new` sets up before any window: the started runtime, its
/// first snapshot and the settings it ran with.
pub(crate) struct Booted {
    package: Rc<Package>,
    settings: Settings,
    gpu_memory: WindowsGpuMemory,
    input_replay: Option<replay::InputSequence>,
    save: save::SaveFile,
    pub(crate) runtime: EngineRuntime,
    pub(crate) snapshot: WorldSnapshot,
    error_policy: (Option<unone_engine::ErrorPolicy>, &'static str),
    physical: Option<physical::Queue>,
}

impl Booted {
    pub(crate) fn start(loaded: LoadedPackage, mut settings: Settings, store: save::Store) -> R<Self> {
        let LoadedPackage(package, lazy) = loaded;
        let package = Rc::new(package);
        if !settings.measure_seconds.is_finite() || settings.measure_seconds < 0. {
            return Err("INVALID_MEASUREMENT_DURATION".into());
        }
        let seed = resolve_seed(&settings);
        settings.seed = Some(seed);
        let presentation = read_presentation(&package)?;
        let gpu_memory = windows_gpu_memory(&presentation)?;
        let spatial_backend = settings.spatial_backend.clone()
            .or_else(|| presentation.get("spatial_backend").and_then(Value::as_str).map(str::to_owned))
            .unwrap_or_else(|| "cpu".to_owned());
        replay::validate_spatial_backend(settings.input_sequence.is_some(),&spatial_backend)?;
        let input_replay = if let Some(path) = &settings.input_sequence {
            replay::validate_options(settings.fixed_tick, settings.warmup, settings.prewarm_ticks,
                settings.freeze_simulation, settings.frames, settings.measure_seconds)?;
            Some(replay::InputSequence::load(path, settings.live_resources)?)
        } else { None };
        let mut project = package.host_project()?;
        if let Some(safe_area) = settings.host_safe_area {
            project.viewport_safe_area = Some(safe_area);
        }
        // Without a window nobody loads the groups; status then reads "unsupported".
        project.image_group_host = !settings.headless && package.files.contains_key(crate::asset_groups::PLAN_PATH);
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
        let mut runtime = start_runtime(project,seed,Some([settings.width.unwrap_or(1280),settings.height.unwrap_or(720)]),data)?;
        if let Some(mut read) = lazy {
            let shared = Rc::clone(&package);
            runtime.set_data_asset_reader(move |source| match shared.get(&format!("content/{source}")) {
                Ok(bytes) => Ok(bytes.to_vec()),
                Err(_) => read(source),
            });
        }
        attach_spatial_backend(&mut runtime, &spatial_backend)?;
        let snapshot = prewarm(&mut runtime, settings.prewarm_ticks)?;
        // Game.start may already have replaced the restored payload.
        save.persist(&runtime)?;
        // A replay's frames carry their own rows.
        let physical = if input_replay.is_none() { physical::Queue::declared(&presentation) } else { None };
        Ok(Self { package, settings, gpu_memory, input_replay, save, runtime, snapshot, error_policy, physical })
    }
}

/// content/presentation.json, or an empty object when the package has none.
fn read_presentation(package: &Package) -> R<Value> {
    Ok(package.files.get("content/presentation.json")
        .map(|bytes| serde_json::from_slice::<Value>(bytes)).transpose()
        .map_err(|e| e.to_string())?.unwrap_or_else(|| json!({})))
}

/// Run spatial queries on the GPU when the backend asks for it ("auto" only
/// when an adapter is available).
fn attach_spatial_backend(runtime: &mut EngineRuntime, spatial_backend: &str) -> R<()> {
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
    Ok(())
}

/// The first snapshot after `ticks` ticks run before the window opens,
/// stopping early when the game asks to quit.
fn prewarm(runtime: &mut EngineRuntime, ticks: u64) -> R<WorldSnapshot> {
    let mut snapshot = runtime.observe();
    for _ in 0..ticks {
        if snapshot.application.quit_requested { break; }
        snapshot = runtime.tick().map_err(|e| e.explanation)?;
    }
    Ok(snapshot)
}
