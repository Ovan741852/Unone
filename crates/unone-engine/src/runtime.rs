use std::{cell::RefCell, collections::{BTreeMap, BTreeSet}, rc::Rc, sync::Arc};
#[cfg(feature = "dev-tools")]
use std::{path::PathBuf, time::SystemTime};

use mlua::{Function, Lua, Table};
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::{
    diagnostics::{ActionSuggestion, Diagnostic, SourceLocation},
    performance::{FrameCounts, PerformanceCollector, StartupPhase, timed},
    project::{ProjectConfig, ProjectPaths},
    systems::SystemSettings,
    ui::UiTree,
    world::{SceneFile, World, WorldSnapshot},
};

const FIXED_DT: f64 = 1.0 / 60.0;

// Building a runtime and loading its script.
mod construct;
mod determinism;
mod script_load;
mod script_modules;
// One frame: the input it admits, the transaction, rollback checkpoints, runs.
mod frame;
mod input;
mod rollback;
mod run;
// State the Engine API reads and writes, and the API itself.
mod bindings;
mod deferred_data;
mod host_time;
#[cfg(feature = "jobs")]
mod jobs;
mod save_state;
mod spatial;
mod spatial_metrics;
mod sprite_resources;
mod ui_viewport;
// What hosts hand the runtime and what it reports back.
mod host_work;
mod reports;
// Developer and preview tools.
#[cfg(feature = "dev-tools")]
mod analyzer;
#[cfg(feature = "dev-tools")]
pub(crate) mod import_nodes;
#[cfg(feature = "preview-tools")]
mod memory;
#[cfg(feature = "phase-profile")]
mod phase_profile;
#[cfg(feature = "preview-tools")]
mod preview;
#[cfg(feature = "preview-tools")]
mod profiling;
#[cfg(feature = "dev-tools")]
mod replay_adapter;
#[cfg(feature = "dev-tools")]
pub(crate) mod script_watchdog;
#[cfg(feature = "dev-tools")]
mod test_suite;
#[cfg(feature = "preview-tools")]
mod vm_metrics;
#[cfg(all(test, feature = "ui"))]
mod ui_snapshot_tests;

#[cfg(feature = "preview-tools")]
pub use preview::{DebugControl, DebugTab, PreviewRequest};
pub use reports::{CheckReport, RunReport, TestCaseReport, TestSuiteReport, TraceEvent, TypeCheckReport};
pub use rollback::Checkpoint;
#[cfg(feature = "dev-tools")]
pub use script_modules::read_from_disk as read_script_modules;
pub use script_modules::{MAX_SCRIPT_MODULES, ScriptModuleSources};
pub use spatial::SpatialTask;
#[cfg(feature = "dev-tools")]
pub use test_suite::{SelectedTest, TestSelection, test_suite_diagnostics};

use bindings::build_api;
use input::{InputState, InputTick};
use save_state::SaveState;
use script_modules::ScriptModules;
use ui_viewport::UiViewportState;

/// Compute the canonical digest for an already generated observation snapshot.
///
/// Packed instance pose bytes are presentation-only and are not hashed. The
/// digest still includes batch identity (`asset`, `count`, `format`) plus the
/// rest of `WorldSnapshot`. Encoding is read-only relative to runtime state.
pub fn observation_digest(snapshot: &WorldSnapshot) -> Result<String, serde_json::Error> {
    // The canonical bytes reach the hash in chunks as they are written: the
    // same digest, without first growing a world-sized buffer to hold them.
    let mut writer = std::io::BufWriter::with_capacity(DIGEST_CHUNK_BYTES, HashWriter(Sha256::new()));
    serde_json::to_writer(&mut writer, snapshot)?;
    let HashWriter(hash) = writer
        .into_inner()
        .map_err(|error| <serde_json::Error as serde::ser::Error>::custom(error.into_error()))?;
    Ok(format!("sha256:{}", hex(&hash.finalize())))
}

const DIGEST_CHUNK_BYTES: usize = 64 * 1024;

/// Feeds every byte written to a SHA-256 hash.
struct HashWriter(Sha256);

impl std::io::Write for HashWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.update(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Serialize the canonical world (no instance pose payloads) and its digest.
pub fn encode_observation(
    snapshot: &WorldSnapshot,
) -> Result<(Box<serde_json::value::RawValue>, String), serde_json::Error> {
    let raw = serde_json::value::to_raw_value(snapshot)?;
    let digest = format!("sha256:{}", hex_digest(raw.get().as_bytes()));
    Ok((raw, digest))
}

/// A project a host assembled from bytes it fetched itself.
///
/// Defaults match a file-backed project that declares nothing, so a host adds
/// only what it actually has.
#[derive(Debug, Default)]
pub struct SourceProject {
    pub config: ProjectConfig,
    pub source: String,
    /// Entry chunk precompiled by `compile_production_script`; replaces `source`.
    pub script_bytecode: Option<Vec<u8>>,
    pub job_sources: BTreeMap<String, String>,
    /// Modules the entry script may `require`, keyed by their path relative
    /// to the entry script's directory ("world/terrain.luau").
    pub script_modules: BTreeMap<String, String>,
    /// Module chunks precompiled by `compile_production_modules`, keyed like
    /// `script_modules`; replaces them.
    pub script_module_bytecode: BTreeMap<String, Vec<u8>>,
    pub scene: Option<SceneFile>,
    pub seed: u64,
    pub restored_save: Option<serde_json::Value>,
    pub viewport_aspect: Option<f64>,
    pub viewport_size: Option<[u32;2]>,
    /// Normalized left, top, right and bottom insets, available at Game.start.
    pub viewport_safe_area: Option<[f64;4]>,
    /// Declared data assets and the bytes the host delivered for each.
    pub data_assets: Vec<crate::DataAssetDecl>,
    pub data: BTreeMap<String, Vec<u8>>,
    pub asset_catalog: Vec<crate::AssetCatalogEntry>,
    /// Strict unless a presenting host opts in; in force from `Game.start` on.
    pub error_policy: crate::ErrorPolicy,
    /// Group names from the project's image plan; empty without one.
    pub image_groups: Vec<String>,
    /// Texture selectors that may be held separately from named groups.
    pub image_streams: Vec<String>,
    /// The host applies api.assets.imageGroups requests and reports their state.
    pub image_group_host: bool,
}

/// The state the host and the Luau API share. The runtime owns one; the API
/// bindings hold clones of the same cells.
///
/// A new cell needs three decisions, and the compiler asks for each because
/// these name every field: what a hot-reload candidate gets
/// (`reload_candidate`), what a failed reload puts back
/// (`capture_reload_state`), and what a rollback checkpoint copies
/// (`EngineRuntime::checkpoint`). State that a failed frame must undo also
/// needs a scope in `FrameScopes` (runtime/frame.rs); nothing checks that.
#[derive(Clone)]
struct ApiState {
    sprite_resources: Rc<RefCell<sprite_resources::Registry>>,
    image_groups: Rc<RefCell<crate::image_groups::Registry>>,
    host_time: Rc<RefCell<crate::host_time::HostTime>>,
    spatial: Rc<RefCell<spatial::SpatialBatches>>,
    runtime_packages: BTreeMap<String, String>,
    #[cfg(feature = "jobs")]
    jobs: Rc<RefCell<jobs::Jobs>>,
    #[cfg(feature = "preview-tools")]
    debug_tools: Rc<RefCell<preview::DebugTools>>,
    world: Rc<RefCell<World>>,
    input: Rc<RefCell<InputState>>,
    /// The game's random generator; rollback checkpoints copy it.
    random: Rc<RefCell<DeterministicRng>>,
    trace: Rc<RefCell<Vec<TraceEvent>>>,
    observations: Rc<RefCell<crate::ObservationFields>>,
    ui: Rc<RefCell<Option<Arc<UiTree>>>>,
    ui_viewport: Rc<RefCell<UiViewportState>>,
    save_payload: Rc<RefCell<SaveState>>,
    /// The on-demand request registry.
    data_assets: Rc<RefCell<crate::data_assets::DataAssets>>,
    /// What the game measured with api.profile.
    script_profile: Rc<RefCell<crate::performance::ScriptProfile>>,
    /// Depth of host-driven UI view callbacks (virtual renderItem). Simulation
    /// mutators refuse to run while it is nonzero.
    pure_view: Rc<std::cell::Cell<usize>>,
    /// The host-chosen error policy and what it recovered from.
    errors: Rc<RefCell<crate::error_policy::ErrorState>>,
}

impl ApiState {
    /// Spatial batches and jobs accept work once a script generation has loaded.
    fn loaded(&self) {
        self.spatial.borrow_mut().loaded();
        #[cfg(feature = "jobs")]
        self.jobs.borrow_mut().loaded();
    }

    /// The cells a hot-reload candidate runs `onReload` against. Resources,
    /// time, spatial work, jobs and debug tools are private copies; with
    /// `private_world` the world is too, so a failed candidate discards every
    /// world-owned subsystem together. The rest are the live cells.
    #[cfg(feature = "dev-tools")]
    fn reload_candidate(&self, private_world: bool) -> ApiState {
        let world = if private_world {
            Rc::new(RefCell::new(self.world.borrow().clone()))
        } else {
            Rc::clone(&self.world)
        };
        ApiState {
            sprite_resources: Rc::new(RefCell::new(self.sprite_resources.borrow().clone())),
            image_groups: Rc::new(RefCell::new(self.image_groups.borrow().clone())),
            host_time: Rc::new(RefCell::new(self.host_time.borrow().clone())),
            spatial: Rc::new(RefCell::new(self.spatial.borrow().reload_candidate())),
            runtime_packages: self.runtime_packages.clone(),
            #[cfg(feature = "jobs")]
            jobs: Rc::new(RefCell::new(self.jobs.borrow().reload_candidate())),
            debug_tools: Rc::new(RefCell::new(preview::DebugTools::with_revision(
                self.debug_tools.borrow().revision + 1,
            ))),
            world,
            input: Rc::clone(&self.input),
            random: Rc::clone(&self.random),
            trace: Rc::clone(&self.trace),
            observations: Rc::clone(&self.observations),
            ui: Rc::clone(&self.ui),
            ui_viewport: Rc::clone(&self.ui_viewport),
            save_payload: Rc::clone(&self.save_payload),
            data_assets: Rc::clone(&self.data_assets),
            script_profile: Rc::clone(&self.script_profile),
            pure_view: Rc::new(std::cell::Cell::new(0)),
            errors: Rc::clone(&self.errors),
        }
    }
}

#[derive(Debug, Clone)]
struct DeterministicRng {
    state: u64,
}

impl DeterministicRng {
    fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E3779B97F4A7C15);
        let mut value = self.state;
        value = (value ^ (value >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94D049BB133111EB);
        value ^ (value >> 31)
    }

    fn next_float(&mut self) -> f64 {
        const SCALE: f64 = 1.0 / ((1u64 << 53) as f64);
        (self.next_u64() >> 11) as f64 * SCALE
    }

    fn next_int(&mut self, min: i64, max: i64) -> Result<i64, String> {
        if min > max {
            return Err(format!(
                "random.nextInt min ({min}) must not exceed max ({max})."
            ));
        }
        let range = (max as i128 - min as i128 + 1) as u128;
        let domain = 1u128 << 64;
        let limit = domain - (domain % range);
        loop {
            let sample = self.next_u64() as u128;
            if sample < limit {
                let value = (sample % range) as i128 + min as i128;
                return Ok(value as i64);
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg(feature = "dev-tools")]
struct ScriptStamp {
    modified: SystemTime,
    size: u64,
    /// Path, modification time and size of every module beside the entry.
    modules: Vec<(PathBuf, Option<SystemTime>, u64)>,
}

/// One loaded script generation: the VM, the Engine API bound in it, and the
/// entry points the runtime calls. Field order does not matter for teardown:
/// mlua values hold a weak handle to their VM, so a value dropped after its VM
/// releases nothing (vendor/mlua/src/types/value_ref.rs).
struct Script {
    lua: Lua,
    api: Table,
    update_fn: Function,
    /// Game.saveState and Game.loadState, when the game defines them.
    state_hooks: Option<(Function, Function)>,
}

pub struct EngineRuntime {
    /// The state the host and the Luau API share.
    cells: ApiState,
    config: ProjectConfig,
    paths: ProjectPaths,
    systems: SystemSettings,
    script: Script,
    #[cfg(feature = "dev-tools")]
    generation: u64,
    #[cfg(feature = "dev-tools")]
    last_seen_script_stamp: Option<ScriptStamp>,
    script_source: Option<String>,
    /// Host-provided modules; a file-backed project reads them beside the entry.
    script_modules: Option<ScriptModules>,
    /// Precompiled entry chunk, consumed by the first load.
    script_bytecode: Option<Vec<u8>>,
    performance: PerformanceCollector,
    performance_counts: FrameCounts,
    startup: crate::performance::StartupCost,
    /// Whether to time the observation a host would receive. Off by default:
    /// only a profiling run should pay for a cost it is measuring.
    measure_serialization: bool,
    #[cfg(feature = "dev-tools")]
    loaded_script_digest: String,
}

impl EngineRuntime {
    /// UI-only work: no Game.update, input consumption or world-frame advance.
    /// renderItem is a pure view callback, never a gameplay callback.
    pub fn ui_request(&mut self, request: serde_json::Value) -> Result<(), String> {
        if !self.systems.is_enabled("ui") { return Err("UI_SYSTEM_DISABLED".into()); }
        let ui = self.script.api.get::<Table>("ui").map_err(|e| e.to_string())?;
        let render = ui.get::<Function>("_materialize").map_err(|e| e.to_string())?;
        let request = bindings::value::json_to_lua(&self.script.lua, request).map_err(|e| e.to_string())?;
        #[cfg(feature = "dev-tools")]
        let _watch = script_watchdog::watch(&self.script.lua, "A UI view callback", script_watchdog::limit(&self.config));
        render.call::<bool>(request).map_err(|e| e.to_string())?;
        Ok(())
    }

    /// The policy in force; strict unless the host's load payload chose one.
    pub fn error_policy(&self) -> crate::ErrorPolicy {
        self.cells.errors.borrow().policy
    }

    /// Change how later ticks and publishes answer recoverable errors.
    /// Counts already recovered stay, but the consecutive run starts over.
    pub fn set_error_policy(&mut self, policy: crate::ErrorPolicy) -> Result<(), Box<Diagnostic>> {
        policy.validate().map_err(|e| Box::new(Diagnostic::error("ERROR_POLICY_INVALID", "Invalid error policy", e)))?;
        let mut errors = self.cells.errors.borrow_mut();
        errors.policy = policy;
        errors.recovered.consecutive_script_errors = 0;
        Ok(())
    }

    /// What a lenient policy has recovered from; None until the first recovery.
    pub fn recovered_errors(&self) -> Option<crate::RecoveredErrors> {
        self.cells.errors.borrow().report()
    }

    /// The image groups the game wants held, outside World. `groups` is
    /// present only when they changed since revision `after`.
    pub fn image_group_plan_since(&self, after: Option<u64>) -> crate::ImageGroupPlanUpdate {
        self.cells.image_groups.borrow().plan_since(after)
    }

    /// Changes only when the game records an `api.profile.mark`, so a host can
    /// poll it every frame and read the marks themselves only then.
    pub fn profile_marks_revision(&self) -> u64 {
        self.cells.script_profile.borrow().marks_revision()
    }

    /// The game's `api.profile.mark` milestones after sequence `after` (0 for all),
    /// with their world frames. Outside World: never part of a snapshot or digest.
    pub fn profile_marks_since(&self, after: u64) -> crate::ProfileMarksUpdate {
        self.cells.script_profile.borrow().marks_since(after)
    }

    /// Bytes the main Luau VM holds right now, garbage not yet collected
    /// included. Reading it never collects, so a host may read it every frame.
    pub fn luau_heap_bytes(&self) -> usize {
        self.script.lua.used_memory()
    }

    /// Name this project reports itself as.
    pub fn project_name(&self) -> &str {
        &self.config.name
    }

    /// The screen the project declares it is designed for, if it does.
    pub fn display(&self) -> Option<crate::DisplayConfig> {
        self.config.display
    }

    /// Return only the semantic observations used by host-side agents.
    ///
    /// Unlike `observe`, this avoids cloning the complete world snapshot
    /// (entities, particles, UI, and jobs) for frequent polling requests.
    pub fn semantic_observations(&self) -> BTreeMap<String, serde_json::Value> {
        self.cells.observations.borrow().to_owned_map()
    }

    /// Current simulation frame without constructing a world snapshot.
    pub fn current_frame(&self) -> u64 {
        self.cells.world.borrow().frame
    }



    #[cfg(feature = "dev-tools")]
    pub(crate) fn developer_generation(&self) -> u64 {
        self.generation
    }

    #[cfg(feature = "dev-tools")]
    pub(crate) fn developer_script_digest(&self) -> &str {
        &self.loaded_script_digest
    }

    #[cfg(feature = "dev-tools")]
    pub(crate) fn take_developer_trace(&mut self) -> Vec<serde_json::Value> {
        std::mem::take(&mut *self.cells.trace.borrow_mut())
            .into_iter()
            .map(|event| serde_json::to_value(event).expect("trace serializes"))
            .collect()
    }

    /// Validate an entire developer batch on candidate Rust state, then publish once.
    /// No Lua callback runs here. The caller serializes this between simulation ticks.
    #[cfg(feature = "dev-tools")]
    pub(crate) fn enact_developer(
        &mut self,
        operations: &[crate::developer::EnactOperation],
        dry_run: bool,
    ) -> Result<(WorldSnapshot, Vec<serde_json::Value>), Box<Diagnostic>> {
        let mut world = self.cells.world.borrow().clone();
        let mut ui = self.cells.ui.borrow().clone();
        let results =
            crate::developer::apply_operations(&mut world, &mut ui, &self.systems, operations)?;
        world.follow_audio_entities();
        let mut snapshot = world.snapshot();
        snapshot.observations = self.cells.observations.borrow().clone();
        snapshot.ui = ui.clone();
        if !dry_run {
            *self.cells.world.borrow_mut() = world;
            *self.cells.ui.borrow_mut() = ui;
        }
        Ok((snapshot, results))
    }
}

/// Whether a lenient policy may skip the rest of a failed update and run the
/// next one. Running out of memory and the developer time limit never are.
fn recoverable_update_error(error: &mlua::Error, diagnostic: &Diagnostic) -> bool {
    fn out_of_memory(error: &mlua::Error) -> bool {
        match error {
            mlua::Error::MemoryError(_) => true,
            mlua::Error::CallbackError { cause, .. } => out_of_memory(cause),
            _ => false,
        }
    }
    diagnostic.code == "LUAU_RUNTIME_ERROR" && !out_of_memory(error)
}

/// Only promote a location explicitly reported for this exact loaded chunk.
/// Unknown/truncated chunk names remain unknown rather than guessing a line.
fn reported_chunk_line(script_file: &str, message: &str) -> Option<u32> {
    [format!("[string \"{script_file}\"]:"), format!("{script_file}:")]
        .iter().find_map(|prefix| {
            let offset = message.find(prefix)? + prefix.len();
            let suffix = &message[offset..];
            let digits = suffix.split_once(':')?.0;
            if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) { return None; }
            digits.parse::<u32>().ok().filter(|n| *n > 0)
        })
}

fn script_diagnostic(paths: &ProjectPaths, message: String) -> Diagnostic {
    let reported_line = reported_chunk_line(&paths.entry_script.display().to_string(), &message);
    let mut diagnostic = Diagnostic::error(
        "LUAU_RUNTIME_ERROR",
        "Luau script could not be loaded or executed",
        message.clone(),
    );
    diagnostic.facts = serde_json::json!({
        "script": paths.entry_script.display().to_string(),
        "runtime": "Luau",
        "message": message,
    });
    diagnostic.source = Some(SourceLocation {
        file: paths.entry_script.display().to_string(),
        line: reported_line,
        column: None,
    });
    diagnostic.likely_causes = vec![
        "The entry script syntax or Engine API calls do not satisfy the current contract"
            .to_string(),
        "The script uses a missing Entity or field at runtime".to_string(),
    ];
    diagnostic.suggested_actions = vec![
        ActionSuggestion {
            action: "check_script".to_string(),
            description: "Check the entry script contract first.".to_string(),
            command: Some("game check --json".to_string()),
        },
        ActionSuggestion {
            action: "inspect_project".to_string(),
            description: "Confirm the scene and Entity ids.".to_string(),
            command: Some("game project inspect --json".to_string()),
        },
    ];
    if let Some((_, detail)) = message.split_once("API_UNKNOWN_MEMBER: ") {
        let detail = detail.lines().next().unwrap_or(detail);
        if let Some((name, _)) = detail.split_once(" does not exist.") {
            diagnostic.summary = format!("{name} does not exist");
        }
        diagnostic.likely_causes = vec!["The API name was guessed, or comes from another engine".to_string()];
        if let Some((_, command)) = detail.split_once("Find the right API with: ") {
            diagnostic.suggested_actions = vec![ActionSuggestion {
                action: "search_api".to_string(),
                description: "Find the API that does this, then use its exact name.".to_string(),
                command: Some(command.to_string()),
            }];
        }
    }
    #[cfg(feature = "dev-tools")]
    script_watchdog::describe(&message, &mut diagnostic);
    diagnostic
}

fn hex_digest(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn hex(digest: &[u8]) -> String {
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Run one loading phase and record how long it took.
fn timed_startup<T>(startup: &mut crate::performance::StartupCost, phase: StartupPhase, work: impl FnOnce() -> T) -> T {
    let (value, elapsed) = timed(work);
    startup.set(phase, elapsed);
    value
}

#[cfg(all(test, feature = "dev-tools"))]
mod tests {
    use std::{collections::BTreeMap, fs};

    use tempfile::tempdir;

    use super::{DeterministicRng, EngineRuntime, hex_digest, observation_digest};
    use crate::{
        project::InputFrame,
        ui::UiTree,
        world::{SceneFile, Vec2},
    };

    fn write_project(dir: &std::path::Path, script: &str) {
        fs::create_dir_all(dir.join("scripts")).unwrap();
        fs::create_dir_all(dir.join("scenes")).unwrap();
        fs::write(
            dir.join("project.unone.json"),
            r#"{
            "name": "ReloadTest",
            "entry_script": "scripts/main.luau",
            "main_scene": "scenes/main.scene.json"
        }"#,
        )
        .unwrap();
        fs::write(
            dir.join("scenes/main.scene.json"),
            r#"{
            "entities": [{
                "id": "player",
                "name": "Player",
                "transform": {"x": 0.0, "y": 0.0}
            }]
        }"#,
        )
        .unwrap();
        fs::write(dir.join("scripts/main.luau"), script).unwrap();
    }

    const SCRIPT: &str = r#"--!strict
type Vec2 = { x: number, y: number }
type EntityApi = { getPosition: (id: string) -> Vec2, setPosition: (id: string, position: Vec2) -> () }
type InputApi = { isDown: (action: string) -> boolean }
type EngineApi = { entity: EntityApi, input: InputApi, log: (message: string) -> () }
local Game = {}
local speed: number = 4
function Game.start(api: EngineApi) end
function Game.update(api: EngineApi, dt: number)
    local p = api.entity.getPosition("player")
    if api.input.isDown("Right") then p.x += speed * dt end
    api.entity.setPosition("player", p)
end
return Game
"#;

    const PHYSICS_SCRIPT: &str = r#"--!strict
local Game = {}
function Game.start(_api) end
function Game.update(api, _dt)
    api.physics.applyImpulse("player", {x = 1.0, y = 0.0})
end
return Game
"#;

    fn write_project_with_systems(dir: &std::path::Path, script: &str, systems: &str) {
        fs::create_dir_all(dir.join("scripts")).unwrap();
        fs::create_dir_all(dir.join("scenes")).unwrap();
        fs::write(
            dir.join("project.unone.json"),
            format!(
                r#"{{
                "name": "SystemsTest",
                "entry_script": "scripts/main.luau",
                "main_scene": "scenes/main.scene.json",
                "systems": {systems}
            }}"#
            ),
        )
        .unwrap();
        fs::write(
            dir.join("scenes/main.scene.json"),
            r#"{
            "entities": [{
                "id": "player",
                "name": "Player",
                "transform": {"x": 0.0, "y": 10.0},
                "rigidbody": {"body_type": "dynamic"}
            }]
        }"#,
        )
        .unwrap();
        fs::write(dir.join("scripts/main.luau"), script).unwrap();
    }

    const IDLE_SCRIPT: &str = r#"--!strict
local Game = {}
function Game.start(_api) end
function Game.update(_api, _dt) end
return Game
"#;

    #[test]
    fn a_disabled_system_stops_stepping_and_says_so_when_called() {
        let dir = tempdir().unwrap();
        write_project_with_systems(dir.path(), PHYSICS_SCRIPT, r#"{"physics2d": false}"#);
        let error = EngineRuntime::load(dir.path()).unwrap().tick().unwrap_err();
        assert!(
            error.explanation.contains("SYSTEM_DISABLED"),
            "{}",
            error.explanation
        );
        assert!(
            error.explanation.contains("physics2d"),
            "{}",
            error.explanation
        );

        write_project_with_systems(dir.path(), IDLE_SCRIPT, r#"{"physics2d": false}"#);
        let mut disabled = EngineRuntime::load(dir.path()).unwrap();
        disabled.run(30, 42);
        let held = disabled.observe().entities["player"].transform.y;
        assert!((held - 10.0).abs() < 1e-9, "physics still advanced: {held}");

        write_project_with_systems(dir.path(), IDLE_SCRIPT, "{}");
        let mut enabled = EngineRuntime::load(dir.path()).unwrap();
        enabled.run(30, 42);
        let fallen = enabled.observe().entities["player"].transform.y;
        assert!(fallen < 10.0, "physics did not advance: {fallen}");
    }

    const PRESENTATION_SCRIPT: &str = r#"--!strict
local Game = {}
local handle: string? = nil
function Game.start(_api) end
function Game.update(api, _dt)
    api.animation.play("player", "spin", {asset = "spine://reel", loop = false, speed = 2.0})
    if handle == nil then
        handle = api.effect.spawn("effekseer://win", {x = 1.0, y = 2.0, scale = 1.5})
    end
end
return Game
"#;

    #[test]
    fn animation_and_effect_state_reach_the_snapshot_for_a_host_to_play() {
        let dir = tempdir().unwrap();
        write_project_with_systems(
            dir.path(),
            PRESENTATION_SCRIPT,
            r#"{"spine": true, "effekseer": true}"#,
        );
        let mut runtime = EngineRuntime::load(dir.path()).unwrap();
        runtime.run(3, 42);
        let snapshot = runtime.observe();

        let animation = snapshot.entities["player"].animation.as_ref().unwrap();
        assert_eq!(animation.asset, "spine://reel");
        assert_eq!(animation.animation, "spin");
        assert!(!animation.looping);
        assert!((animation.speed - 2.0).abs() < f64::EPSILON);
        // Replaying the same clip must not restart it every frame.
        assert_eq!(animation.started_frame, 0);

        assert_eq!(snapshot.effects.len(), 1);
        let effect = &snapshot.effects[0];
        assert_eq!(effect.handle, "effect-1");
        assert_eq!(effect.asset, "effekseer://win");
        assert!((effect.position.x - 1.0).abs() < f64::EPSILON);
        assert!((effect.scale - 1.5).abs() < f64::EPSILON);
    }

    #[test]
    fn presentation_systems_are_off_until_a_game_declares_them() {
        let dir = tempdir().unwrap();
        write_project_with_systems(dir.path(), PRESENTATION_SCRIPT, "{}");
        let error = EngineRuntime::load(dir.path()).unwrap().tick().unwrap_err();
        assert!(
            error.explanation.contains("SYSTEM_DISABLED"),
            "{}",
            error.explanation
        );
        assert!(error.explanation.contains("spine"), "{}", error.explanation);
    }

    const SAVE_SCRIPT: &str = r#"--!strict
local Game = {}
local restored: any = nil
function Game.start(api)
    restored = api.save.get()
    api.observation.set("restored_in_start", restored)
end
function Game.update(api, _dt)
    api.observation.set("restored_in_start", restored)
end
return Game
"#;

    const ANCHOR_SCRIPT: &str = r#"--!strict
local Game = {}
local function publish(api)
    api.ui.setRoot({
        kind = "screen", id = "s", node = "s",
        children = {
            { kind = "button", id = "spin", text = "Spin", action = "Spin",
              anchor = "bottom_right", offset = { x = 4, y = 4 },
              size = { width = 30, height = 10 } },
        },
    })
end
function Game.start(api) publish(api) end
function Game.update(api, _dt) publish(api) end
return Game
"#;

    #[test]
    fn virtual_ui_materializes_without_a_game_tick_and_rejects_stale_work() {
        let source = r#"
local Game={}
local items={}
for i=1,10000 do items[i]={id='key_'..i,name='Item '..i} end
function Game.start(api)
 local list=api.ui.virtualList({id='list',viewport={left=10,top=10,width=80,height=70},
  items=items,key='id',rowHeight=4,gapY=.5,
  renderItem=function(item,index,key)
   return {{kind='button',id='row_'..key,text=item.name,action='Inspect_'..key,
    rect={x=0,y=0,width=80,height=4}}}
  end})
 api.ui.setRoot({kind='screen',id='s',node='list',children={list}})
end
function Game.update(api,dt)
 api.observation.set('sample',api.random.nextFloat())
end
return Game
"#;
        let dir = tempdir().unwrap();
        write_project_with_systems(dir.path(), source, r#"{"ui":true,"random":true}"#);
        let mut runtime = EngineRuntime::load(dir.path()).unwrap();
        let mut baseline = EngineRuntime::load(dir.path()).unwrap();
        let before = runtime.observe();
        let json = serde_json::to_value(before.ui.as_ref().unwrap()).unwrap();
        let node = &json["children"][0];
        assert_eq!(node["rect"]["y"].as_f64(), Some(20.0));
        assert_eq!(node["scroll"]["virtual_items"]["keys"].as_array().unwrap().len(), 10000);
        assert!(node["children"].as_array().unwrap().len() < 20);
        let revision = node["scroll"]["virtual_items"]["revision"].clone();
        runtime.ui_request(serde_json::json!({"id":"list","revision":revision,"first":9982,"last":10000})).unwrap();
        let after = runtime.observe();
        assert_eq!(after.frame, before.frame);
        assert_eq!(after.observations, before.observations);
        let ui = serde_json::to_value(after.ui.as_ref().unwrap()).unwrap();
        assert_eq!(ui["children"][0]["children"][0]["children"][0]["id"], "row_key_9982");
        runtime.ui_request(serde_json::json!({"id":"list","revision":0,"first":1,"last":20})).unwrap();
        assert_eq!(runtime.observe().ui, after.ui);
        assert!(runtime.ui_request(serde_json::json!({"id":"list","revision":revision,"first":1,"last":10000})).unwrap_err().contains("UI_VIRTUAL_RANGE"));
        assert_eq!(runtime.observe().ui, after.ui);
        assert_eq!(runtime.tick().unwrap().observations["sample"], baseline.tick().unwrap().observations["sample"]);
    }

    #[test]
    fn scroll_helpers_cover_empty_data_nested_views_and_fail_loudly() {
        let source = r#"
local Game={}
function Game.start(api)
 local function empty() return {{kind='text',id='never',text='',rect={x=0,y=0,width=1,height=1}}} end
 local list=api.ui.virtualList({id='empty',viewport={left=0,top=0,width=10,height=10},items={},key='id',rowHeight=4,renderItem=empty,inertia=true,deceleration=12})
 local nested=api.ui.scrollView({id='nested',viewport={left=2,top=110,width=10,height=10},content={}})
 local outer=api.ui.scrollView({id='outer',viewport={left=10,top=10,width=80,height=70},content={nested,list}})
 api.ui.setRoot({kind='screen',id='s',node='empty',children={outer}})
 assert(not pcall(function()api.ui.scrollView({id='bad',viewport={x=0,y=0,width=10,height=10}})end))
 assert(not pcall(function()api.ui.scrollView({id='bad',viewport={left=0,top=0,width=10,height=10},contentHeight=10})end))
 assert(not pcall(function()api.ui.scrollView({id='bad',viewport={left=0,top=0,width=10,height=10},inertia='yes'})end))
 for _,bad in ipairs({0,-1,101,math.huge,0/0,'8'}) do
  assert(not pcall(function()api.ui.scrollView({id='bad',viewport={left=0,top=0,width=10,height=10},deceleration=bad})end))
 end
 assert(not pcall(function()api.ui.virtualGrid({id='bad',viewport={left=0,top=0,width=10,height=10},items={},key='id',columns=2,columnWidth=10,rowHeight=4,renderItem=empty})end))
 assert(not pcall(function()api.ui.virtualList({id='bad',viewport={left=0,top=0,width=10,height=10},items={{id='x'},{id='x'}},key='id',rowHeight=4,renderItem=empty})end))
end
function Game.update(api,dt)end
return Game
"#;
        let dir = tempdir().unwrap();
        write_project_with_systems(dir.path(), source, r#"{"ui":true}"#);
        let ui = EngineRuntime::load(dir.path()).unwrap().observe().ui.unwrap();
        let json = serde_json::to_value(ui).unwrap();
        assert_eq!(json["children"][0]["children"][0]["rect"]["y"].as_f64(), Some(110.0));
        assert_eq!(json["children"][0]["children"][1]["scroll"]["virtual_items"]["keys"], serde_json::json!([]));
        assert_eq!(json["children"][0]["scroll"]["inertia"], false);
        assert_eq!(json["children"][0]["scroll"]["deceleration"], 8.0);
        assert_eq!(json["children"][0]["children"][1]["scroll"]["inertia"], true);
        assert_eq!(json["children"][0]["children"][1]["scroll"]["deceleration"], 12.0);
    }

    const NESTED_COMPONENT_UI_SCRIPT: &str = r#"
local Game = {}
function Game.start(api)
    local child = { kind = "text", id = "leaf", text = "Leaf", rect = { x = 1, y = 1, width = 10, height = 5 } }
    for index = 16, 1, -1 do
        child = { kind = "component", id = "layer" .. index, component = "ui.layer", rect = { x = 0, y = 0, width = 100, height = 100 }, children = { child } }
    end
    api.ui.setRoot({ kind = "screen", id = "nested", node = "nested", children = { child } })
end
function Game.update(_api, _dt) end
return Game
"#;

    #[test]
    fn nested_component_ui_survives_the_luau_json_boundary() {
        let dir = tempdir().unwrap();
        write_project_with_systems(dir.path(), NESTED_COMPONENT_UI_SCRIPT, "{}");
        let ui = EngineRuntime::load(dir.path()).unwrap().observe().ui.unwrap();
        let mut leaves = Vec::new();
        ui.children[0].leaf_nodes(&mut leaves);
        assert_eq!(leaves.len(), 1);
        assert_eq!(leaves[0].id(), "leaf");

        let too_deep_dir = tempdir().unwrap();
        let too_deep_script = NESTED_COMPONENT_UI_SCRIPT.replace("index = 16, 1", "index = 17, 1");
        write_project_with_systems(too_deep_dir.path(), &too_deep_script, "{}");
        let error = match EngineRuntime::load(too_deep_dir.path()) {
            Ok(_) => panic!("17 component wrappers should be rejected by Core"),
            Err(error) => error,
        };
        assert!(error.explanation.contains("maximum component nesting depth"), "{}", error.explanation);
    }

    #[test]
    fn the_host_viewport_shape_decides_where_an_anchored_node_lands() {
        let dir = tempdir().unwrap();
        write_project_with_systems(dir.path(), ANCHOR_SCRIPT, "{}");

        let wide = EngineRuntime::load(dir.path())
            .unwrap()
            .observe()
            .ui
            .unwrap();
        let mut narrow_runtime = EngineRuntime::load(dir.path()).unwrap();
        narrow_runtime.set_viewport_aspect(9.0 / 16.0).unwrap();
        narrow_runtime.run(1, 42);
        let narrow = narrow_runtime.observe().ui.unwrap();

        let rect_of = |tree: &crate::ui::UiTree| *tree.children[0].rect();
        let wide_rect = rect_of(&wide);
        let narrow_rect = rect_of(&narrow);
        assert!(
            narrow_rect.width > wide_rect.width,
            "a narrow screen needs more design width: {wide_rect:?} vs {narrow_rect:?}"
        );
        assert!((wide_rect.y - narrow_rect.y).abs() < 1e-9);

        assert_eq!(
            EngineRuntime::load(dir.path())
                .unwrap()
                .set_viewport_aspect(0.0)
                .unwrap_err()
                .code,
            "VIEWPORT_ASPECT_INVALID"
        );
    }

    #[test]
    fn a_restored_save_is_visible_inside_game_start() {
        let dir = tempdir().unwrap();
        write_project_with_systems(dir.path(), SAVE_SCRIPT, "{}");
        let payload = serde_json::json!({"version": 1, "credits": 9});
        let mut runtime =
            EngineRuntime::load_with_seed_and_save(dir.path(), 42, Some(payload.clone())).unwrap();
        assert_eq!(
            runtime.observe().observations.get("restored_in_start"),
            Some(&payload),
            "Game.start could not see the restored save"
        );
        runtime.run(1, 42);
        assert_eq!(
            runtime.observe().observations.get("restored_in_start"),
            Some(&payload)
        );
    }

    #[test]
    fn an_unknown_system_switch_fails_the_project_load() {
        let dir = tempdir().unwrap();
        write_project_with_systems(dir.path(), IDLE_SCRIPT, r#"{"physics4d": false}"#);
        let error = match EngineRuntime::load(dir.path()) {
            Ok(_) => panic!("unknown system id was accepted"),
            Err(error) => error,
        };
        assert_eq!(error.code, "SYSTEM_UNKNOWN");
    }

    #[test]
    fn same_seed_and_input_produce_same_observation_digest() {
        let dir = tempdir().unwrap();
        write_project(dir.path(), SCRIPT);
        let mut left = EngineRuntime::load(dir.path()).unwrap();
        let mut right = EngineRuntime::load(dir.path()).unwrap();
        left.set_input("Right", true);
        right.set_input("Right", true);
        let left_report = left.run(60, 42).value.unwrap();
        let right_report = right.run(60, 42).value.unwrap();
        assert_eq!(
            left_report.observation_digest,
            right_report.observation_digest
        );
    }

    #[test]
    fn observation_digest_matches_snapshot_bytes_and_does_not_mutate_snapshot() {
        let runtime =
            EngineRuntime::load_source("DigestSmoke", "main.luau", IDLE_SCRIPT, None).unwrap();
        let snapshot = runtime.observe();
        let before = serde_json::to_vec(&snapshot).unwrap();

        let digest = observation_digest(&snapshot).unwrap();
        assert_eq!(digest, format!("sha256:{}", hex_digest(&before)));

        let after = serde_json::to_vec(&runtime.observe()).unwrap();
        assert_eq!(after, before, "digesting must be read-only");

        let mut changed = snapshot.clone();
        changed.frame += 1;
        assert_ne!(
            observation_digest(&changed).unwrap(),
            digest,
            "different snapshot state must produce a different digest"
        );
    }

    #[test]
    fn observation_digest_of_a_world_many_chunks_long_matches_its_bytes() {
        let script = "return {start=function(api) local many={} for i=1,20000 do many[i]=i*0.5 end \
            api.observation.set('many', many) api.observation.set('long', string.rep('x', 200000)) end, update=function() end}";
        let runtime = EngineRuntime::load_source("DigestChunks", "main.luau", script, None).unwrap();
        let snapshot = runtime.observe();
        let bytes = serde_json::to_vec(&snapshot).unwrap();
        assert!(bytes.len() > 4 * super::DIGEST_CHUNK_BYTES);
        assert_eq!(observation_digest(&snapshot).unwrap(), format!("sha256:{}", hex_digest(&bytes)));
    }

    #[test]
    fn two_d_script_api_updates_visual_transform_and_preserves_position_shape() {
        let scene = serde_json::from_value::<SceneFile>(serde_json::json!({
            "entities": [{
                "id": "player",
                "transform": {"x": 2.0, "y": 3.0},
                "sprite": {"asset": "asset://player"}
            }]
        }))
        .unwrap();
        let source = r#"
local Game = {}
function Game.start(api)
    local transform = api.entity.getTransform2D("player")
    transform.position.x += 1
    transform.rotation = 1.25
    transform.scale = { x = 2, y = 0.5 }
    api.entity.setTransform2D("player", transform)
end
function Game.update(_api, _dt) end
return Game
"#;

        let runtime =
            EngineRuntime::load_source("Transform2DSmoke", "main.luau", source, Some(scene))
                .unwrap();
        let snapshot = runtime.observe();
        let player = snapshot.entities.get("player").unwrap();

        assert_eq!(player.transform, Vec2 { x: 3.0, y: 3.0 });
        assert_eq!(player.rotation, 1.25);
        assert_eq!(player.scale, Vec2 { x: 2.0, y: 0.5 });
    }

    #[test]
    fn visual_transform_changes_snapshot_but_not_same_seed_physics() {
        let scene = |visual: bool| {
            let bird_rotation = if visual { 1.25 } else { 0.0 };
            let bird_scale = if visual {
                serde_json::json!({"x": 2.0, "y": 0.5})
            } else {
                serde_json::json!({"x": 1.0, "y": 1.0})
            };
            let pig_rotation = if visual { -0.75 } else { 0.0 };
            let pig_scale = if visual {
                serde_json::json!({"x": 0.75, "y": 1.75})
            } else {
                serde_json::json!({"x": 1.0, "y": 1.0})
            };
            serde_json::from_value::<SceneFile>(serde_json::json!({
                "physics": {"ground_y": 0.0},
                "entities": [
                    {
                        "id": "bird",
                        "transform": {"x": 0.0, "y": 3.0},
                        "rotation": bird_rotation,
                        "scale": bird_scale,
                        "sprite": {"asset": "asset://bird"},
                        "rigidbody": {"body_type": "dynamic", "velocity": {"x": 4.0, "y": 0.0}}
                    },
                    {
                        "id": "pig",
                        "transform": {"x": 0.8, "y": 3.0},
                        "rotation": pig_rotation,
                        "scale": pig_scale,
                        "sprite": {"asset": "asset://pig"},
                        "rigidbody": {"body_type": "dynamic"}
                    }
                ]
            }))
            .unwrap()
        };
        let mut baseline = EngineRuntime::load_source_with_seed(
            "TransformPhysicsBaseline",
            "main.luau",
            IDLE_SCRIPT,
            Some(scene(false)),
            1337,
        )
        .unwrap();
        let mut visual_only = EngineRuntime::load_source_with_seed(
            "TransformPhysicsVisualOnly",
            "main.luau",
            IDLE_SCRIPT,
            Some(scene(true)),
            1337,
        )
        .unwrap();
        let input_sequence = vec![InputFrame::default(); 120];

        let baseline_report = baseline
            .run_with_input_sequence(120, 1337, &input_sequence)
            .value
            .unwrap();
        let visual_report = visual_only
            .run_with_input_sequence(120, 1337, &input_sequence)
            .value
            .unwrap();

        for id in ["bird", "pig"] {
            let expected = &baseline_report.world.entities[id];
            let actual = &visual_report.world.entities[id];
            assert_eq!(actual.transform, expected.transform, "position for {id}");
            assert_eq!(
                actual.rigidbody.as_ref().unwrap().velocity,
                expected.rigidbody.as_ref().unwrap().velocity,
                "velocity for {id}"
            );
        }
        assert_eq!(visual_report.world.contacts, baseline_report.world.contacts);
        assert_eq!(
            visual_report.world.ground_contacts,
            baseline_report.world.ground_contacts
        );
        assert_ne!(
            visual_report.world.entities["bird"].rotation,
            baseline_report.world.entities["bird"].rotation
        );
        assert_ne!(
            visual_report.world.entities["bird"].scale,
            baseline_report.world.entities["bird"].scale
        );
        assert_ne!(
            visual_report.observation_digest, baseline_report.observation_digest,
            "full snapshot digest includes visual state, not a physics verdict"
        );
    }

    #[test]
    fn failed_reload_keeps_previous_script_running() {
        let dir = tempdir().unwrap();
        write_project(dir.path(), SCRIPT);
        let mut runtime = EngineRuntime::load(dir.path()).unwrap();
        runtime.set_input("Right", true);
        runtime.run(30, 42);
        fs::write(dir.path().join("scripts/main.luau"), "return broken syntax").unwrap();
        assert!(runtime.reload().is_err());
        let report = runtime.run(30, 42).value.unwrap();
        let x = report.world.entities.get("player").unwrap().transform.x;
        assert!((x - 4.0).abs() < 0.000_001);
    }

    #[test]
    fn failed_on_reload_rolls_back_all_owned_state_and_randomness() {
        const OLD: &str = r#"--!strict
local Game = {}
function Game.start(api)
    api.observation.set("mode", "old")
    api.ui.setRoot({
        kind = "screen", id = "root", node = "root",
        children = {
            [1] = { kind = "text", id = "label", text = "old",
                    rect = { x = 0, y = 0, width = 10, height = 10 } },
        },
    })
end
function Game.update(api, _dt)
    api.observation.set("random", api.random.nextFloat())
end
return Game
"#;
        const BROKEN: &str = r#"--!strict
local Game = {}
function Game.start(_api) end
function Game.onReload(api)
    api.entity.spawn("candidate")
    api.save.set({ value = "changed" })
    api.observation.set("mode", "changed")
    api.ui.setRoot({
        kind = "screen", id = "root", node = "root",
        children = {
            [1] = { kind = "text", id = "label", text = "changed",
                    rect = { x = 0, y = 0, width = 10, height = 10 } },
        },
    })
    api.random.nextFloat()
    error("candidate reload failed")
end
function Game.update(_api, _dt) end
return Game
"#;

        let mut runtime =
            EngineRuntime::load_source_with_seed("Reload", "main.luau", OLD, None, 7).unwrap();
        let mut control =
            EngineRuntime::load_source_with_seed("Reload", "main.luau", OLD, None, 7).unwrap();
        let save = serde_json::json!({"value": "before"});
        runtime.set_save_payload(Some(save.clone()));
        control.set_save_payload(Some(save));

        let error = runtime.reload_source(BROKEN).unwrap_err();
        assert!(
            error.explanation.contains("candidate reload failed"),
            "{error:?}"
        );
        assert_eq!(
            serde_json::to_value(runtime.observe().entities).unwrap(),
            serde_json::to_value(control.observe().entities).unwrap()
        );
        assert_eq!(
            runtime.observe().observations,
            control.observe().observations
        );
        assert_eq!(runtime.observe().ui, control.observe().ui);
        assert_eq!(runtime.save_payload(), control.save_payload());

        let actual = runtime.run(1, 7).value.unwrap();
        let expected = control.run(1, 7).value.unwrap();
        assert_eq!(
            serde_json::to_value(actual.world).unwrap(),
            serde_json::to_value(expected.world).unwrap()
        );
        assert_eq!(actual.observation_digest, expected.observation_digest);
        assert_eq!(actual.save_payload, expected.save_payload);
    }

    #[test]
    fn reload_if_changed_swaps_script_and_preserves_world_state() {
        let dir = tempdir().unwrap();
        write_project(dir.path(), SCRIPT);
        let mut runtime = EngineRuntime::load(dir.path()).unwrap();
        runtime.set_input("Right", true);
        runtime.run(30, 42);

        let faster_script = SCRIPT.replace("speed: number = 4", "speed: number = 12");
        fs::write(dir.path().join("scripts/main.luau"), faster_script).unwrap();
        assert!(runtime.reload_if_changed().unwrap());

        let report = runtime.run(30, 42).value.unwrap();
        let x = report.world.entities.get("player").unwrap().transform.x;
        assert!((x - 8.0).abs() < 0.000_001);
    }

    #[test]
    fn input_sequence_is_relative_to_run_and_clears_missing_frames() {
        let dir = tempdir().unwrap();
        write_project(dir.path(), SCRIPT);
        let mut runtime = EngineRuntime::load(dir.path()).unwrap();
        let mut actions = BTreeMap::new();
        actions.insert("Right".to_string(), true);
        let active = InputFrame {
            actions,
            pointer: None,
            ..InputFrame::default()
        };
        let sequence = vec![active; 30]
            .into_iter()
            .chain((0..30).map(|_| InputFrame::default()))
            .collect::<Vec<_>>();

        let report = runtime
            .run_with_input_sequence(60, 42, &sequence)
            .value
            .unwrap();
        let x = report.world.entities.get("player").unwrap().transform.x;
        assert!((x - 2.0).abs() < 0.000_001);
    }

    #[test]
    fn only_an_ordinary_luau_error_is_recoverable() {
        let paths = crate::ProjectPaths { root: "<memory>".into(), config: "<memory>/project.unone.json".into(),
            entry_script: "main.luau".into(), main_scene: None, test_files: Vec::new(), bundle_manifest: None, asset_manifest: None };
        let ordinary = mlua::Error::RuntimeError("main.luau:3: attempt to index nil".into());
        assert!(super::recoverable_update_error(&ordinary, &super::script_diagnostic(&paths, ordinary.to_string())));
        let memory = mlua::Error::MemoryError("not enough memory".into());
        assert!(!super::recoverable_update_error(&memory, &super::script_diagnostic(&paths, memory.to_string())));
        // mlua's CallbackError holds its cause in an Arc, whatever the error's thread safety.
        #[allow(clippy::arc_with_non_send_sync)]
        let wrapped = mlua::Error::CallbackError { traceback: String::new(), cause: std::sync::Arc::new(memory) };
        assert!(!super::recoverable_update_error(&wrapped, &super::script_diagnostic(&paths, wrapped.to_string())));
        let mut limit = super::script_diagnostic(&paths, ordinary.to_string());
        limit.code = "SCRIPT_TIME_LIMIT_EXCEEDED".into();
        assert!(!super::recoverable_update_error(&ordinary, &limit));
    }

    #[test]
    fn tick_with_input_is_the_shared_host_frame_boundary() {
        let dir = tempdir().unwrap();
        let script = r#"--!strict
type Vec2 = { x: number, y: number }
type EntityApi = { getPosition: (id: string) -> Vec2, setPosition: (id: string, position: Vec2) -> () }
type InputApi = { getPointerPosition: () -> Vec2, isPointerDown: () -> boolean }
type EngineApi = { entity: EntityApi, input: InputApi }
local Game = {}
function Game.start(_api: EngineApi) end
function Game.update(api: EngineApi, _dt: number)
    if api.input.isPointerDown() then
        api.entity.setPosition("player", api.input.getPointerPosition())
    end
end
return Game
"#;
        write_project(dir.path(), script);
        let mut runtime = EngineRuntime::load(dir.path()).unwrap();
        let frame = InputFrame {
            actions: BTreeMap::new(),
            pointer: Some(crate::project::PointerInput {
                position: crate::world::Vec2 { x: 3.0, y: 4.0 },
                down: true,
                screen_position: None,
            }),
            ..InputFrame::default()
        };

        let snapshot = runtime.tick_with_input(&frame).unwrap();

        assert_eq!(
            snapshot.entities.get("player").unwrap().transform,
            crate::world::Vec2 { x: 3.0, y: 4.0 }
        );
    }

    #[test]
    fn memory_runtime_runs_without_project_files() {
        let source = r#"
local Game = {}
function Game.start(api)
    api.entity.spawn("player")
end
function Game.update(api, dt)
    local position = api.entity.getPosition("player")
    position.x += dt
    api.entity.setPosition("player", position)
end
return Game
"#;
        let mut runtime =
            EngineRuntime::load_source("WebSmoke", "main.luau", source, None).unwrap();
        let report = runtime.run(60, 42).value.unwrap();
        let x = report.world.entities.get("player").unwrap().transform.x;
        assert!((x - 1.0).abs() < 0.000_001);
    }

    #[test]
    fn three_d_script_api_updates_transform_and_camera_without_game_specific_rules() {
        let scene: SceneFile = serde_json::from_value(serde_json::json!({
            "camera3d": {
                "position": {"x": 0, "y": 2, "z": 6},
                "target": {"x": 0, "y": 0, "z": 0},
                "fov_degrees": 60
            },
            "entities": [{
                "id": "car",
                "transform3d": {
                    "position": {"x": 0, "y": 0, "z": 0},
                    "rotation": {"x": 0, "y": 0, "z": 0},
                    "scale": {"x": 1, "y": 1, "z": 2}
                },
                "mesh3d": {"asset": "mesh://car"}
            }]
        }))
        .unwrap();
        let source = r#"
local Game = {}
function Game.start(api)
    local transform = api.entity.getTransform3D("car")
    transform.position.z -= 3
    transform.rotation.y = 0.25
    api.entity.setTransform3D("car", transform)
    api.camera3d.setPosition({ x = 0, y = 3, z = 8 })
    api.camera3d.setTarget({ x = 0, y = 0, z = -3 })
end
function Game.update(_api, _dt) end
return Game
"#;

        let runtime =
            EngineRuntime::load_source("3DContract", "main.luau", source, Some(scene)).unwrap();
        let snapshot = runtime.observe();

        let car = snapshot.entities.get("car").unwrap();
        assert_eq!(car.transform3d.as_ref().unwrap().position.z, -3.0);
        assert_eq!(car.transform3d.as_ref().unwrap().rotation.y, 0.25);
        assert_eq!(snapshot.camera3d.as_ref().unwrap().target.z, -3.0);
    }

    #[test]
    fn unified_camera_api_switches_projection_without_a_second_camera_contract() {
        let source = r#"
local Game = {}
function Game.start(api)
    assert(api.camera.getProjection() == "orthographic")
    api.camera.setTransform({
        projection = "perspective",
        position = { x = 0, y = 3, z = 8 },
        target = { x = 0, y = 0, z = 0 },
        fovDegrees = 55,
    })
end
function Game.update(_api, _dt) end
return Game
"#;
        let runtime = EngineRuntime::load_source("UnifiedCamera", "main.luau", source, None)
            .unwrap();
        let snapshot = runtime.observe();
        let camera = snapshot.camera3d.expect("perspective projection is visible to legacy hosts");
        assert_eq!(camera.position.z, 8.0);
        assert_eq!(camera.fov_degrees, 55.0);
    }

    #[test]
    fn invalid_unified_camera_transform_does_not_switch_projection() {
        let source = r#"
local Game = {}
function Game.start(api)
    local ok = pcall(function()
        api.camera.setTransform({
            projection = "perspective",
            position = { x = 0, y = 3, z = 8 },
            fovDegrees = 55,
        })
    end)
    api.observation.set("camera_attempt", {
        ok = ok,
        projection = api.camera.getProjection(),
    })
end
function Game.update(_api, _dt) end
return Game
"#;
        let runtime = EngineRuntime::load_source("InvalidUnifiedCamera", "main.luau", source, None)
            .unwrap();
        let observation = runtime.observe().observations["camera_attempt"].clone();
        assert_eq!(observation["ok"], false);
        assert_eq!(observation["projection"], "orthographic");
    }

    #[test]
    fn observation_state_serializes_typed_view_model_for_ai() {
        let source = r#"
local Game = {}
function Game.start(api)
    api.observation.set("view_model", {
        screen = "dialogue",
        node = "intro",
        choices = { "kind", "brave" },
        enabled = true,
    })
end
function Game.update(_api, _dt) end
return Game
"#;
        let runtime =
            EngineRuntime::load_source("ObservationSmoke", "main.luau", source, None).unwrap();

        let snapshot = runtime.observe();

        assert_eq!(
            snapshot.observations.get("view_model"),
            Some(&serde_json::json!({
                "screen": "dialogue",
                "node": "intro",
                "choices": ["kind", "brave"],
                "enabled": true,
            }))
        );
    }

    #[test]
    fn observation_rejects_non_serializable_values_with_runtime_diagnostic() {
        let source = r#"
local Game = {}
function Game.start(_api) end
function Game.update(api, _dt)
    api.observation.set("invalid", { callback = function() end })
end
return Game
"#;
        let mut runtime =
            EngineRuntime::load_source("ObservationError", "main.luau", source, None).unwrap();

        let result = runtime.run(1, 42);

        assert!(!result.ok);
        assert_eq!(result.diagnostics[0].code, "LUAU_RUNTIME_ERROR");
        assert!(
            result.diagnostics[0]
                .explanation
                .contains("not serializable")
        );
    }

    #[test]
    fn observation_preserves_wide_binary64_numbers_without_widening_save_inputs() {
        let source = r#"
local Game = {}
function Game.start(_api) end
function Game.update(api, _dt)
    api.observation.set("wide", {
        unsigned = 4294967295,
        safe = 9007199254740991,
        negative = -9007199254740991,
        binary64 = 1e20,
    })
    local saved, message = pcall(api.save.set, {value = 2147483648})
    assert(not saved and string.find(tostring(message), "portable"))
end
return Game
"#;
        let mut runtime =
            EngineRuntime::load_source("ObservationBinary64", "main.luau", source, None).unwrap();

        let result = runtime.run(1, 42);

        assert!(result.ok, "{:?}", result.diagnostics);
        let values = &runtime.observe().observations["wide"];
        assert_eq!(values["unsigned"].as_f64(), Some(4_294_967_295.0));
        assert_eq!(values["safe"].as_f64(), Some(9_007_199_254_740_991.0));
        assert_eq!(values["negative"].as_f64(), Some(-9_007_199_254_740_991.0));
        assert_eq!(values["binary64"].as_f64(), Some(1e20));
    }

    #[test]
    fn ui_set_root_validates_and_exposes_host_render_contract() {
        let source = r#"
local Game = {}
function Game.start(api)
    api.ui.setRoot({
        kind = "screen",
        id = "dialogue",
        node = "intro",
        children = {
            { kind = "text", id = "speaker", rect = { x = 10, y = 70, width = 80, height = 10 }, text = "Mira" },
            { kind = "button", id = "choice", rect = { x = 10, y = 10, width = 35, height = 10 }, text = "Listen", action = "Continue" },
        },
    })
end
function Game.update(_api, _dt) end
return Game
"#;
        let runtime = EngineRuntime::load_source("UiSmoke", "main.luau", source, None).unwrap();

        assert_eq!(
            runtime.observe().ui,
            Some(std::sync::Arc::new(UiTree::from_json(serde_json::json!({
                "kind": "screen",
                "id": "dialogue",
                "node": "intro",
                "children": [
                    {"kind": "text", "id": "speaker", "rect": {"x": 10, "y": 70, "width": 80, "height": 10}, "text": "Mira"},
                    {"kind": "button", "id": "choice", "rect": {"x": 10, "y": 10, "width": 35, "height": 10}, "text": "Listen", "action": "Continue"}
                ]
            })).unwrap()))
        );
    }

    #[test]
    fn ui_set_root_rejects_unknown_nodes_with_runtime_diagnostic() {
        let source = r#"
local Game = {}
function Game.start(api)
    api.ui.setRoot({
        kind = "screen", id = "screen", node = "intro",
        children = {{ kind = "not_a_ui_kind", id = "volume", rect = { x = 0, y = 0, width = 1, height = 1 }, text = "" }},
    })
end
function Game.update(_api, _dt) end
return Game
"#;
        let error = match EngineRuntime::load_source("UiError", "main.luau", source, None) {
            Ok(_) => panic!("invalid UI root unexpectedly loaded"),
            Err(error) => error,
        };

        assert_eq!(error.code, "LUAU_RUNTIME_ERROR");
        assert!(error.explanation.contains("unsupported kind"));
    }

    #[test]
    fn save_payload_round_trips_between_host_and_luau() {
        let source = r#"
local Game = {}
function Game.start(_api) end
function Game.update(api, _dt)
    local loaded = api.save.get()
    if loaded ~= nil then
        api.observation.set("loaded_node", loaded.node)
    end
    if api.input.isDown("Save") then
        api.save.set({ version = 1, node = "kind" })
    end
end
return Game
"#;
        let mut runtime =
            EngineRuntime::load_source_with_seed("SaveSmoke", "main.luau", source, None, 42)
                .unwrap();
        runtime.set_save_payload(Some(serde_json::json!({
            "version": 1,
            "node": "brave",
        })));
        runtime.set_input("Save", true);

        let report = runtime.run(1, 42).value.unwrap();

        assert_eq!(
            report.world.observations.get("loaded_node"),
            Some(&serde_json::json!("brave"))
        );
        assert_eq!(
            report.save_payload,
            Some(serde_json::json!({
                "version": 1,
                "node": "kind",
            }))
        );
    }

    #[test]
    fn seed_controls_luau_random_sequence() {
        let source = r#"
local Game = {}
function Game.start(api)
    api.entity.spawn("player")
end
function Game.update(api, _dt)
    local position = api.entity.getPosition("player")
    position.x = api.random.nextFloat()
    api.entity.setPosition("player", position)
end
return Game
"#;
        let mut left =
            EngineRuntime::load_source_with_seed("RandomSmoke", "main.luau", source, None, 7)
                .unwrap();
        let mut right =
            EngineRuntime::load_source_with_seed("RandomSmoke", "main.luau", source, None, 7)
                .unwrap();
        let mut different =
            EngineRuntime::load_source_with_seed("RandomSmoke", "main.luau", source, None, 8)
                .unwrap();
        let left_digest = left.run(3, 7).value.unwrap().observation_digest;
        let right_digest = right.run(3, 7).value.unwrap().observation_digest;
        let different_digest = different.run(3, 8).value.unwrap().observation_digest;
        assert_eq!(left_digest, right_digest);
        assert_ne!(left_digest, different_digest);
    }

    fn write_audio_project(dir: &std::path::Path, script: &str, audio: &str) {
        fs::create_dir_all(dir.join("scripts")).unwrap();
        fs::write(
            dir.join("project.unone.json"),
            format!(
                r#"{{
                "name": "AudioTest",
                "entry_script": "scripts/main.luau",
                "audio": {audio}
            }}"#
            ),
        )
        .unwrap();
        fs::write(dir.join("scripts/main.luau"), script).unwrap();
    }

    /// A sound fired in `start` has no frame of its own to be observed on, so
    /// clearing events before the first observation would lose it silently.
    #[test]
    fn a_sound_fired_in_start_is_still_heard_on_the_first_frame() {
        let dir = tempdir().unwrap();
        write_audio_project(
            dir.path(),
            r#"--!strict
local Game = {}
function Game.start(api)
    api.audio.play("sfx://boot")
    api.audio.loop("music://lobby", {category = "bgm"})
end
function Game.update(_api, _dt) end
return Game
"#,
            r#"{"categories": {"bgm": {"exclusive": true, "fade_out_frames": 30}}}"#,
        );
        let mut runtime = EngineRuntime::load(dir.path()).unwrap();

        let first = runtime.tick().unwrap();
        assert_eq!(first.audio_events.len(), 2, "{:?}", first.audio_events);
        assert_eq!(first.audio_events[0].asset, "sfx://boot");
        assert!(!first.audio_events[0].looping);
        assert_eq!(first.audio_loops.len(), 1);
        assert_eq!(
            first.audio_loops[0].phase,
            crate::audio::AudioPhase::Playing
        );

        let second = runtime.tick().unwrap();
        assert!(
            second.audio_events.is_empty(),
            "an event belongs to one frame only: {:?}",
            second.audio_events
        );
        assert_eq!(
            second.audio_loops.len(),
            1,
            "a loop is state and survives the frame"
        );
    }

    /// The rule a game cannot implement itself: the engine decides which track
    /// survives the switch and on which frame the old one leaves.
    #[test]
    fn an_exclusive_switch_and_its_fade_are_decided_by_the_engine() {
        let dir = tempdir().unwrap();
        write_audio_project(
            dir.path(),
            r#"--!strict
local Game = {}
local frame = 0
function Game.start(api)
    api.audio.loop("music://lobby", {category = "bgm"})
end
function Game.update(api, _dt)
    frame += 1
    if frame == 2 then
        api.audio.loop("music://game", {category = "bgm"})
    end
end
return Game
"#,
            r#"{"categories": {"bgm": {"exclusive": true, "fade_out_frames": 3}}}"#,
        );
        let mut runtime = EngineRuntime::load(dir.path()).unwrap();

        runtime.tick().unwrap();
        let switched = runtime.tick().unwrap();
        assert_eq!(
            switched.audio_loops.len(),
            2,
            "the old track is still fading"
        );
        assert_eq!(
            switched.audio_loops[0].phase,
            crate::audio::AudioPhase::FadingOut
        );
        assert_eq!(switched.audio_loops[0].asset, "music://lobby");
        assert_eq!(switched.audio_loops[1].asset, "music://game");

        let mut assets = Vec::new();
        for _ in 0..4 {
            assets.push(
                runtime
                    .tick()
                    .unwrap()
                    .audio_loops
                    .iter()
                    .map(|source| source.asset.clone())
                    .collect::<Vec<_>>(),
            );
        }
        assert_eq!(
            assets,
            vec![
                vec!["music://lobby".to_string(), "music://game".to_string()],
                vec!["music://game".to_string()],
                vec!["music://game".to_string()],
                vec!["music://game".to_string()],
            ],
            "fade starts at simulation frame 1 and completes at frame 4; completed-frame observations must not retain an expired loop"
        );
    }

    /// Adding audio must not change what a silent game observes, or every
    /// existing baseline digest breaks for no reason.
    #[test]
    fn a_game_that_makes_no_sound_observes_exactly_what_it_did_before() {
        let mut runtime =
            EngineRuntime::load_source("SilentSmoke", "main.luau", IDLE_SCRIPT, None).unwrap();
        let snapshot = runtime.tick().unwrap();
        let json = serde_json::to_string(&snapshot).unwrap();
        assert!(!json.contains("audio_events"), "{json}");
        assert!(!json.contains("audio_loops"), "{json}");
    }

    /// A rule this build reserves but does not act on must fail the load; a
    /// game that believes it configured ducking has no way to find out.
    #[test]
    fn a_reserved_audio_rule_fails_the_load_and_names_what_is_implemented() {
        let dir = tempdir().unwrap();
        write_audio_project(
            dir.path(),
            IDLE_SCRIPT,
            r#"{"categories": {"sfx": {"ducking": true}}}"#,
        );
        let error = match EngineRuntime::load(dir.path()) {
            Ok(_) => panic!("a reserved rule must not load"),
            Err(error) => error,
        };
        assert_eq!(error.code, "AUDIO_RULE_NOT_IMPLEMENTED");
        assert!(
            error.explanation.contains("ducking"),
            "{}",
            error.explanation
        );
        assert!(
            error.explanation.contains("fade_out_frames"),
            "{}",
            error.explanation
        );
    }

    #[test]
    fn a_disabled_audio_system_says_which_switch_turned_it_off() {
        let dir = tempdir().unwrap();
        fs::create_dir_all(dir.path().join("scripts")).unwrap();
        fs::write(
            dir.path().join("project.unone.json"),
            r#"{
                "name": "AudioOff",
                "entry_script": "scripts/main.luau",
                "systems": {"audio": false}
            }"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("scripts/main.luau"),
            r#"--!strict
local Game = {}
function Game.start(_api) end
function Game.update(api, _dt)
    api.audio.play("sfx://click")
end
return Game
"#,
        )
        .unwrap();
        let error = EngineRuntime::load(dir.path()).unwrap().tick().unwrap_err();
        assert!(
            error.explanation.contains("SYSTEM_DISABLED")
                && error.explanation.contains("--id audio"),
            "{}",
            error.explanation
        );
    }

    #[test]
    fn random_int_is_inclusive_and_rejects_invalid_range() {
        let mut rng = DeterministicRng::new(42);
        for _ in 0..100 {
            let value = rng.next_int(-2, 2).unwrap();
            assert!((-2..=2).contains(&value));
        }
        assert!(rng.next_int(2, -2).is_err());
    }
}
