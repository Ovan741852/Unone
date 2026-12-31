//! The state the host and the Luau API share, and its ways back: what a failed
//! hot reload undoes, and what a rollback checkpoint copies.
//!
//! A new cell needs four decisions, and the compiler asks for each because
//! these name every field: what a hot-reload candidate gets
//! ([`ApiState::reload_candidate`]), what a failed reload puts back
//! ([`ApiState::reload_undo`]), what a rollback checkpoint copies
//! ([`ApiState::copy_simulation`]), and what a failed frame undoes
//! (`FrameScopes::begin` in frame.rs).
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
    sync::Arc,
};

#[cfg(feature = "jobs")]
use super::jobs;
#[cfg(feature = "preview-tools")]
use super::preview;
#[cfg(feature = "preview-tools")]
use super::ui_churn;
use super::{
    TraceEvent, input::InputState, random::DeterministicRng, save_state::SaveState, script_diagnostic, spatial, sprite_resources,
    ui_viewport::UiViewportState,
};
use crate::{diagnostics::Diagnostic, project::ProjectConfig, project_paths::ProjectPaths, ui::UiTree, world::World};

/// The runtime owns one; the API bindings hold clones of the same cells. Each
/// cell's own type keeps its rules: this one only holds them together.
#[derive(Clone)]
pub(super) struct ApiState {
    pub sprite_resources: Rc<RefCell<sprite_resources::Registry>>,
    pub image_groups: Rc<RefCell<crate::image_groups::Registry>>,
    pub host_time: Rc<RefCell<crate::host_time::HostTime>>,
    pub spatial: Rc<RefCell<spatial::SpatialBatches>>,
    pub runtime_packages: BTreeMap<String, String>,
    #[cfg(feature = "jobs")]
    pub jobs: Rc<RefCell<jobs::Jobs>>,
    #[cfg(feature = "preview-tools")]
    pub debug_tools: Rc<RefCell<preview::DebugTools>>,
    pub world: Rc<RefCell<World>>,
    pub input: Rc<RefCell<InputState>>,
    pub random: Rc<RefCell<DeterministicRng>>,
    pub trace: Rc<RefCell<Vec<TraceEvent>>>,
    pub observations: Rc<RefCell<crate::ObservationFields>>,
    pub ui: Rc<RefCell<Option<Arc<UiTree>>>>,
    pub ui_viewport: Rc<RefCell<UiViewportState>>,
    pub save_payload: Rc<RefCell<SaveState>>,
    /// The on-demand request registry.
    pub data_assets: Rc<RefCell<crate::data_assets::DataAssets>>,
    /// What the game measured with api.profile.
    pub script_profile: Rc<RefCell<crate::performance::ScriptProfile>>,
    /// How much of each published UI tree repeats the one before, while measured.
    #[cfg(feature = "preview-tools")]
    pub ui_churn: Rc<RefCell<ui_churn::UiChurn>>,
    /// Depth of host-driven UI view callbacks (virtual renderItem). Simulation
    /// mutators refuse to run while it is nonzero.
    pub pure_view: Rc<Cell<usize>>,
    /// The host-chosen error policy and what it recovered from.
    pub errors: Rc<RefCell<crate::error_policy::ErrorState>>,
}

/// What a game finds when it begins, besides the world: the save and the host
/// data it may read in `Game.start`, its assets, and the rules the host set.
#[derive(Default)]
pub(super) struct Contents {
    pub seed: u64,
    pub save: Option<serde_json::Value>,
    pub host_data: BTreeMap<String, Rc<serde_json::Value>>,
    pub data_assets: crate::data_assets::DataAssets,
    pub asset_catalog: Vec<crate::AssetCatalogEntry>,
    pub error_policy: crate::ErrorPolicy,
    pub image_groups: crate::ImagePreloadDeclarations,
    pub image_group_host: bool,
}

fn shared<T>(value: T) -> Rc<RefCell<T>> {
    Rc::new(RefCell::new(value))
}

fn copy<T: Clone>(cell: &RefCell<T>) -> T {
    cell.borrow().clone()
}

impl ApiState {
    /// The cells of a new runtime, before any script runs.
    pub(super) fn new(config: &ProjectConfig, paths: &ProjectPaths, mut world: World, contents: Contents) -> Result<Self, Box<Diagnostic>> {
        let sprite_resources =
            sprite_resources::Registry::new(contents.asset_catalog).map_err(|e| Box::new(script_diagnostic(paths, e)))?;
        let image_groups =
            crate::image_groups::Registry::new(contents.image_groups, contents.image_group_host, sprite_resources.textures())
                .map_err(|e| Box::new(Diagnostic::error("IMAGE_PLAN_INVALID", "Invalid image preload declarations", e)))?;
        let host_time = crate::host_time::HostTime::new(config.host_time.clone()).map_err(|e| Box::new(script_diagnostic(paths, e)))?;
        // A game in design pixels reads the projected viewport, its physical points and scissors scaled.
        world.projection.set_design(config.display.and_then(|display| display.design_pixels()));
        Ok(ApiState {
            sprite_resources: shared(sprite_resources),
            image_groups: shared(image_groups),
            host_time: shared(host_time),
            spatial: shared(spatial::SpatialBatches::new()),
            runtime_packages: config.runtime_packages.clone(),
            #[cfg(feature = "jobs")]
            jobs: Default::default(),
            #[cfg(feature = "preview-tools")]
            debug_tools: Default::default(),
            world: shared(world),
            input: shared(InputState::at_start(contents.host_data)),
            random: shared(DeterministicRng::new(contents.seed)),
            trace: Default::default(),
            observations: Default::default(),
            ui: Default::default(),
            // The declared design shape until a host says what it draws into.
            ui_viewport: shared(UiViewportState::new(
                config.display.map_or(crate::ui::UI_REFERENCE_ASPECT, |display| display.aspect_ratio()),
            )),
            // A restored save has to exist before Game.start runs: start is the only
            // place a game can rebuild its state before the first frame, and an
            // injection after start would both hide the payload and silently
            // overwrite anything start saved.
            save_payload: shared(SaveState::new(contents.save)),
            data_assets: shared(contents.data_assets),
            script_profile: Default::default(),
            #[cfg(feature = "preview-tools")]
            ui_churn: Default::default(),
            pure_view: Default::default(),
            errors: shared(crate::error_policy::ErrorState::new(contents.error_policy)),
        })
    }

    /// The world's current frame.
    pub(super) fn frame(&self) -> u64 {
        self.world.borrow().clock.frame()
    }

    /// Adds a line the host reads, at `frame`.
    pub(super) fn note(&self, frame: u64, event: &str, details: serde_json::Value) {
        self.trace.borrow_mut().push(TraceEvent { frame, event: event.into(), details });
    }

    /// One such line for each message.
    pub(super) fn note_each(&self, frame: u64, event: &str, messages: Vec<String>) {
        for message in messages {
            self.note(frame, event, serde_json::json!({"message": message}));
        }
    }

    /// Spatial batches and jobs accept work once a script generation has loaded.
    pub(super) fn loaded(&self) {
        self.spatial.borrow_mut().loaded();
        #[cfg(feature = "jobs")]
        self.jobs.borrow_mut().loaded();
    }
}

/// What a failed hot reload puts back: the live cells `onReload` may have
/// written through the candidate API.
#[cfg(feature = "dev-tools")]
pub(super) struct ReloadUndo {
    on_demand: crate::data_assets::deferred::DeferredAssets,
    input: InputState,
    random: DeterministicRng,
    trace: Vec<TraceEvent>,
    observations: crate::ObservationFields,
    ui: Option<Arc<UiTree>>,
    ui_viewport: UiViewportState,
    save_payload: SaveState,
}

#[cfg(feature = "dev-tools")]
impl ApiState {
    /// Validate an entire developer batch on candidate Rust state, then publish once.
    /// No Lua callback runs here.
    #[cfg(feature = "dev-tools")]
    pub(super) fn enact(
        &self,
        operations: &[crate::world_edits::EnactOperation],
        systems: &crate::systems::SystemSettings,
        dry_run: bool,
    ) -> Result<(crate::world::WorldSnapshot, Vec<serde_json::Value>), Box<Diagnostic>> {
        let mut world = self.world.borrow().clone();
        let mut ui = self.ui.borrow().clone();
        let results = crate::world_edits::apply_operations(&mut world, &mut ui, systems, operations)?;
        world.follow_audio_entities();
        let mut snapshot = world.snapshot();
        snapshot.observations = self.observations.borrow().clone();
        snapshot.ui = ui.clone();
        if !dry_run {
            *self.world.borrow_mut() = world;
            *self.ui.borrow_mut() = ui;
        }
        Ok((snapshot, results))
    }

    /// Whether host time and physical input can still take part in a reload.
    pub(super) fn healthy(&self) -> Result<(), String> {
        self.host_time.borrow().healthy()?;
        self.input.borrow().physical().healthy()
    }

    /// The cells a hot-reload candidate runs `onReload` against. Resources,
    /// time, spatial work, jobs and debug tools are private copies; with
    /// `private_world` the world is too, so a failed candidate discards every
    /// world-owned subsystem together. The rest are the live cells.
    pub(super) fn reload_candidate(&self, private_world: bool) -> ApiState {
        ApiState {
            sprite_resources: shared(copy(&self.sprite_resources)),
            image_groups: shared(copy(&self.image_groups)),
            host_time: shared(copy(&self.host_time)),
            spatial: shared(self.spatial.borrow().reload_candidate()),
            runtime_packages: self.runtime_packages.clone(),
            #[cfg(feature = "jobs")]
            jobs: shared(self.jobs.borrow().reload_candidate()),
            debug_tools: shared(self.debug_tools.borrow().reload_candidate()),
            world: if private_world { shared(copy(&self.world)) } else { Rc::clone(&self.world) },
            input: Rc::clone(&self.input),
            random: Rc::clone(&self.random),
            trace: Rc::clone(&self.trace),
            observations: Rc::clone(&self.observations),
            ui: Rc::clone(&self.ui),
            ui_viewport: Rc::clone(&self.ui_viewport),
            save_payload: Rc::clone(&self.save_payload),
            data_assets: Rc::clone(&self.data_assets),
            script_profile: Rc::clone(&self.script_profile),
            ui_churn: Rc::clone(&self.ui_churn),
            pure_view: Default::default(),
            errors: Rc::clone(&self.errors),
        }
    }

    /// Every cell is named, so a new one has to be placed: put back after a
    /// failed reload, or left out with the reason.
    pub(super) fn reload_undo(&self) -> ReloadUndo {
        let ApiState {
            data_assets,
            input,
            random,
            trace,
            observations,
            ui,
            ui_viewport,
            save_payload,
            // The candidate gets private copies (reload_candidate) that a
            // failure discards. The world is private when `onReload` exists;
            // without it nothing runs against the live world before adoption.
            sprite_resources: _,
            image_groups: _,
            host_time: _,
            spatial: _,
            world: _,
            #[cfg(feature = "jobs")]
                jobs: _,
            debug_tools: _,
            // Fixed after load, or only nonzero inside a UI view callback.
            runtime_packages: _,
            pure_view: _,
            // Shared live and not put back: profile marks and recovered-error
            // counts that a failed `onReload` made stay.
            script_profile: _,
            ui_churn: _,
            errors: _,
        } = self;
        ReloadUndo {
            on_demand: data_assets.borrow().on_demand().clone(),
            input: copy(input),
            random: copy(random),
            trace: copy(trace),
            observations: copy(observations),
            ui: copy(ui),
            ui_viewport: *ui_viewport.borrow(),
            save_payload: copy(save_payload),
        }
    }

    pub(super) fn undo_reload(&self, undo: ReloadUndo) {
        *self.data_assets.borrow_mut().on_demand_mut() = undo.on_demand;
        *self.input.borrow_mut() = undo.input;
        *self.random.borrow_mut() = undo.random;
        *self.trace.borrow_mut() = undo.trace;
        *self.observations.borrow_mut() = undo.observations;
        *self.ui.borrow_mut() = undo.ui;
        *self.ui_viewport.borrow_mut() = undo.ui_viewport;
        *self.save_payload.borrow_mut() = undo.save_payload;
    }
}

/// The engine's part of a rollback checkpoint.
#[derive(Clone)]
pub(super) struct SimulationCopy {
    world: World,
    input: InputState,
    random: DeterministicRng,
    observations: crate::ObservationFields,
    ui: Option<Arc<UiTree>>,
    save_payload: SaveState,
    sprite_resources: sprite_resources::Registry,
    host_time: crate::host_time::HostTime,
    /// The unused spatial system still orders ticks by frame.
    spatial_frame: (u64, bool),
}

impl SimulationCopy {
    pub(super) fn frame(&self) -> u64 {
        self.world.clock.frame()
    }
}

impl ApiState {
    /// Why the simulation cannot be copied or put back right now, if it cannot.
    pub(super) fn rollback_blocker(&self) -> Option<&'static str> {
        if !self.data_assets.borrow().on_demand().is_empty() {
            return Some("the project declares on-demand data, whose delivery and host requests cross ticks");
        }
        if self.spatial.borrow().rollback_blocked() {
            return Some("the game uses spatial batches (api.spatial), whose queries finish on later ticks");
        }
        #[cfg(feature = "jobs")]
        if self.jobs.borrow().rollback_blocked() {
            return Some("jobs are scheduled or in flight (api.jobs), and their results arrive on later ticks");
        }
        None
    }

    /// Everything the engine needs to continue from this tick. Every cell is
    /// named, so a new one has to be placed: copied, or left out with the reason.
    pub(super) fn copy_simulation(&self) -> SimulationCopy {
        let ApiState {
            world,
            input,
            random,
            observations,
            ui,
            save_payload,
            sprite_resources,
            host_time,
            spatial,
            // What the host saw, not what the simulation continues from
            // (docs/rollback.md).
            trace: _,
            script_profile: _,
            #[cfg(feature = "preview-tools")]
                ui_churn: _,
            ui_viewport: _,
            errors: _,
            #[cfg(feature = "preview-tools")]
                debug_tools: _,
            // On-demand data crosses ticks, so rollback_blocker refuses any
            // project that declares it; the rest is fixed after load.
            data_assets: _,
            // Work that finishes on later ticks: rollback_blocker refuses
            // while any is pending.
            #[cfg(feature = "jobs")]
                jobs: _,
            // Fixed after load, or only nonzero inside a UI view callback.
            runtime_packages: _,
            pure_view: _,
            // Not copied, unlike sprite resources: a restore keeps the
            // image-group requests of the ticks it discards.
            image_groups: _,
        } = self;
        SimulationCopy {
            world: copy(world),
            input: copy(input),
            random: copy(random),
            observations: copy(observations),
            ui: copy(ui),
            save_payload: copy(save_payload),
            sprite_resources: copy(sprite_resources),
            host_time: copy(host_time),
            spatial_frame: spatial.borrow().frame_mark(),
        }
    }

    /// Continues from `copy`, as if the ticks after it never happened.
    pub(super) fn restore_simulation(&self, copy: SimulationCopy) {
        *self.world.borrow_mut() = copy.world;
        *self.input.borrow_mut() = copy.input;
        *self.random.borrow_mut() = copy.random;
        *self.observations.borrow_mut() = copy.observations;
        *self.ui.borrow_mut() = copy.ui;
        *self.save_payload.borrow_mut() = copy.save_payload;
        *self.sprite_resources.borrow_mut() = copy.sprite_resources;
        *self.host_time.borrow_mut() = copy.host_time;
        self.spatial.borrow_mut().restore_frame_mark(copy.spatial_frame);
    }
}
