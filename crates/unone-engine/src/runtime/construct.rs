//! Building a runtime: its shared cells, the checks a project's declarations
//! must pass in this build, the VM with the Engine API, job modules, and the
//! first load of the script.

#[cfg(feature = "dev-tools")]
use std::path::Path;
use std::{cell::RefCell, collections::BTreeMap, path::PathBuf, rc::Rc};

#[cfg(feature = "jobs")]
use super::jobs;
#[cfg(feature = "preview-tools")]
use super::preview;
#[cfg(feature = "dev-tools")]
use super::timed_startup;
use super::{
    ApiState, DeterministicRng, EngineRuntime, InputState, MAX_SCRIPT_MODULES, SaveState, Script, ScriptModules, SourceProject, build_api,
    script_diagnostic, spatial, sprite_resources, ui_viewport::UiViewportState,
};
#[cfg(feature = "dev-tools")]
use crate::performance::StartupPhase;
use crate::{
    diagnostics::Diagnostic,
    performance::{FrameCounts, PerformanceCollector},
    project::{ProjectConfig, ProjectPaths},
    scene::SceneFile,
    systems::SystemSettings,
    world::World,
};

impl ApiState {
    /// The cells of a new runtime, before any script runs. A file-backed
    /// project (no host-provided source) reads on-demand data from disk.
    #[allow(clippy::too_many_arguments)]
    #[cfg_attr(not(feature = "dev-tools"), allow(unused_variables))]
    fn new(
        config: &ProjectConfig,
        paths: &ProjectPaths,
        world: &Rc<RefCell<World>>,
        file_backed: bool,
        seed: u64,
        beginning: Beginning,
        data_assets: crate::data_assets::DataAssets,
        asset_catalog: Vec<crate::AssetCatalogEntry>,
        error_policy: crate::ErrorPolicy,
        (image_groups, image_group_host): (crate::ImagePreloadDeclarations, bool),
    ) -> Result<Self, Box<Diagnostic>> {
        let errors = Rc::new(RefCell::new(crate::error_policy::ErrorState::new(error_policy)));
        let data_assets = Rc::new(RefCell::new(data_assets));
        #[cfg(feature = "dev-tools")]
        if file_backed && !data_assets.borrow().deferred.is_empty() {
            read_deferred_data_from(&data_assets, paths.root.clone());
        }
        let sprite_resources =
            Rc::new(RefCell::new(sprite_resources::Registry::new(asset_catalog).map_err(|e| Box::new(script_diagnostic(paths, e)))?));
        let image_groups = Rc::new(RefCell::new(
            crate::image_groups::Registry::new(image_groups, image_group_host, sprite_resources.borrow().textures())
                .map_err(|e| Box::new(Diagnostic::error("IMAGE_PLAN_INVALID", "Invalid image preload declarations", e)))?,
        ));
        let host_time = Rc::new(RefCell::new(
            crate::host_time::HostTime::new(config.host_time.clone()).map_err(|e| Box::new(script_diagnostic(paths, e)))?,
        ));
        // A game in design pixels reads the projected viewport, its physical points and scissors scaled.
        world.borrow_mut().projection.set_design(config.display.and_then(|display| display.design_pixels()));
        Ok(ApiState {
            sprite_resources,
            image_groups,
            host_time,
            spatial: Rc::new(RefCell::new(spatial::SpatialBatches::new())),
            runtime_packages: config.runtime_packages.clone(),
            #[cfg(feature = "jobs")]
            jobs: Rc::new(RefCell::new(jobs::Jobs::default())),
            #[cfg(feature = "preview-tools")]
            debug_tools: Rc::new(RefCell::new(preview::DebugTools::default())),
            world: Rc::clone(world),
            // Read by Game.start alone: the first tick puts its own frame's data in the place of it.
            input: Rc::new(RefCell::new(InputState { host_data: beginning.host_data, ..Default::default() })),
            random: Rc::new(RefCell::new(DeterministicRng::new(seed))),
            trace: Rc::new(RefCell::new(Vec::new())),
            observations: Rc::new(RefCell::new(crate::ObservationFields::default())),
            ui: Rc::new(RefCell::new(None)),
            // The declared design shape until a host says what it draws into.
            ui_viewport: Rc::new(RefCell::new(UiViewportState::new(
                config.display.map_or(crate::ui::UI_REFERENCE_ASPECT, |display| display.aspect_ratio()),
            ))),
            // A restored save has to exist before Game.start runs: start is the only
            // place a game can rebuild its state before the first frame, and an
            // injection after start would both hide the payload and silently
            // overwrite anything start saved.
            save_payload: Rc::new(RefCell::new(SaveState::new(beginning.save))),
            data_assets,
            script_profile: Rc::new(RefCell::new(crate::performance::ScriptProfile::default())),
            #[cfg(feature = "preview-tools")]
            ui_churn: Rc::new(RefCell::new(super::ui_churn::UiChurn::default())),
            pure_view: Rc::new(std::cell::Cell::new(0)),
            errors,
        })
    }
}

impl Script {
    /// A new VM with the Engine API bound to `cells`, before any script loads.
    fn new(cells: &ApiState, systems: &SystemSettings) -> Result<Self, Box<Diagnostic>> {
        let lua = crate::lua::vm::new_vm()?;
        let api = build_api(&lua, cells, systems).map_err(|err| {
            Box::new(Diagnostic::error("ENGINE_API_BIND_FAILED", "Unable to create the Luau Engine API", err.to_string()))
        })?;
        let placeholder = lua
            .create_function(|_, _: ()| Ok(()))
            .map_err(|err| Box::new(Diagnostic::error("ENGINE_INIT_FAILED", "Unable to initialize the Luau runtime", err.to_string())))?;
        Ok(Script { lua, api, update_fn: placeholder, state_hooks: None })
    }
}

/// Checks what the project declares against this build, and hands the world
/// the declarations it acts on (render pipeline, particle limits, audio rules).
fn apply_project_config(config: &ProjectConfig, systems: &SystemSettings, world: &Rc<RefCell<World>>) -> Result<(), Box<Diagnostic>> {
    if let Some(pipeline) = &config.render_pipeline {
        pipeline.validate().map_err(|error| Box::new(Diagnostic::error("RENDER_PIPELINE_INVALID", "Invalid render pipeline", error)))?;
        world.borrow_mut().render_pipeline = Some(pipeline.clone());
    }
    if let Some(settings) = config.fx {
        world.borrow_mut().fx.set_settings(settings);
    }
    if let Some(limits) = config.particles {
        world.borrow_mut().particles.set_limits(limits);
    }
    crate::runtime_packages::validate_runtime_packages(&config.runtime_packages, systems)?;
    #[cfg(feature = "physics3d")]
    if world.borrow().physics3d.is_some() && !systems.is_enabled("physics3d") {
        return Err(Box::new(Diagnostic::error(
            "SYSTEM_DISABLED",
            "3D physics is declared but disabled",
            "Set systems.physics3d=true in project.unone.json.",
        )));
    }
    if let Some(audio) = &config.audio {
        // A declared rule this build does not act on is a configuration
        // error, not a no-op: a game that believes it configured ducking
        // and got silence has no way to find out.
        audio.validate().map_err(|explanation| {
            Box::new(Diagnostic::error(
                "AUDIO_RULE_NOT_IMPLEMENTED",
                "project.unone.json declares an audio rule not implemented by this build",
                explanation,
            ))
        })?;
        world.borrow_mut().audio.set_config(audio.clone());
    }
    Ok(())
}

/// What a game may already read in `Game.start`: the save, and what the host knew before it.
#[derive(Default)]
pub(super) struct Beginning {
    save: Option<serde_json::Value>,
    host_data: BTreeMap<String, Rc<serde_json::Value>>,
}

/// The same bounds as host data in an input frame.
fn start_host_data(given: BTreeMap<String, serde_json::Value>) -> Result<BTreeMap<String, Rc<serde_json::Value>>, Box<Diagnostic>> {
    let fits = |(channel, value): (&String, &serde_json::Value)| {
        crate::valid_host_data_channel(channel) && value.to_string().len() <= crate::HOST_DATA_MAX_BYTES
    };
    if given.len() > crate::HOST_DATA_MAX_CHANNELS || !given.iter().all(fits) {
        return Err(Box::new(Diagnostic::error(
            "HOST_DATA_INVALID",
            "Invalid host data at the start",
            "host_data accepts at most 16 channels (1-128 bytes, no control characters), each at most 262144 bytes of JSON",
        )));
    }
    Ok(given.into_iter().map(|(channel, value)| (channel, Rc::new(value))).collect())
}

impl EngineRuntime {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn with_world(
        config: ProjectConfig,
        paths: ProjectPaths,
        world: Rc<RefCell<World>>,
        script_source: Option<String>,
        script_bytecode: Option<Vec<u8>>,
        script_modules: Option<ScriptModules>,
        seed: u64,
        beginning: Beginning,
        (initial_viewport_aspect, initial_safe_area): (Option<f64>, Option<[f64; 4]>),
        job_sources: Option<BTreeMap<String, String>>,
        data_assets: crate::data_assets::DataAssets,
        asset_catalog: Vec<crate::AssetCatalogEntry>,
        error_policy: crate::ErrorPolicy,
        image_groups: (crate::ImagePreloadDeclarations, bool),
    ) -> Result<Self, Box<Diagnostic>> {
        let cells = ApiState::new(
            &config,
            &paths,
            &world,
            script_source.is_none(),
            seed,
            beginning,
            data_assets,
            asset_catalog,
            error_policy,
            image_groups,
        )?;
        let systems = SystemSettings::from_config(&config)?;
        systems.validate_compiled()?;
        apply_project_config(&config, &systems, &world)?;
        let script = Script::new(&cells, &systems)?;
        let mut runtime = Self {
            cells,
            config,
            paths,
            systems,
            script,
            #[cfg(feature = "dev-tools")]
            generation: 0,
            #[cfg(feature = "dev-tools")]
            last_seen_script_stamp: None,
            script_source,
            script_modules,
            script_bytecode,
            performance: PerformanceCollector::default(),
            performance_counts: FrameCounts::default(),
            startup: crate::performance::StartupCost::default(),
            measure_serialization: false,
            #[cfg(feature = "dev-tools")]
            loaded_script_digest: String::new(),
        };
        runtime.apply_initial_viewport(initial_viewport_aspect, initial_safe_area)?;
        runtime.register_job_modules(job_sources.as_ref())?;
        runtime.start()?;
        Ok(runtime)
    }

    fn apply_initial_viewport(&mut self, aspect: Option<f64>, insets: Option<[f64; 4]>) -> Result<(), Box<Diagnostic>> {
        if let Some(aspect) = aspect {
            self.set_viewport_aspect(aspect)?;
        }
        if let Some(insets) = insets {
            self.cells.ui_viewport.borrow_mut().set_insets(insets)?;
        }
        Ok(())
    }

    /// Job modules need the jobs system; host-provided sources must name
    /// exactly the declared modules. Without the jobs feature nothing registers.
    fn register_job_modules(&self, job_sources: Option<&BTreeMap<String, String>>) -> Result<(), Box<Diagnostic>> {
        if !self.config.job_scripts.is_empty() && !self.systems.is_enabled("jobs") {
            return Err(Box::new(script_diagnostic(&self.paths, "JOB_MODULES_REQUIRE_JOBS_SYSTEM".into())));
        }
        if let Some(sources) = job_sources
            && sources.keys().ne(self.config.job_scripts.keys())
        {
            return Err(Box::new(script_diagnostic(&self.paths, "JOB_MODULE_SOURCE_MISMATCH".into())));
        }
        #[cfg(feature = "jobs")]
        for (id, path) in &self.config.job_scripts {
            let source = self.job_module_source(id, path, job_sources)?;
            self.cells
                .jobs
                .borrow_mut()
                .register_file(id.clone(), source, path.clone())
                .map_err(|e| Box::new(script_diagnostic(&self.paths, e)))?;
        }
        Ok(())
    }

    /// A job module's source: the host's copy, or the project file, which
    /// must be a `.luau` path inside the project root.
    #[cfg(feature = "jobs")]
    fn job_module_source(&self, id: &str, path: &str, job_sources: Option<&BTreeMap<String, String>>) -> Result<String, Box<Diagnostic>> {
        let invalid = || Box::new(script_diagnostic(&self.paths, format!("JOB_MODULE_PATH_INVALID: {path}")));
        if path.is_empty()
            || !path.ends_with(".luau")
            || path.contains('\\')
            || path.contains(':')
            || path.split('/').any(|s| s.is_empty() || s == ".." || s == ".")
        {
            return Err(invalid());
        }
        if let Some(sources) = job_sources {
            return Ok(sources[id].clone());
        }
        let root = self.paths.root.canonicalize().map_err(|_| invalid())?;
        let file = root.join(path).canonicalize().map_err(|_| invalid())?;
        if !file.starts_with(&root) {
            return Err(invalid());
        }
        std::fs::read_to_string(file).map_err(|e| Box::new(script_diagnostic(&self.paths, format!("JOB_MODULE_READ_FAILED: {path}: {e}"))))
    }

    /// Loads the script inside the "start" host-time phase, then opens
    /// spatial work and jobs and takes the first observation.
    fn start(&mut self) -> Result<(), Box<Diagnostic>> {
        self.cells.host_time.borrow_mut().begin("start", 0).map_err(|e| Box::new(script_diagnostic(&self.paths, e)))?;
        self.start_script()?;
        self.cells.host_time.borrow_mut().finish().map_err(|e| Box::new(script_diagnostic(&self.paths, e)))?;
        self.cells.loaded();
        self.cache_performance_counts(&self.observe());
        Ok(())
    }
}

impl EngineRuntime {
    #[cfg(feature = "dev-tools")]
    pub fn load(project_root: impl AsRef<Path>) -> Result<Self, Box<Diagnostic>> {
        Self::load_with_seed(project_root, 42)
    }

    #[cfg(feature = "dev-tools")]
    pub fn load_with_seed(project_root: impl AsRef<Path>, seed: u64) -> Result<Self, Box<Diagnostic>> {
        Self::load_with_seed_and_save(project_root, seed, None)
    }

    /// Load a project with a host-provided save payload already restored.
    ///
    /// The payload is visible to `api.save.get()` inside `Game.start`, so a game
    /// can rebuild its state before the first frame instead of detecting the
    /// restore on its first update.
    #[cfg(feature = "dev-tools")]
    pub fn load_with_seed_and_save(
        project_root: impl AsRef<Path>,
        seed: u64,
        restored_save: Option<serde_json::Value>,
    ) -> Result<Self, Box<Diagnostic>> {
        Self::load_with_seed_save_and_host_time(project_root, seed, restored_save, None)
    }

    /// As `load_with_seed_and_save`, with `host_time` (when given) replacing
    /// the project's host-time policy before `Game.start`.
    #[cfg(feature = "dev-tools")]
    pub fn load_with_seed_save_and_host_time(
        project_root: impl AsRef<Path>,
        seed: u64,
        restored_save: Option<serde_json::Value>,
        host_time: Option<crate::HostTimeConfig>,
    ) -> Result<Self, Box<Diagnostic>> {
        // Imported assets' files are brought up to date before anything reads them.
        let mut startup = crate::performance::StartupCost::default();
        timed_startup(&mut startup, StartupPhase::Imports, || crate::import::prepare_imports(project_root.as_ref()))?;
        let (config, paths, world, data_assets, catalog, image_groups) = timed_startup(&mut startup, StartupPhase::Project, || {
            let (mut config, paths) = ProjectPaths::discover(project_root)?;
            if host_time.is_some() {
                config.host_time = host_time;
            }
            let world = Rc::new(RefCell::new(World::default()));
            if let Some(scene) = &paths.main_scene {
                world.borrow_mut().load_scene(scene)?;
            }
            let (decls, data) = crate::asset::read_data_assets(&paths)?;
            let data_assets = crate::data_assets::DataAssets::new(decls, data)?;
            let catalog = crate::asset::read_catalog(&paths)?;
            let image_groups = crate::image_preload_declarations(&paths.root)?;
            Ok::<_, Box<Diagnostic>>((config, paths, world, data_assets, catalog, image_groups))
        })?;
        // Tools validate requests against the plan, but no host holds the images.
        let mut runtime = Self::with_world(
            config,
            paths,
            world,
            None,
            None,
            None,
            seed,
            Beginning { save: restored_save, ..Default::default() },
            (None, None),
            None,
            data_assets,
            catalog,
            crate::ErrorPolicy::strict(),
            (image_groups, false),
        )?;
        (runtime.startup.imports_ms, runtime.startup.project_ms) = (startup.imports_ms, startup.project_ms);
        Ok(runtime)
    }

    /// Load with `policy` as the project's host time, overriding project.host_time
    /// before Game.start, including file-backed scenes and jobs.
    #[cfg(feature = "dev-tools")]
    pub fn load_with_host_time(project_root: impl AsRef<Path>, seed: u64, policy: crate::HostTimeConfig) -> Result<Self, Box<Diagnostic>> {
        Self::load_with_seed_save_and_host_time(project_root, seed, None, Some(policy))
    }

    /// Create a runtime from host-provided source instead of a native filesystem.
    ///
    /// Browser hosts fetch the manifest, scene and Luau source themselves, then
    /// hand the bytes to this same engine runtime. This keeps storage, fetch and
    /// hot-update policy in the platform host while preserving one simulation
    /// contract across native and Web.
    pub fn load_source(
        project_name: impl Into<String>,
        script_name: impl Into<String>,
        source: impl Into<String>,
        scene: Option<SceneFile>,
    ) -> Result<Self, Box<Diagnostic>> {
        Self::load_source_with_seed(project_name, script_name, source, scene, 42)
    }

    pub fn load_source_with_seed(
        project_name: impl Into<String>,
        script_name: impl Into<String>,
        source: impl Into<String>,
        scene: Option<SceneFile>,
        seed: u64,
    ) -> Result<Self, Box<Diagnostic>> {
        Self::load_source_with_systems(project_name, script_name, source, scene, seed, BTreeMap::new())
    }

    /// Load an in-memory project that declares its own engine systems.
    ///
    /// Web and mobile hosts receive a project payload instead of a directory,
    /// so they need the same `systems` switches a file-backed project gets.
    /// Unknown or impossible switches fail here, exactly as they do on disk.
    pub fn load_source_with_systems(
        project_name: impl Into<String>,
        script_name: impl Into<String>,
        source: impl Into<String>,
        scene: Option<SceneFile>,
        seed: u64,
        systems: BTreeMap<String, bool>,
    ) -> Result<Self, Box<Diagnostic>> {
        Self::load_source_with_options(project_name, script_name, source, scene, seed, systems, None)
    }

    /// Load a host-provided project with its systems and a restored save.
    #[allow(clippy::too_many_arguments, reason = "kept for existing callers; new declarations go on SourceProject")]
    pub fn load_source_with_options(
        project_name: impl Into<String>,
        script_name: impl Into<String>,
        source: impl Into<String>,
        scene: Option<SceneFile>,
        seed: u64,
        systems: BTreeMap<String, bool>,
        restored_save: Option<serde_json::Value>,
    ) -> Result<Self, Box<Diagnostic>> {
        Self::load_source_project(SourceProject {
            config: ProjectConfig { name: project_name.into(), entry_script: script_name.into(), systems, ..ProjectConfig::default() },
            source: source.into(),
            scene,
            seed,
            restored_save,
            ..SourceProject::default()
        })
    }

    /// Load the canonical ProjectConfig and separately resolved source bytes.
    /// Host and disk loading reach the same with_world configuration path.
    pub fn load_source_project(project: SourceProject) -> Result<Self, Box<Diagnostic>> {
        let SourceProject {
            mut config,
            source,
            script_bytecode,
            job_sources,
            script_modules,
            script_module_bytecode,
            scene,
            seed,
            restored_save,
            host_data,
            viewport_aspect,
            viewport_size,
            viewport_safe_area,
            data_assets,
            data,
            asset_catalog,
            error_policy,
            image_groups,
            image_streams,
            image_group_host,
        } = project;
        let modules = source_modules(script_modules, script_module_bytecode)?;
        let data_assets = crate::data_assets::DataAssets::new(data_assets, data)?;
        let paths = memory_paths(&mut config);
        let world = Rc::new(RefCell::new(World::default()));
        if let Some(scene) = scene {
            world.borrow_mut().load_scene_data(scene)?;
        }
        let viewport_aspect = if let Some([width, height]) = viewport_size {
            world
                .borrow_mut()
                .projection
                .set_viewport(width, height)
                .map_err(|e| Box::new(Diagnostic::error("PROJECTED_VIEWPORT_INVALID", "Invalid physical viewport", e)))?;
            Some(width as f64 / height as f64)
        } else {
            viewport_aspect
        };
        Self::with_world(
            config,
            paths,
            world,
            Some(source),
            script_bytecode,
            Some(modules),
            seed,
            Beginning { save: restored_save, host_data: start_host_data(host_data)? },
            (viewport_aspect, viewport_safe_area),
            Some(job_sources),
            data_assets,
            asset_catalog,
            error_policy,
            (crate::ImagePreloadDeclarations { groups: image_groups, streams: image_streams }, image_group_host),
        )
    }
}

/// Script modules arrive as source or as bytecode, never both, and within
/// the module limit.
fn source_modules(
    script_modules: BTreeMap<String, String>,
    script_module_bytecode: BTreeMap<String, Vec<u8>>,
) -> Result<ScriptModules, Box<Diagnostic>> {
    let module_count = script_modules.len().max(script_module_bytecode.len());
    if module_count > MAX_SCRIPT_MODULES {
        return Err(Box::new(Diagnostic::error(
            "SCRIPT_MODULE_LIMIT",
            "Too many script modules",
            format!("{module_count} modules exceed the limit of {MAX_SCRIPT_MODULES}."),
        )));
    }
    match (script_modules.is_empty(), script_module_bytecode.is_empty()) {
        (_, true) => Ok(ScriptModules::Source(Rc::new(script_modules))),
        (true, false) => Ok(ScriptModules::Bytecode(Rc::new(script_module_bytecode))),
        (false, false) => Err(Box::new(Diagnostic::error(
            "SCRIPT_MODULE_CONFLICT",
            "Modules declared twice",
            "Declare either script_modules or script_module_bytecode.",
        ))),
    }
}

/// The paths of a project that lives in memory; the entry script defaults to
/// `main.luau`.
fn memory_paths(config: &mut ProjectConfig) -> ProjectPaths {
    let script_name = if config.entry_script.is_empty() { "main.luau".to_string() } else { config.entry_script.clone() };
    config.entry_script = script_name.clone();
    ProjectPaths {
        root: PathBuf::from("<memory>"),
        config: PathBuf::from("<memory>/project.unone.json"),
        entry_script: PathBuf::from(script_name),
        main_scene: None,
        test_files: Vec::new(),
        bundle_manifest: None,
        asset_manifest: None,
    }
}

/// A file-backed project reads its on-demand data from the project folder.
#[cfg(feature = "dev-tools")]
fn read_deferred_data_from(data_assets: &RefCell<crate::data_assets::DataAssets>, root: PathBuf) {
    data_assets.borrow_mut().reader.0 = Some(Box::new(move |source| {
        let file = crate::project_files::resolve_project_path(&root, source).map_err(|e| e.explanation)?;
        std::fs::read(file).map_err(|e| e.to_string())
    }));
}
