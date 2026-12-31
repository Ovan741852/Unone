//! Building a runtime. A [`Blueprint`] holds everything one is built from,
//! read from a project folder or handed over by a host; `build` then checks
//! what the project declares against this build, makes the shared cells and the
//! VM, registers the job modules and runs the script's `Game.start`.

#[cfg(feature = "dev-tools")]
use std::path::Path;
use std::{collections::BTreeMap, path::PathBuf, rc::Rc};

use super::{
    EngineRuntime, MAX_SCRIPT_MODULES, SourceProject,
    cells::{ApiState, Contents},
    measurements::Measurements,
    script::Script,
    script_diagnostic,
    script_files::ScriptFiles,
    script_load,
    script_modules::ScriptModules,
};
#[cfg(feature = "dev-tools")]
use crate::performance::{StartupPhase, timed};
use crate::{
    data_assets::DataAssets, diagnostics::Diagnostic, performance::StartupCost, project::ProjectConfig, project_paths::ProjectPaths,
    scene::SceneFile, systems::SystemSettings, world::World,
};

/// Everything a runtime is built from, once its project was read.
struct Blueprint {
    config: ProjectConfig,
    paths: ProjectPaths,
    files: ScriptFiles,
    /// The scene, before the declarations the world acts on.
    world: World,
    contents: Contents,
    /// Sources of the declared job modules, when a host read them.
    job_sources: Option<BTreeMap<String, String>>,
    viewport_aspect: Option<f64>,
    viewport_safe_area: Option<[f64; 4]>,
    startup: StartupCost,
}

/// Where a tool begins a project of a folder.
#[cfg(feature = "dev-tools")]
#[derive(Default)]
struct Beginning {
    seed: u64,
    save: Option<serde_json::Value>,
    /// Replaces the project's host-time policy.
    host_time: Option<crate::HostTimeConfig>,
}

#[cfg(feature = "dev-tools")]
impl Blueprint {
    fn of_folder(root: &Path, beginning: Beginning) -> Result<Self, Box<Diagnostic>> {
        // Imported assets' files are brought up to date before anything reads them.
        let mut startup = StartupCost::default();
        let (imported, imports) = timed(|| crate::import::prepare_imports(root));
        startup.set(StartupPhase::Imports, imports);
        imported?;
        let (blueprint, project) = timed(|| Self::read_folder(root, beginning));
        startup.set(StartupPhase::Project, project);
        Ok(Self { startup, ..blueprint? })
    }

    fn read_folder(root: &Path, beginning: Beginning) -> Result<Self, Box<Diagnostic>> {
        let (mut config, paths) = ProjectPaths::discover(root)?;
        if beginning.host_time.is_some() {
            config.host_time = beginning.host_time;
        }
        let mut world = World::default();
        if let Some(scene) = &paths.main_scene {
            world.load_scene(scene)?;
        }
        let (decls, data) = crate::asset::read_data_assets(&paths)?;
        let mut data_assets = DataAssets::new(decls, data)?;
        if !data_assets.on_demand().is_empty() {
            let root = paths.root.clone();
            data_assets.set_reader(move |source| {
                let file = crate::project_paths::resolve_project_path(&root, source).map_err(|e| e.explanation)?;
                std::fs::read(file).map(crate::DataFile::new).map_err(|e| e.to_string())
            });
        }
        let contents = Contents {
            seed: beginning.seed,
            save: beginning.save,
            data_assets,
            asset_catalog: crate::asset::read_catalog(&paths)?,
            error_policy: crate::ErrorPolicy::strict(),
            image_groups: crate::image_preload_declarations(&paths.root)?,
            // Tools validate requests against the plan, but no host holds the images.
            image_group_host: false,
            ..Contents::default()
        };
        Ok(Self {
            config,
            paths,
            files: ScriptFiles::in_folder(),
            world,
            contents,
            job_sources: None,
            viewport_aspect: None,
            viewport_safe_area: None,
            startup: StartupCost::default(),
        })
    }
}

impl Blueprint {
    fn of_source(project: SourceProject) -> Result<Self, Box<Diagnostic>> {
        let mut config = project.config;
        let modules = source_modules(project.script_modules, project.script_module_bytecode)?;
        let data_assets = DataAssets::new(project.data_assets, project.data)?;
        let paths = memory_paths(&mut config);
        let mut world = World::default();
        if let Some(scene) = project.scene {
            world.load_scene_data(scene)?;
        }
        let mut viewport_aspect = project.viewport_aspect;
        if let Some([width, height]) = project.viewport_size {
            world
                .projection
                .set_viewport(width, height)
                .map_err(|e| Box::new(Diagnostic::error("PROJECTED_VIEWPORT_INVALID", "Invalid physical viewport", e)))?;
            viewport_aspect = Some(width as f64 / height as f64);
        }
        Ok(Self {
            config,
            paths,
            files: ScriptFiles::handed_over(project.source, project.script_bytecode, modules),
            world,
            contents: Contents {
                seed: project.seed,
                save: project.restored_save,
                host_data: start_host_data(project.host_data)?,
                data_assets,
                asset_catalog: project.asset_catalog,
                error_policy: project.error_policy,
                image_groups: crate::ImagePreloadDeclarations { groups: project.image_groups, streams: project.image_streams },
                image_group_host: project.image_group_host,
            },
            job_sources: Some(project.job_sources),
            viewport_aspect,
            viewport_safe_area: project.viewport_safe_area,
            startup: StartupCost::default(),
        })
    }

    fn build(self) -> Result<EngineRuntime, Box<Diagnostic>> {
        let Self { config, paths, mut files, world, contents, job_sources, viewport_aspect, viewport_safe_area, mut startup } = self;
        let cells = ApiState::new(&config, &paths, world, contents)?;
        let systems = SystemSettings::from_config(&config)?;
        systems.validate_compiled()?;
        apply_project_config(&config, &systems, &mut cells.world.borrow_mut())?;
        let mut script = Script::new(&cells, &systems, &config)?;
        if let Some(aspect) = viewport_aspect {
            cells.ui_viewport.borrow_mut().set_aspect(aspect)?;
        }
        if let Some(insets) = viewport_safe_area {
            cells.ui_viewport.borrow_mut().set_insets(insets)?;
        }
        register_job_modules((&config, &paths), &systems, &cells, job_sources.as_ref())?;
        let failed = |message: String| Box::new(script_diagnostic(&paths, message));
        cells.host_time.borrow_mut().begin("start", 0).map_err(failed)?;
        script_load::first_load(&mut script, &mut files, (&config, &paths), &mut startup)?;
        cells.host_time.borrow_mut().finish().map_err(failed)?;
        cells.loaded();
        let mut runtime = EngineRuntime {
            cells,
            config,
            paths,
            systems,
            script,
            #[cfg(feature = "dev-tools")]
            files,
            measurements: Measurements::new(startup),
        };
        runtime.measurements.count(&runtime.observe());
        Ok(runtime)
    }
}

/// Checks what the project declares against this build, and hands the world
/// the declarations it acts on (render pipeline, particle limits, audio rules).
fn apply_project_config(config: &ProjectConfig, systems: &SystemSettings, world: &mut World) -> Result<(), Box<Diagnostic>> {
    if let Some(pipeline) = &config.render_pipeline {
        pipeline.validate().map_err(|error| Box::new(Diagnostic::error("RENDER_PIPELINE_INVALID", "Invalid render pipeline", error)))?;
        world.render_pipeline = Some(pipeline.clone());
    }
    if let Some(settings) = config.fx {
        world.fx.set_settings(settings);
    }
    if let Some(limits) = config.particles {
        world.particles.set_limits(limits);
    }
    crate::runtime_packages::validate_runtime_packages(&config.runtime_packages, systems)?;
    #[cfg(feature = "physics3d")]
    if world.physics3d.is_some() && !systems.is_enabled("physics3d") {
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
        world.audio.set_config(audio.clone());
    }
    Ok(())
}

/// Job modules need the jobs system; host-provided sources must name
/// exactly the declared modules. Without the jobs feature nothing registers.
#[cfg_attr(not(feature = "jobs"), allow(unused_variables))]
fn register_job_modules(
    (config, paths): (&ProjectConfig, &ProjectPaths),
    systems: &SystemSettings,
    cells: &ApiState,
    sources: Option<&BTreeMap<String, String>>,
) -> Result<(), Box<Diagnostic>> {
    let failed = |message: String| Box::new(script_diagnostic(paths, message));
    if !config.job_scripts.is_empty() && !systems.is_enabled("jobs") {
        return Err(failed("JOB_MODULES_REQUIRE_JOBS_SYSTEM".into()));
    }
    if sources.is_some_and(|sources| sources.keys().ne(config.job_scripts.keys())) {
        return Err(failed("JOB_MODULE_SOURCE_MISMATCH".into()));
    }
    #[cfg(feature = "jobs")]
    for (id, path) in &config.job_scripts {
        let source = job_module_source(&paths.root, id, path, sources).map_err(failed)?;
        cells.jobs.borrow_mut().register_file(id.clone(), source, path.clone()).map_err(failed)?;
    }
    Ok(())
}

/// A job module's source: the host's copy, or the project file, which
/// must be a `.luau` path inside the project root.
#[cfg(feature = "jobs")]
fn job_module_source(root: &std::path::Path, id: &str, path: &str, sources: Option<&BTreeMap<String, String>>) -> Result<String, String> {
    let invalid = || format!("JOB_MODULE_PATH_INVALID: {path}");
    if path.is_empty()
        || !path.ends_with(".luau")
        || path.contains('\\')
        || path.contains(':')
        || path.split('/').any(|s| s.is_empty() || s == ".." || s == ".")
    {
        return Err(invalid());
    }
    if let Some(sources) = sources {
        return Ok(sources[id].clone());
    }
    let root = root.canonicalize().map_err(|_| invalid())?;
    let file = root.join(path).canonicalize().map_err(|_| invalid())?;
    if !file.starts_with(&root) {
        return Err(invalid());
    }
    std::fs::read_to_string(file).map_err(|e| format!("JOB_MODULE_READ_FAILED: {path}: {e}"))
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
    if config.entry_script.is_empty() {
        config.entry_script = "main.luau".to_string();
    }
    ProjectPaths {
        root: PathBuf::from("<memory>"),
        config: PathBuf::from("<memory>/project.unone.json"),
        entry_script: PathBuf::from(&config.entry_script),
        main_scene: None,
        test_files: Vec::new(),
        bundle_manifest: None,
        asset_manifest: None,
    }
}

#[cfg(feature = "dev-tools")]
impl EngineRuntime {
    pub fn load(project_root: impl AsRef<Path>) -> Result<Self, Box<Diagnostic>> {
        Self::load_with_seed(project_root, 42)
    }

    pub fn load_with_seed(project_root: impl AsRef<Path>, seed: u64) -> Result<Self, Box<Diagnostic>> {
        Self::load_with_seed_and_save(project_root, seed, None)
    }

    /// Load a project with a host-provided save payload already restored.
    ///
    /// The payload is visible to `api.save.get()` inside `Game.start`, so a game
    /// can rebuild its state before the first frame instead of detecting the
    /// restore on its first update.
    pub fn load_with_seed_and_save(
        project_root: impl AsRef<Path>,
        seed: u64,
        restored_save: Option<serde_json::Value>,
    ) -> Result<Self, Box<Diagnostic>> {
        Self::load_with_seed_save_and_host_time(project_root, seed, restored_save, None)
    }

    /// Load with `policy` as the project's host time, overriding project.host_time
    /// before Game.start, including file-backed scenes and jobs.
    pub fn load_with_host_time(project_root: impl AsRef<Path>, seed: u64, policy: crate::HostTimeConfig) -> Result<Self, Box<Diagnostic>> {
        Self::load_with_seed_save_and_host_time(project_root, seed, None, Some(policy))
    }

    /// As `load_with_seed_and_save`, with `host_time` (when given) replacing
    /// the project's host-time policy before `Game.start`.
    pub fn load_with_seed_save_and_host_time(
        project_root: impl AsRef<Path>,
        seed: u64,
        save: Option<serde_json::Value>,
        host_time: Option<crate::HostTimeConfig>,
    ) -> Result<Self, Box<Diagnostic>> {
        Blueprint::of_folder(project_root.as_ref(), Beginning { seed, save, host_time })?.build()
    }
}

impl EngineRuntime {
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
        Self::load_source_project(SourceProject {
            config: ProjectConfig { name: project_name.into(), entry_script: script_name.into(), ..ProjectConfig::default() },
            source: source.into(),
            scene,
            seed,
            ..SourceProject::default()
        })
    }

    /// Load the canonical ProjectConfig and separately resolved source bytes.
    /// Host and disk loading are built the same way from here on.
    pub fn load_source_project(project: SourceProject) -> Result<Self, Box<Diagnostic>> {
        Blueprint::of_source(project)?.build()
    }
}
