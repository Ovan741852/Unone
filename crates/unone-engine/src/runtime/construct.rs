//! Building a runtime: its shared cells, the checks a project's declarations
//! must pass in this build, the VM with the Engine API, job modules, and the
//! first load of the script.

use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

use super::{
    ApiState, DeterministicRng, EngineRuntime, InputState, SaveState, Script, ScriptModules, build_api, determinism,
    script_diagnostic, spatial, sprite_resources, ui_viewport::UiViewportState,
};
#[cfg(feature = "jobs")]
use super::jobs;
#[cfg(feature = "preview-tools")]
use super::preview;
use crate::{
    diagnostics::Diagnostic,
    performance::{FrameCounts, PerformanceCollector},
    project::{ProjectConfig, ProjectPaths},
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
        restored_save: Option<serde_json::Value>,
        data_assets: crate::data_assets::DataAssets,
        asset_catalog: Vec<crate::AssetCatalogEntry>,
        error_policy: crate::ErrorPolicy,
        (image_groups, image_group_host): (crate::ImagePreloadDeclarations, bool),
    ) -> Result<Self, Box<Diagnostic>> {
        let errors = Rc::new(RefCell::new(crate::error_policy::ErrorState::new(error_policy)));
        let data_assets = Rc::new(RefCell::new(data_assets));
        #[cfg(feature="dev-tools")]
        if file_backed && !data_assets.borrow().deferred.is_empty() {
            let root=paths.root.clone();
            data_assets.borrow_mut().reader.0=Some(Box::new(move |source| {
                let file=crate::project::resolve_project_path(&root,source).map_err(|e|e.explanation)?;
                std::fs::read(file).map_err(|e|e.to_string())
            }));
        }
        let sprite_resources = Rc::new(RefCell::new(sprite_resources::Registry::new(asset_catalog)
            .map_err(|e| Box::new(script_diagnostic(paths, e)))?));
        let image_groups = Rc::new(RefCell::new(crate::image_groups::Registry::new(image_groups, image_group_host, sprite_resources.borrow().textures())
            .map_err(|e| Box::new(Diagnostic::error("IMAGE_PLAN_INVALID", "Invalid image preload declarations", e)))?));
        let host_time = Rc::new(RefCell::new(crate::host_time::HostTime::new(config.host_time.clone())
            .map_err(|e| Box::new(script_diagnostic(paths, e)))?));
        // A game in design pixels reads the projected viewport, its physical points and scissors scaled.
        world.borrow_mut().projected_design = config.display.and_then(|display| display.design_pixels());
        Ok(ApiState {
            sprite_resources,
            image_groups,
            host_time,
            spatial: Rc::new(RefCell::new(spatial::SpatialJobs::new())),
            runtime_packages: config.runtime_packages.clone(),
            #[cfg(feature = "jobs")]
            jobs: Rc::new(RefCell::new(jobs::Jobs::default())),
            #[cfg(feature = "preview-tools")]
            debug_tools: Rc::new(RefCell::new(preview::DebugTools::default())),
            world: Rc::clone(world),
            input: Rc::new(RefCell::new(InputState::default())),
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
            save_payload: Rc::new(RefCell::new(SaveState::new(restored_save))),
            data_assets,
            script_profile: Rc::new(RefCell::new(crate::performance::ScriptProfile::default())),
            pure_view: Rc::new(std::cell::Cell::new(0)),
            errors,
        })
    }
}

impl Script {
    /// A new VM with the Engine API bound to `cells`, before any script loads.
    fn new(cells: &ApiState, systems: &SystemSettings) -> Result<Self, Box<Diagnostic>> {
        let lua = determinism::new_vm()?;
        let api = build_api(&lua, cells, systems).map_err(|err| {
            Box::new(Diagnostic::error(
                "ENGINE_API_BIND_FAILED",
                "Unable to create the Luau Engine API",
                err.to_string(),
            ))
        })?;
        let placeholder = lua.create_function(|_, _: ()| Ok(())).map_err(|err| {
            Box::new(Diagnostic::error(
                "ENGINE_INIT_FAILED",
                "Unable to initialize the Luau runtime",
                err.to_string(),
            ))
        })?;
        Ok(Script { lua, api, update_fn: placeholder, state_hooks: None })
    }
}

/// Checks what the project declares against this build, and hands the world
/// the declarations it acts on (render pipeline, audio rules).
fn apply_project_config(config: &ProjectConfig, systems: &SystemSettings, world: &Rc<RefCell<World>>) -> Result<(), Box<Diagnostic>> {
    if let Some(pipeline) = &config.render_pipeline {
        pipeline.validate().map_err(|error| {
            Box::new(Diagnostic::error("RENDER_PIPELINE_INVALID", "Invalid render pipeline", error))
        })?;
        world.borrow_mut().render_pipeline = Some(pipeline.clone());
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
        world.borrow_mut().audio.config = audio.clone();
    }
    Ok(())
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
        restored_save: Option<serde_json::Value>,
        (initial_viewport_aspect, initial_safe_area): (Option<f64>, Option<[f64;4]>),
        job_sources: Option<BTreeMap<String, String>>,
        data_assets: crate::data_assets::DataAssets,
        asset_catalog: Vec<crate::AssetCatalogEntry>,
        error_policy: crate::ErrorPolicy,
        image_groups: (crate::ImagePreloadDeclarations, bool),
    ) -> Result<Self, Box<Diagnostic>> {
        let cells = ApiState::new(&config, &paths, &world, script_source.is_none(), seed, restored_save, data_assets,
            asset_catalog, error_policy, image_groups)?;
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

    fn apply_initial_viewport(&mut self, aspect: Option<f64>, insets: Option<[f64;4]>) -> Result<(), Box<Diagnostic>> {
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
            return Err(Box::new(script_diagnostic(
                &self.paths,
                "JOB_MODULES_REQUIRE_JOBS_SYSTEM".into(),
            )));
        }
        if let Some(sources) = job_sources
            && sources.keys().ne(self.config.job_scripts.keys()) {
                return Err(Box::new(script_diagnostic(
                    &self.paths,
                    "JOB_MODULE_SOURCE_MISMATCH".into(),
                )));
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
        let invalid = || {
            Box::new(script_diagnostic(
                &self.paths,
                format!("JOB_MODULE_PATH_INVALID: {path}"),
            ))
        };
        if path.is_empty()
            || !path.ends_with(".luau")
            || path.contains('\\')
            || path.contains(':')
            || path
                .split('/')
                .any(|s| s.is_empty() || s == ".." || s == ".")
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
        std::fs::read_to_string(file).map_err(|e| {
            Box::new(script_diagnostic(
                &self.paths,
                format!("JOB_MODULE_READ_FAILED: {path}: {e}"),
            ))
        })
    }

    /// Loads the script inside the "start" host-time phase, then opens
    /// spatial work and jobs and takes the first observation.
    fn start(&mut self) -> Result<(), Box<Diagnostic>> {
        self.cells.host_time.borrow_mut().begin("start", 0)
            .map_err(|e| Box::new(script_diagnostic(&self.paths, e)))?;
        self.start_script()?;
        self.cells.host_time.borrow_mut().finish()
            .map_err(|e| Box::new(script_diagnostic(&self.paths, e)))?;
        self.cells.loaded();
        self.cache_performance_counts(&self.observe());
        Ok(())
    }
}
