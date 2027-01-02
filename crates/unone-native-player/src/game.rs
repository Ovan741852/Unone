//! The game that runs in this player: its rules, which have a thread of their own (`rules`), what they published last
//! and, in a replay, the recorded input that drives them.
use std::{sync::Arc, time::{Duration, Instant}};

use serde_json::{Value, json};
use unone_engine::{DisplayConfig, EngineRuntime, ErrorPolicy, InputFrame, WorldSnapshot};

use crate::{
    R, Settings,
    controls::{Controls, Sight},
    package::{DataFiles, LoadedPackage, Package, start_runtime},
    pace::Ticking,
    physical::View,
    recovery,
    render::Renderer,
    replay::{self, InputSequence},
    rules::{Kernel, Rules, Ticked, Turn},
    save::{SaveFile, Store},
    settings::{resolve_seed, tool_run},
};

pub(crate) struct Game {
    package: Arc<Package>,
    rules: Rules,
    snapshot: WorldSnapshot,
    /// The scripts' memory after the last tick.
    heap: usize,
    /// See `Ticked::worked`.
    rules_worked: Option<Duration>,
    display: Option<DisplayConfig>,
    replay: Option<InputSequence>,
    /// The policy this run sent to the runtime (None is strict) and why.
    error_policy: (Option<ErrorPolicy>, &'static str),
    recovery: recovery::RecoveryLog,
}

impl Game {
    /// Starts the package's game. `settings` learns the seed and the window size it starts with.
    pub(crate) fn start(loaded: LoadedPackage, presentation: &Value, settings: &mut Settings, store: Store) -> R<Self> {
        let LoadedPackage(package, on_demand) = loaded;
        let package = Arc::new(package);
        let seed = resolve_seed(settings);
        settings.seed = Some(seed);
        let spatial_backend = settings.spatial_backend.clone()
            .or_else(|| presentation.get("spatial_backend").and_then(Value::as_str).map(str::to_owned))
            .unwrap_or_else(|| "cpu".to_owned());
        let replay = open_replay(settings, &spatial_backend)?;
        let mut project = package.host_project()?;
        if let Some(safe_area) = settings.host_safe_area {
            project.viewport_safe_area = Some(safe_area);
        }
        // Without a window nobody loads the groups; status then reads "unsupported".
        project.image_group_host = !settings.headless && package.files.contains_key(crate::asset_groups::PLAN_PATH);
        let error_policy = recovery::resolve(settings.error_policy.as_deref(), tool_run(settings), presentation)?;
        project.error_policy = error_policy.0;
        let display = project.config.display;
        // The first window size: the command line's, else the project's design size, else 1280 x 720.
        if settings.width.is_none() && settings.height.is_none() && let Some(display) = display {
            settings.width = Some(display.width.get());
            settings.height = Some(display.height.get());
        }
        let (files, settings) = (Arc::clone(&package), settings.clone());
        let (rules, snapshot) = Rules::start(move || {
            let mut save = SaveFile::open(&settings, store, &project)?;
            project.restored_save = save.take_restored();
            let data = files.data_assets(&project)?;
            let mut runtime = start_runtime(project, seed, Some(settings.window_size()), data)?;
            let mut on_demand = DataFiles::new(files, on_demand, !settings.goes_on_beside());
            runtime.data_assets().set_reader(move |source| on_demand.read(source));
            attach_spatial_backend(&mut runtime, &spatial_backend)?;
            let snapshot = prewarm(&mut runtime, settings.prewarm_ticks)?;
            // Game.start may already have replaced the restored payload.
            save.persist(&runtime)?;
            Ok((Kernel { runtime, save }, snapshot))
        })?;
        Ok(Self { package, rules, snapshot, heap: 0, rules_worked: None, display, replay, error_policy, recovery: Default::default() })
    }

    pub(crate) fn package(&self) -> &Arc<Package> {
        &self.package
    }

    /// What the last tick published; one still under way comes with `settle`.
    pub(crate) fn snapshot(&self) -> &WorldSnapshot {
        &self.snapshot
    }

    /// Whether the game has `onHide` or `onShow`. A replay hears what was recorded.
    pub(crate) fn hears_of_leaving(&self) -> bool {
        !self.is_replay() && self.rules.ask(|kernel| kernel.runtime.has_visibility_hooks())
    }

    /// Every object the scripts hold (`EngineRuntime::heap_dump`).
    pub(crate) fn heap_dump(&self) -> Option<String> {
        self.rules.ask(|kernel| kernel.runtime.script_heap().dump())
    }

    /// See `Ticked::worked`.
    pub(crate) fn rules_worked(&self) -> Option<Duration> {
        self.rules_worked
    }

    pub(crate) fn heap(&self) -> usize {
        self.heap
    }

    pub(crate) fn display(&self) -> Option<DisplayConfig> {
        self.display
    }

    /// Whether a bad picture is left out instead of ending the run.
    pub(crate) fn is_lenient(&self) -> bool {
        self.error_policy.0.is_some()
    }
}

/// Ticks.
impl Game {
    pub(crate) fn is_replay(&self) -> bool {
        self.replay.is_some()
    }

    /// How the ticks of the next frame are chosen.
    pub(crate) fn ticking(&self, settings: &Settings) -> Ticking {
        if settings.freeze_simulation || self.snapshot.application.quit_requested || self.awaits_presentation() {
            Ticking::Held
        } else if settings.fixed_tick {
            Ticking::EachFrame
        } else {
            Ticking::RealTime
        }
    }

    /// The recorded input of the next tick, in a replay.
    pub(crate) fn recorded_input(&self) -> Option<InputFrame> {
        self.replay.as_ref().map(InputSequence::frame)
    }

    /// Begins a tick with `input`, for the renderer that shows the game, if any; `settle` takes over what comes of it.
    /// Both GUI and headless replay use the kernel's normalized input entry point.
    pub(crate) fn begin(&mut self, mut input: InputFrame, presenting: bool, renderer: Option<&mut Renderer>) {
        // Presentation readiness is recorded input. A replay's own receipts
        // remain authoritative unless it asked for this machine's.
        if self.replay.as_ref().is_none_or(InputSequence::has_live_resources) && let Some(renderer) = renderer {
            input.presentation_resources = renderer.sprite_feedback(&self.snapshot);
        }
        self.rules.begin(Turn { input, presenting, keeps_save: true });
    }

    /// Whether a tick runs beside what the player does now.
    pub(crate) fn is_ticking(&self) -> bool {
        self.rules.is_ticking()
    }

    /// Waits for the tick under way and shows what it published. Says how long it ran; None without one.
    pub(crate) fn settle(&mut self, mut renderer: Option<&mut Renderer>) -> R<Option<Duration>> {
        let Some(ticked) = self.rules.take() else { return Ok(None) };
        let Ticked { snapshot, took, worked, heap } = ticked?;
        (self.snapshot, self.heap, self.rules_worked) = (snapshot, heap, worked);
        if self.snapshot.recovered_errors.is_some() && let Some(renderer) = &mut renderer {
            renderer.asset_groups().resend();
        }
        let pictures = renderer.map(|renderer| renderer.picture_errors()).unwrap_or_default();
        for line in self.recovery.observe(self.snapshot.recovered_errors.as_ref(), &pictures, Instant::now()) {
            recovery::warn(&line);
        }
        if let Some(replay) = &mut self.replay {
            replay.applied();
        }
        Ok(Some(took))
    }

    /// Tells the game that it is put away, while it still can run. The system may freeze the app as soon as this returns, so
    /// it waits for that tick, and for what the game saves in it to be on disk. A game without `onHide` and `onShow` is
    /// told nothing and gets no tick it would not have had; one that stands still hears of both when it goes on.
    pub(crate) fn put_away(&mut self, controls: &mut Controls, window: Option<View>, mut renderer: Option<&mut Renderer>, settings: &Settings) -> R<()> {
        if !self.hears_of_leaving() {
            return Ok(());
        }
        controls.put_away();
        self.settle(renderer.as_deref_mut())?;
        if matches!(self.ticking(settings), Ticking::Held) {
            return Ok(());
        }
        // Nothing is drawn any more, so no picture is asked for.
        let input = controls.frame(Sight { snapshot: &self.snapshot, window })?;
        self.begin(input, true, renderer.as_deref_mut());
        self.settle(renderer)?;
        self.rules.ask(|kernel| kernel.save.settle())
    }

    /// Lets a tick under way end without showing it: the run is over.
    pub(crate) fn leave(&mut self) {
        drop(self.rules.take());
    }

    /// A tick nobody plays: without input, and without keeping its save.
    #[cfg(any(embedded, target_os = "macos", test))]
    pub(crate) fn run_idle(&mut self) -> R<()> {
        self.rules.begin(Turn { input: InputFrame::default(), presenting: true, keeps_save: false });
        self.snapshot = self.rules.take().expect("a tick was begun")?.snapshot;
        Ok(())
    }

    /// A replay's frame is on the screen: the next may run.
    pub(crate) fn presented(&mut self) {
        if let Some(replay) = &mut self.replay {
            replay.presented();
        }
    }

    /// Whether a replay's last tick still has to reach the screen. A lost
    /// surface is tried again without consuming another input.
    pub(crate) fn awaits_presentation(&self) -> bool {
        self.replay.as_ref().is_some_and(InputSequence::awaits_presentation)
    }
}

/// What the window and the renderer have to do with the game.
impl Game {
    /// Tells the game its window's size. The display surface can resize in a
    /// replay too, but OS window events are not replay input.
    pub(crate) fn set_viewport(&mut self, width: u32, height: u32) -> R<()> {
        if !self.is_replay() && height > 0 {
            self.rules.ask(move |game| game.runtime.set_viewport_size(width.max(1), height).map_err(|e| e.explanation))?;
        }
        Ok(())
    }

    /// The part of the window nothing covers, in percent of its left, top, right and bottom.
    #[cfg(any(embedded, target_os = "ios"))]
    pub(crate) fn set_safe_area(&mut self, [left, top, right, bottom]: [f64; 4]) -> R<()> {
        self.rules.ask(move |game| game.runtime.set_viewport_safe_area(left, top, right, bottom).map_err(|e| e.explanation))
    }

    /// Publishes again what the game shows, after its window was told to it.
    pub(crate) fn observe(&mut self) {
        self.snapshot = self.rules.ask(|game| game.runtime.observe());
    }

    /// Brings the lists to where the player has scrolled them, and asks for the rows that come into view there. No tick runs
    /// for that; while one is under way the rows wait for the next frame. In a released game a list whose rows fail stays
    /// as it is, and the game goes on.
    pub(crate) fn scroll(&mut self, controls: &mut Controls, window: Option<View>, now: Instant) -> R<()> {
        controls.scroll(Sight { snapshot: &self.snapshot, window }, now);
        if self.is_ticking() {
            return Ok(());
        }
        let rows = controls.lacking_rows();
        if rows.is_empty() {
            return Ok(());
        }
        let failed: Vec<_> = self.rules.ask(move |game| rows.iter().filter_map(|rows| game.runtime.ui_request(rows.request()).err()).collect());
        self.observe();
        for error in failed {
            if !self.is_lenient() { return Err(error); }
            recovery::warn(&format!("UNONE_PLAYER_RECOVERED the rows of a list: {error}"));
        }
        Ok(())
    }

    /// Hands the renderer the pictures the game asks for now.
    pub(crate) fn sync_pictures(&self, renderer: &mut Renderer) -> R<()> {
        let (groups, sprites) = (renderer.asset_groups().revision(), renderer.sprite_plan_revision());
        let (groups, plan) = self.rules.ask(move |game| {
            (game.runtime.image_group_plan_since(groups), game.runtime.sprite_resource_plan_since(sprites))
        });
        renderer.asset_groups().accept(groups);
        renderer.sync_sprite_resources(&self.snapshot, plan, &self.package)
    }

    pub(crate) fn draw(&self, renderer: &mut Renderer) -> R<bool> {
        renderer.render(&self.snapshot, &self.package)
    }
}

/// What the report of a run says about the game.
impl Game {
    /// The errors the game went on from: the runtime's, and the pictures left out.
    pub(crate) fn recovered_errors(&self, pictures: &recovery::PictureErrors) -> Option<Value> {
        recovery::all(self.snapshot.recovered_errors.as_ref(), pictures)
    }

    pub(crate) fn error_policy_report(&self, pictures: &recovery::PictureErrors) -> Value {
        recovery::report(self.error_policy.0.as_ref(), self.error_policy.1, self.recovered_errors(pictures))
    }

    pub(crate) fn save_report(&self) -> Value {
        self.rules.ask(|game| game.save.report())
    }

    /// Shader materials drawn as the scene does not say, so that their programs could not be built ahead.
    pub(crate) fn undeclared_shader_looks(&self) -> Vec<String> {
        self.rules.ask(|game| game.runtime.undeclared_shader_looks())
    }

    pub(crate) fn spatial_report(&self) -> Value {
        self.rules.ask(|game| game.runtime.spatial().report())
    }

    pub(crate) fn replay_report(&self) -> Option<Value> {
        self.replay.as_ref().map(InputSequence::report)
    }
}

fn open_replay(settings: &Settings, spatial_backend: &str) -> R<Option<InputSequence>> {
    replay::validate_spatial_backend(settings.input_sequence.is_some(), spatial_backend)?;
    let Some(path) = &settings.input_sequence else { return Ok(None) };
    replay::validate_options(settings.fixed_tick, settings.warmup, settings.prewarm_ticks,
        settings.freeze_simulation, settings.frames, settings.measure_seconds)?;
    InputSequence::load(path, settings.live_resources).map(Some)
}

/// content/presentation.json, or an empty object when the package has none.
pub(crate) fn read_presentation(package: &Package) -> R<Value> {
    Ok(package.files.get("content/presentation.json")
        .map(|bytes| serde_json::from_slice::<Value>(bytes)).transpose()
        .map_err(|e| e.to_string())?.unwrap_or_else(|| json!({})))
}

/// Run spatial queries on the GPU when the backend asks for it ("auto" only
/// when an adapter is available).
fn attach_spatial_backend(runtime: &mut EngineRuntime, spatial_backend: &str) -> R<()> {
    match spatial_backend {
        "cpu" => {}
        "gpu" => runtime.spatial().set_executor(Box::new(unone_spatial_gpu::SpatialGpuExecutor::new()?))?,
        "auto" => {
            if let Ok(executor) = unone_spatial_gpu::SpatialGpuExecutor::new() {
                runtime.spatial().set_executor(Box::new(executor))?;
            }
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    const SCRIPT: &str = "return {start=function(api) end,update=function(api) api.observation.set('viewport',api.ui.getViewport()) end}";

    /// A game that says how large its window is; `inputs` names a recorded sequence to replay.
    fn game(inputs: Option<&std::path::Path>) -> Game {
        let project = json!({"config":{"name":"viewport","entry_script":"main.luau",
            "systems":{"save":false,"physics2d":false,"physics3d":false}},"scene":{"entities":[]},"script":SCRIPT});
        let files = [("content/project.json".into(), serde_json::to_vec(&project).unwrap())].into();
        let package = Package { on_demand: None, code: Default::default(), digest: "fixture".into(), files };
        let mut settings = Settings { headless: true, fixed_tick: true, frames: 5, input_sequence: inputs.map(Into::into), ..Default::default() };
        Game::start(package.into(), &json!({}), &mut settings, Store::Unavailable("no save".into())).unwrap()
    }

    fn after_a_tick(game: &mut Game) -> String {
        let input = game.recorded_input().unwrap_or_default();
        game.begin(input, true, None);
        game.settle(None).unwrap();
        unone_engine::observation_digest(game.snapshot()).unwrap()
    }

    #[test]
    fn a_window_size_reaches_a_played_game_and_never_a_replay() {
        let inputs = std::env::temp_dir().join(format!("unone-native-viewport-{}.json", std::process::id()));
        std::fs::write(&inputs, "[]").unwrap();
        let (mut still, mut resized, mut played) = (game(Some(&inputs)), game(Some(&inputs)), game(None));
        for [width, height] in [[800, 600], [720, 1280], [0, 0], [2560, 1440]] {
            resized.set_viewport(width, height).unwrap();
            assert_eq!(after_a_tick(&mut resized), after_a_tick(&mut still));
        }
        played.set_viewport(720, 1280).unwrap();
        for _ in 0..4 {
            after_a_tick(&mut played);
        }
        assert_ne!(played.snapshot().observations["viewport"], still.snapshot().observations["viewport"]);
        std::fs::remove_file(inputs).unwrap();
    }

    #[test]
    fn what_a_tick_publishes_shows_once_it_is_taken_over_and_what_is_told_meanwhile_comes_after_it() {
        let mut game = game(None);
        let viewport = |game: &Game| game.snapshot().observations["viewport"].clone();
        after_a_tick(&mut game);
        let (frame, small) = (game.snapshot().frame, viewport(&game));
        game.begin(InputFrame::default(), true, None);
        assert!(game.is_ticking());
        game.set_viewport(720, 1280).unwrap();
        assert_eq!(game.snapshot().frame, frame, "the one before stays while a tick runs");
        assert!(game.settle(None).unwrap().is_some());
        assert_eq!((game.snapshot().frame, viewport(&game)), (frame + 1, small.clone()));
        assert!(game.settle(None).unwrap().is_none(), "nothing is under way");
        after_a_tick(&mut game);
        assert_ne!(viewport(&game), small);
        game.begin(InputFrame::default(), true, None);
        game.leave();
        assert_eq!(game.snapshot().frame, frame + 2, "a run that is over shows no other tick");
    }
}
