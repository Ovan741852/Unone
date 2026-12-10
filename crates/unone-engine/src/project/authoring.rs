use super::*;
use crate::diagnostics::{ActionSuggestion, Diagnostic, EngineResult};
use std::{fs, path::Path};

mod init;
mod root;
mod starter;

pub use init::init;
#[cfg(test)]
use init::{InitFileWriter, init_with_writer};
#[cfg(test)]
use starter::{init_artifacts, json_bytes};

/// Resolve a project-relative path without allowing lexical traversal or
/// symlinks to escape the project root.
///
/// Project paths use `/` as their portable separator. The final component may
/// be missing so callers can report a useful missing-file diagnostic; every
/// existing target or ancestor is still checked canonically.
pub(crate) fn resolve_project_path(
    root: &Path,
    relative: &str,
) -> Result<PathBuf, Box<Diagnostic>> {
    check_relative_syntax(relative)?;
    let canonical_root = fs::canonicalize(root).map_err(|error| {
        Box::new(Diagnostic::error(
            "PROJECT_ROOT_INVALID",
            "Could not resolve the project root",
            format!("{}: {}", root.display(), error),
        ))
    })?;
    let candidate = canonical_root.join(relative);
    let canonical_existing = canonical_existing(&candidate, relative)?;
    if !canonical_existing.starts_with(&canonical_root) {
        return Err(Box::new(Diagnostic::error(
            "PROJECT_PATH_OUTSIDE_PROJECT",
            "Project path escapes the project root through a symlink",
            format!(
                "'{relative}' resolves to '{}', outside project root '{}'.",
                canonical_existing.display(),
                canonical_root.display()
            ),
        )));
    }

    Ok(candidate)
}

/// Rejects a path that is blank, absolute, a drive path or has backslashes,
/// and any blank, `.`, `..` or drive-marked component.
fn check_relative_syntax(relative: &str) -> Result<(), Box<Diagnostic>> {
    if relative.trim().is_empty()
        || relative.contains('\\')
        || relative.contains('\0')
        || relative.starts_with('/')
        || relative.starts_with("//")
        || relative.as_bytes().get(1) == Some(&b':')
    {
        return Err(Box::new(Diagnostic::error(
            "PROJECT_PATH_OUTSIDE_PROJECT",
            "Project path is not a safe relative path",
            format!(
                "'{relative}' must use a project-relative forward-slash path; it cannot be absolute, a drive path, or contain backslashes."
            ),
        )));
    }

    for component in relative.split('/') {
        if component.is_empty() || component == "." || component == ".." {
            return Err(Box::new(Diagnostic::error(
                "PROJECT_PATH_OUTSIDE_PROJECT",
                "Project path escapes the project root",
                format!(
                    "'{relative}' contains a blank, current-directory, or parent path component; only explicit project-relative paths are accepted."
                ),
            )));
        }
        if component.contains(':') {
            return Err(Box::new(Diagnostic::error(
                "PROJECT_PATH_OUTSIDE_PROJECT",
                "Project path is not a portable relative path",
                format!("'{relative}' contains an invalid drive or URL marker."),
            )));
        }
    }
    Ok(())
}

/// The canonical form of the nearest ancestor of `candidate` that exists
/// (it may be `candidate` itself).
fn canonical_existing(candidate: &Path, relative: &str) -> Result<PathBuf, Box<Diagnostic>> {
    let mut existing = candidate;
    loop {
        match fs::symlink_metadata(existing) {
            Ok(_) => break fs::canonicalize(existing),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                existing = existing.parent().ok_or_else(|| {
                    Box::new(Diagnostic::error(
                        "PROJECT_PATH_INVALID",
                        "Could not resolve the project path",
                        format!("'{relative}' has no existing parent directory to inspect."),
                    ))
                })?;
            }
            Err(error) => {
                return Err(Box::new(Diagnostic::error(
                    "PROJECT_PATH_RESOLVE_FAILED",
                    "Could not resolve the project path",
                    format!("{}: {}", existing.display(), error),
                )));
            }
        }
    }
    .map_err(|error| {
        Box::new(Diagnostic::error(
            "PROJECT_PATH_RESOLVE_FAILED",
            "Could not resolve the project path",
            format!("{}: {}", existing.display(), error),
        ))
    })
}

impl ProjectPaths {
    pub fn discover(root: impl AsRef<Path>) -> Result<(ProjectConfig, Self), Box<Diagnostic>> {
        let root = fs::canonicalize(root.as_ref()).map_err(|error| {
            Box::new(Diagnostic::error(
                "PROJECT_ROOT_NOT_FOUND",
                "Unone project root was not found",
                format!("{}: {}", root.as_ref().display(), error),
            ))
        })?;
        let config_path = resolve_project_path(&root, "project.unone.json")?;
        let text = fs::read_to_string(&config_path).map_err(|err| {
            Box::new(Diagnostic::error(
                "PROJECT_CONFIG_NOT_FOUND",
                "Unone project configuration was not found",
                format!("Could not read {}: {}", config_path.display(), err),
            ))
        })?;
        let config: ProjectConfig = serde_json::from_str(&text).map_err(|err| {
            Box::new(Diagnostic::error(
                "PROJECT_CONFIG_INVALID",
                "Unone project configuration is not valid JSON",
                format!("{}: {}", config_path.display(), err),
            ))
        })?;
        crate::input_actions::validate_declared(&config)?;
        crate::performance_targets::validate(config.performance.as_ref())?;
        let entry_script = resolve_project_path(&root, &config.entry_script)?;
        let main_scene = config
            .main_scene
            .as_deref()
            .map(|path| resolve_project_path(&root, path))
            .transpose()?;
        let test_files = config
            .test_files
            .iter()
            .map(|path| resolve_project_path(&root, path))
            .collect::<Result<Vec<_>, _>>()?;
        let asset_manifest = config
            .asset_manifest
            .as_deref()
            .map(|path| resolve_project_path(&root, path))
            .transpose()?;
        let bundle_manifest = config
            .bundle_manifest
            .as_deref()
            .map(|path| resolve_project_path(&root, path))
            .transpose()?;
        Ok((
            config,
            Self {
                root,
                config: config_path,
                entry_script,
                main_scene,
                test_files,
                bundle_manifest,
                asset_manifest,
            },
        ))
    }
}

pub fn inspect(project_root: impl AsRef<Path>) -> EngineResult<ProjectInspectReport> {
    let (config, paths) = match ProjectPaths::discover(project_root) {
        Ok(value) => value,
        Err(diagnostic) => return EngineResult::failure(*diagnostic),
    };
    let report = ProjectInspectReport {
        project: config.name,
        root: paths.root.display().to_string(),
        config: file_status(&paths.config),
        entry_script: file_status(&paths.entry_script),
        main_scene: paths.main_scene.as_deref().map(file_status),
        test_files: paths
            .test_files
            .iter()
            .map(|path| file_status(path))
            .collect(),
        bundle_manifest: paths.bundle_manifest.as_deref().map(file_status),
        asset_manifest: paths.asset_manifest.as_deref().map(file_status),
    };
    let mut result = EngineResult::success(report);
    if let Some(report) = &result.value {
        let mut missing = Vec::new();
        if !report.entry_script.exists {
            missing.push(report.entry_script.path.clone());
        }
        if let Some(scene) = &report.main_scene
            && !scene.exists
        {
            missing.push(scene.path.clone());
        }
        missing.extend(
            report
                .test_files
                .iter()
                .filter(|file| !file.exists)
                .map(|file| file.path.clone()),
        );
        if let Some(bundle) = &report.bundle_manifest
            && !bundle.exists
        {
            missing.push(bundle.path.clone());
        }
        if let Some(assets) = &report.asset_manifest
            && !assets.exists
        {
            missing.push(assets.path.clone());
        }
        if !missing.is_empty() {
            result.diagnostics.push(Diagnostic::warning(
                "PROJECT_FILES_MISSING",
                "The project declares files that do not exist",
                "The configuration is readable, but an entrypoint, scene, test, asset manifest, or bundle manifest is missing; fix the path or create the file next.",
            ));
            if let Some(diagnostic) = result.diagnostics.last_mut() {
                diagnostic.facts = serde_json::json!({"missing": missing});
            }
        }
    }
    result
}

fn file_status(path: &Path) -> ProjectFileStatus {
    ProjectFileStatus {
        path: path.display().to_string(),
        exists: path.is_file(),
    }
}

fn path_string(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use std::{
        collections::BTreeMap,
        fs::{self, OpenOptions},
        io::{self, Write},
        path::Path,
    };

    use tempfile::tempdir;

    use super::{
        InitFileWriter, TestAssertion, TestSpec, init, inspect, path_string, resolve_project_path,
    };

    #[test]
    fn init_creates_official_player_starter_and_structured_actions() {
        let directory = tempdir().expect("temp project directory");
        let result = init(directory.path(), "ai-smoke");
        assert!(result.ok, "{:?}", result.diagnostics);
        let report = result.value.expect("init report");
        assert_eq!(report.project, "ai-smoke");
        assert_eq!(
            report.root,
            path_string(&fs::canonicalize(directory.path()).unwrap())
        );
        assert_eq!(
            report
                .files
                .iter()
                .map(|file| (file.path.as_str(), file.role.as_str()))
                .collect::<Vec<_>>(),
            vec![
                ("AGENTS.md", "authoring_instructions"),
                ("player.presentation.json", "player_presentation"),
                ("project.unone.json", "project_config"),
                ("scenes/main.scene.json", "main_scene"),
                ("scripts/main.luau", "entry_script"),
                ("tests/bootstrap-idle.test.json", "bootstrap_idle_test"),
                ("tests/bootstrap-input.test.json", "bootstrap_input_test"),
            ]
        );
        assert_eq!(report.workflow_scope, "new_unmodified_scaffold");
        assert_eq!(report.suggested_next_actions.len(), 6);
        assert_eq!(report.suggested_next_actions[0].executable, "game");
        assert_eq!(
            report.suggested_next_actions[0].argv,
            vec![
                "--project".to_string(),
                report.root.clone(),
                "--json".to_string(),
                "verify".to_string()
            ]
        );
        assert_eq!(
            report.suggested_next_actions[0].prerequisites,
            Vec::<usize>::new()
        );
        assert!(report.suggested_next_actions[1].prerequisites.is_empty());
        assert!(report.suggested_next_actions[2].prerequisites.is_empty());
        assert_eq!(report.suggested_next_actions[4].prerequisites, vec![0]);
        assert_eq!(report.suggested_next_actions[5].prerequisites, vec![0, 4]);
        assert_eq!(report.suggested_next_actions[5].argv[3..7], ["project", "prepare", "--target", "web"]);
        assert!(
            result
                .effects
                .iter()
                .any(|effect| effect.contains("created_file:"))
        );

        let config: super::ProjectConfig = serde_json::from_str(
            &fs::read_to_string(directory.path().join("project.unone.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(config.entry_script, "scripts/main.luau");
        assert_eq!(config.systems.get("particle"), Some(&true));
        let presentation: serde_json::Value = serde_json::from_slice(&fs::read(directory.path().join("player.presentation.json")).unwrap()).unwrap();
        assert_eq!(presentation["renderer_mode"], "official");
        assert_eq!(presentation["bloom"], true);
        let instructions = fs::read_to_string(directory.path().join("AGENTS.md")).unwrap();
        assert!(instructions.contains("explicitly selected extension"));
        assert!(instructions.contains("api.shader"));
        assert_eq!(config.main_scene.as_deref(), Some("scenes/main.scene.json"));
        assert_eq!(
            config.test_files,
            vec![
                "tests/bootstrap-idle.test.json".to_string(),
                "tests/bootstrap-input.test.json".to_string(),
            ]
        );

        let script = fs::read_to_string(directory.path().join("scripts/main.luau")).unwrap();
        assert!(script.starts_with("--!strict\n"));
        assert!(script.contains("export type EngineApi"));
        assert!(script.contains(&crate::api_typings_block()));
        assert!(script.contains("api.input.isDown(\"Right\")"));
        assert!(script.contains("position.x += dt"));
        assert!(script.contains("api.particle.play(\"starter_sparks\""));

        let scene: serde_json::Value = serde_json::from_str(
            &fs::read_to_string(directory.path().join("scenes/main.scene.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(scene["entities"][0]["id"], "example");
        let definition: crate::ParticleDefinition = serde_json::from_value(scene["particle_effects"]["starter_sparks"].clone()).unwrap();
        definition.validate().unwrap();
        assert_eq!(
            scene["entities"][0]["transform"],
            serde_json::json!({"x": 0.0, "y": 0.0})
        );
        assert!(scene["entities"][0].get("rigidbody").is_none());
        assert!(scene["entities"][0].get("sprite").is_none());
        assert!(scene["entities"][0].get("asset").is_none());

        let idle: TestSpec = serde_json::from_str(
            &fs::read_to_string(directory.path().join("tests/bootstrap-idle.test.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(idle.frames, 60);
        assert_eq!(idle.seed, 42);
        assert!(idle.input.is_empty());
        assert_eq!(idle.assertions.len(), 2);
        assert!(
            idle.assertions
                .iter()
                .all(|assertion| assertion.validate().is_ok())
        );

        let input: TestSpec = serde_json::from_str(
            &fs::read_to_string(directory.path().join("tests/bootstrap-input.test.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(input.frames, 60);
        assert_eq!(input.seed, 42);
        assert_eq!(input.input.get("Right"), Some(&true));
        assert_eq!(input.assertions.len(), 2);
        assert!(
            input
                .assertions
                .iter()
                .all(|assertion| assertion.validate().is_ok())
        );

        let inspected = inspect(directory.path());
        assert!(inspected.ok, "{:?}", inspected.diagnostics);
        let report = inspected.value.expect("inspect report");
        assert!(report.entry_script.exists);
        assert!(report.main_scene.expect("main scene").exists);
        assert_eq!(report.test_files.len(), 2);
        assert!(report.test_files.iter().all(|file| file.exists));
    }

    #[test]
    fn starter_declares_its_minimal_optional_needs_and_supports_typed_ui() {
        let directory=tempdir().unwrap();
        assert!(init(directory.path(),"minimal-starter").ok);
        let (mut config,paths)=crate::ProjectPaths::discover(directory.path()).unwrap();
        for system in crate::systems::search("") {
            if system.optional {
                assert_eq!(config.systems.get(&system.id),Some(&matches!(system.id.as_str(),"camera2d"|"ui"|"particle")),"{}",system.id);
            } else {
                assert!(!config.systems.contains_key(&system.id),"required core stays implicit: {}",system.id);
            }
        }
        let settings=crate::SystemSettings::from_config(&config).unwrap();
        assert_eq!(settings.enabled_ids(),["camera2d","input","observation","particle","ui","world"]);
        // The new starter policy must not change undeclared legacy projects.
        let legacy=crate::SystemSettings::from_config(&crate::ProjectConfig::default()).unwrap();
        assert_eq!(legacy,crate::SystemSettings::default());
        for system in ["camera3d","physics2d","save","random","audio"] {assert!(legacy.is_enabled(system));}

        // An ordinary typed UI can be added without requesting unrelated
        // physics, save or 3D features from a minimal official SDK runtime.
        config.runtime_packages=crate::compiled_runtime_packages(&settings);
        fs::write(&paths.config,serde_json::to_vec_pretty(&config).unwrap()).unwrap();
        let source=fs::read_to_string(&paths.entry_script).unwrap()
            .replace("function Game.start(api: EngineApi)",r#"function Game.start(api: EngineApi)
    local ui=api.ui.components.create()
    api.ui.setRoot({kind="screen",id="screen",node="starter-ui",children={
        ui.button({id="continue",text="Continue",action="Continue",rect={x=10,y=10,width=40,height=12}})
    }})"#)
            .replace("function Game.update(api: EngineApi, dt: number)",r#"function Game.update(api: EngineApi, dt: number)
    api.observation.set("activated",api.input.wasPressed("Continue"))"#);
        fs::write(&paths.entry_script,source).unwrap();
        let mut runtime=crate::EngineRuntime::load(directory.path()).unwrap();
        assert!(runtime.observe().ui.is_some());
        assert!(!runtime.observe().particles.is_empty());
        runtime.set_input("Continue",true);
        runtime.tick().unwrap();
        assert_eq!(runtime.semantic_observations()["activated"],true);
        runtime.tick().unwrap();
        assert_eq!(runtime.semantic_observations()["activated"],false);
        let instructions=fs::read_to_string(directory.path().join("AGENTS.md")).unwrap();
        for expected in ["camera2d, ui and particle","ui.components.create","wasPressed(action)","--update-script scripts/main.luau","game find","render_pipeline"] {assert!(instructions.contains(expected),"missing {expected}");}
    }

    #[test]
    fn generated_bootstrap_tests_run_and_wrong_movement_amount_fails() {
        let directory = tempdir().expect("temp project directory");
        assert!(init(directory.path(), "runtime-smoke").ok);

        let runtime = crate::runtime::EngineRuntime::load_with_seed(directory.path(), 42)
            .expect("starter loads through the engine runtime");
        let snapshot = runtime.observe();
        assert!(!snapshot.particles.is_empty(), "declarative starter effect is played by the engine");
        assert!(snapshot.particle_effects.contains_key("starter_sparks"));

        let tests = crate::runtime::EngineRuntime::run_tests(directory.path());
        assert!(tests.ok, "{:?}", tests.diagnostics);
        let suite = tests.value.expect("test suite report");
        assert!(suite.passed, "{:?}", suite.cases);
        assert_eq!(suite.cases.len(), 2);

        let input_path = directory.path().join("tests/bootstrap-input.test.json");
        let original = fs::read(&input_path).unwrap();
        let mut changed: serde_json::Value = serde_json::from_slice(&original).unwrap();
        changed["assertions"][0]["equals"] = serde_json::json!(2.0);
        fs::write(&input_path, super::json_bytes(changed)).unwrap();

        let failed = crate::runtime::EngineRuntime::run_tests(directory.path());
        assert!(failed.ok, "test execution itself should complete");
        assert!(!failed.value.expect("failed assertion suite").passed);

        fs::write(input_path, original).unwrap();
    }

    #[test]
    fn init_rejects_empty_name_nonempty_root_and_repeat_without_mutation() {
        let directory = tempdir().expect("temp project directory");
        let empty_root = directory.path().join("empty-name");
        let empty_name = init(&empty_root, " \t");
        assert!(!empty_name.ok);
        assert_eq!(empty_name.diagnostics[0].code, "PROJECT_INIT_NAME_INVALID");
        assert!(empty_name.effects.is_empty());
        assert!(!empty_root.exists());
        assert_eq!(empty_name.diagnostics[0].facts["phase"], "preflight");
        assert!(empty_name.diagnostics[0].facts["root"].is_null());
        assert_eq!(
            empty_name.diagnostics[0].facts["failed_path"],
            serde_json::json!(path_string(&empty_root))
        );

        let nonempty_root = directory.path().join("nonempty");
        fs::create_dir(&nonempty_root).unwrap();
        fs::write(nonempty_root.join(".git"), b"sentinel").unwrap();
        let before = snapshot_tree(&nonempty_root);
        let nonempty = init(&nonempty_root, "should-not-overwrite");
        assert!(!nonempty.ok);
        assert_eq!(nonempty.diagnostics[0].code, "PROJECT_ALREADY_EXISTS");
        assert!(nonempty.effects.is_empty());
        assert_eq!(snapshot_tree(&nonempty_root), before);
        assert_eq!(nonempty.diagnostics[0].facts["phase"], "preflight");
        assert!(
            nonempty.diagnostics[0].facts["created_files"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        assert!(
            nonempty.diagnostics[0].facts["created_directories"]
                .as_array()
                .unwrap()
                .is_empty()
        );

        let created_root = directory.path().join("created");
        assert!(init(&created_root, "repeat").ok);
        let created_before = snapshot_tree(&created_root);
        let repeated = init(&created_root, "different-name");
        assert!(!repeated.ok);
        assert_eq!(repeated.diagnostics[0].code, "PROJECT_ALREADY_EXISTS");
        assert!(repeated.effects.is_empty());
        assert_eq!(snapshot_tree(&created_root), created_before);
    }

    #[test]
    fn init_rejects_parent_component_but_accepts_dot_and_unicode_paths() {
        let directory = tempdir().expect("temp project directory");
        let escaped = directory
            .path()
            .join("..")
            .join("unone-init-parent-component-must-not-exist");
        assert!(!escaped.exists());
        let escaped_result = init(&escaped, "escaped");
        assert!(!escaped_result.ok);
        assert_eq!(escaped_result.diagnostics[0].code, "PROJECT_ROOT_INVALID");
        assert!(escaped_result.effects.is_empty());
        assert!(escaped_result.diagnostics[0].facts["root"].is_null());
        assert_eq!(
            escaped_result.diagnostics[0].facts["failed_path"],
            serde_json::json!(path_string(&escaped))
        );
        assert!(!escaped.exists());

        let dot_root = directory.path().join(".").join("dot-project");
        let dot_result = init(&dot_root, "dot-project");
        assert!(dot_result.ok, "{:?}", dot_result.diagnostics);
        assert_eq!(
            dot_result.value.unwrap().root,
            path_string(&fs::canonicalize(directory.path().join("dot-project")).unwrap())
        );

        let unicode_root = directory.path().join("空 白-project");
        let unicode_result = init(&unicode_root, "unicode-project");
        assert!(unicode_result.ok, "{:?}", unicode_result.diagnostics);
        assert!(unicode_root.join("project.unone.json").is_file());
    }

    #[test]
    fn init_rejects_a_file_as_root_without_touching_it() {
        let directory = tempdir().expect("temp project directory");
        let file_root = directory.path().join("root-file");
        fs::write(&file_root, b"unchanged").unwrap();
        let before = fs::read(&file_root).unwrap();

        let result = init(&file_root, "file-root");
        assert!(!result.ok);
        assert_eq!(result.diagnostics[0].code, "PROJECT_ROOT_INVALID");
        assert!(result.effects.is_empty());
        assert_eq!(fs::read(&file_root).unwrap(), before);
        assert_eq!(result.diagnostics[0].facts["phase"], "preflight");
        assert!(
            result.diagnostics[0].facts["created_files"]
                .as_array()
                .unwrap()
                .is_empty()
        );
    }

    #[cfg(unix)]
    #[test]
    fn init_rejects_symlink_and_dangling_link_roots_and_ancestors() {
        use std::os::unix::fs::symlink;

        let directory = tempdir().expect("temp project directory");
        let outside = tempdir().expect("outside directory");
        let linked = directory.path().join("linked");
        symlink(outside.path(), &linked).expect("create linked directory");
        let before = snapshot_tree(directory.path());

        let linked_root = init(linked.join("new-project"), "linked");
        assert!(!linked_root.ok);
        assert_eq!(linked_root.diagnostics[0].code, "PROJECT_ROOT_INVALID");
        assert!(linked_root.effects.is_empty());
        assert_eq!(snapshot_tree(directory.path()), before);

        let dangling = directory.path().join("dangling");
        symlink(directory.path().join("not-created"), &dangling).expect("create dangling link");
        let dangling_root = init(&dangling, "dangling");
        assert!(!dangling_root.ok);
        assert_eq!(dangling_root.diagnostics[0].code, "PROJECT_ROOT_INVALID");
        assert!(dangling_root.effects.is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn init_rejects_windows_reparse_roots_and_ancestors() {
        use std::os::windows::fs::symlink_dir;

        let directory = tempdir().expect("temp project directory");
        let outside = tempdir().expect("outside directory");
        let linked = directory.path().join("linked");
        if let Err(error) = symlink_dir(outside.path(), &linked) {
            eprintln!(
                "SKIP init_rejects_windows_reparse_roots_and_ancestors: symlink_dir failed: {error} (kind={:?})",
                error.kind()
            );
            return;
        }
        let before = snapshot_tree(directory.path());

        let linked_root = init(linked.join("new-project"), "linked");
        assert!(!linked_root.ok);
        assert_eq!(linked_root.diagnostics[0].code, "PROJECT_ROOT_INVALID");
        assert!(linked_root.effects.is_empty());
        assert_eq!(snapshot_tree(directory.path()), before);

        let dangling = directory.path().join("dangling");
        symlink_dir(directory.path().join("not-created"), &dangling).expect("create dangling link");
        let dangling_root = init(&dangling, "dangling");
        assert!(!dangling_root.ok);
        assert_eq!(dangling_root.diagnostics[0].code, "PROJECT_ROOT_INVALID");
        assert!(dangling_root.effects.is_empty());
    }

    #[test]
    fn init_create_failure_reports_directories_and_no_files() {
        let directory = tempdir().expect("temp project directory");
        let root = directory.path().join("create-failure");
        let mut writer = FaultInitFileWriter {
            fail_create_at: Some(0),
            fail_write_at: None,
            create_index: 0,
        };

        let result = super::init_with_writer(&root, "fault", &mut writer);
        assert!(!result.ok);
        assert!(result.value.is_none());
        let canonical_root = fs::canonicalize(&root).unwrap();
        let facts = &result.diagnostics[0].facts;
        assert_eq!(facts["phase"], "create_file");
        assert_eq!(
            facts["failed_path"],
            serde_json::json!(path_string(&canonical_root.join("AGENTS.md")))
        );
        assert!(facts["created_files"].as_array().unwrap().is_empty());
        assert_eq!(facts["created_directories"].as_array().unwrap().len(), 4);
        assert_eq!(result.effects.len(), 4);
        assert!(!root.join("project.unone.json").exists());
        assert!(root.join("scripts").is_dir());
        assert!(root.join("scenes").is_dir());
        assert!(root.join("tests").is_dir());

        let retry = init(&root, "retry");
        assert!(!retry.ok);
        assert_eq!(retry.diagnostics[0].code, "PROJECT_ALREADY_EXISTS");
        assert!(retry.effects.is_empty());
    }

    #[test]
    fn init_mid_write_failure_tracks_partial_file_and_retry_is_no_overwrite() {
        let directory = tempdir().expect("temp project directory");
        let root = directory.path().join("write-failure");
        let mut writer = FaultInitFileWriter {
            fail_create_at: None,
            fail_write_at: Some(1),
            create_index: 0,
        };

        let result = super::init_with_writer(&root, "fault", &mut writer);
        assert!(!result.ok);
        assert!(result.value.is_none());
        let facts = &result.diagnostics[0].facts;
        assert_eq!(facts["phase"], "write_file");
        let canonical_root = fs::canonicalize(&root).unwrap();
        let created_files = facts["created_files"].as_array().unwrap();
        assert_eq!(created_files.len(), 2);
        assert_eq!(created_files[0]["project_relative_path"], "AGENTS.md");
        assert_eq!(created_files[0]["complete"], true);
        assert_eq!(created_files[1]["project_relative_path"], "player.presentation.json");
        assert_eq!(created_files[1]["complete"], false);

        let config_path = canonical_root.join("AGENTS.md");
        let scene_path = canonical_root.join("player.presentation.json");
        assert!(fs::read_to_string(&config_path).unwrap().contains("official player"));
        let partial_scene = fs::read(&scene_path).unwrap();
        let expected_scene = super::init_artifacts("fault")
            .into_iter()
            .find(|file| file.project_relative_path == "player.presentation.json")
            .unwrap()
            .bytes;
        assert!(!partial_scene.is_empty());
        assert!(partial_scene.len() < expected_scene.len());
        assert!(
            result
                .effects
                .iter()
                .any(|effect| effect == &format!("created_file:{}", path_string(&config_path)))
        );
        assert!(
            result
                .effects
                .iter()
                .any(|effect| effect == &format!("created_file:{}", path_string(&scene_path)))
        );

        let before_retry = snapshot_tree(&root);
        let retry = init(&root, "retry");
        assert!(!retry.ok);
        assert_eq!(retry.diagnostics[0].code, "PROJECT_ALREADY_EXISTS");
        assert!(retry.effects.is_empty());
        assert_eq!(snapshot_tree(&root), before_retry);
    }

    struct FaultInitFileWriter {
        fail_create_at: Option<usize>,
        fail_write_at: Option<usize>,
        create_index: usize,
    }

    struct FaultFile {
        file: std::fs::File,
        fail_first_write: bool,
        failed: bool,
    }

    impl InitFileWriter for FaultInitFileWriter {
        fn create_new(&mut self, path: &Path) -> io::Result<Box<dyn Write>> {
            let index = self.create_index;
            self.create_index += 1;
            if self.fail_create_at == Some(index) {
                return Err(io::Error::other("injected create_new failure"));
            }
            let file = OpenOptions::new().write(true).create_new(true).open(path)?;
            Ok(Box::new(FaultFile {
                file,
                fail_first_write: self.fail_write_at == Some(index),
                failed: false,
            }))
        }
    }

    impl Write for FaultFile {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if self.fail_first_write && !self.failed {
                self.failed = true;
                let partial = bytes.len().min(8);
                if partial != 0 {
                    self.file.write_all(&bytes[..partial])?;
                }
                return Err(io::Error::other("injected mid-write failure"));
            }
            self.file.write(bytes)
        }

        fn flush(&mut self) -> io::Result<()> {
            self.file.flush()
        }
    }

    fn snapshot_tree(root: &Path) -> BTreeMap<String, (String, Vec<u8>)> {
        fn visit(
            root: &Path,
            directory: &Path,
            snapshot: &mut BTreeMap<String, (String, Vec<u8>)>,
        ) {
            for entry in fs::read_dir(directory).unwrap() {
                let entry = entry.unwrap();
                let path = entry.path();
                let relative = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                let file_type = entry.file_type().unwrap();
                if file_type.is_symlink() {
                    snapshot.insert(
                        relative,
                        (
                            "symlink".to_string(),
                            fs::read_link(&path)
                                .unwrap()
                                .to_string_lossy()
                                .as_bytes()
                                .to_vec(),
                        ),
                    );
                } else if file_type.is_dir() {
                    snapshot.insert(relative.clone(), ("directory".to_string(), Vec::new()));
                    visit(root, &path, snapshot);
                } else {
                    snapshot.insert(relative, ("file".to_string(), fs::read(&path).unwrap()));
                }
            }
        }

        let mut snapshot = BTreeMap::new();
        visit(root, root, &mut snapshot);
        snapshot
    }

    #[test]
    fn test_assertions_reject_ambiguous_targets_and_comparators() {
        let valid: TestAssertion = serde_json::from_value(serde_json::json!({
            "entity": "player",
            "field": "transform.x",
            "greater_than": 1.0
        }))
        .unwrap();
        assert!(valid.validate().is_ok());

        let ambiguous: TestAssertion = serde_json::from_value(serde_json::json!({
            "entity": "player",
            "field": "transform.x",
            "equals": 1.0,
            "greater_than": 0.0
        }))
        .unwrap();
        assert!(
            ambiguous
                .validate()
                .unwrap_err()
                .contains("exactly one of equals")
        );

        let mixed_target: TestAssertion = serde_json::from_value(serde_json::json!({
            "observation": {"key": "state", "equals": {}},
            "equals": 1.0
        }))
        .unwrap();
        assert!(mixed_target.validate().is_err());
    }

    #[test]
    fn resolver_returns_safe_missing_leaf_and_rejects_lexical_escape() {
        let directory = tempdir().expect("temp project directory");
        let missing = resolve_project_path(directory.path(), "assets/missing.svg")
            .expect("missing final file is a caller-reportable path");
        let canonical_root = fs::canonicalize(directory.path()).unwrap();
        assert_eq!(missing, canonical_root.join("assets/missing.svg"));
        assert!(resolve_project_path(directory.path(), "../outside.svg").is_err());
        assert!(resolve_project_path(directory.path(), "assets\\missing.svg").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn resolver_rejects_dangling_symlink_and_missing_linked_ancestor() {
        use std::os::unix::fs::symlink;

        let directory = tempdir().expect("temp project directory");
        symlink(
            directory.path().join("not-created-target"),
            directory.path().join("dangling"),
        )
        .expect("create dangling symlink");
        assert!(resolve_project_path(directory.path(), "dangling").is_err());
        assert!(resolve_project_path(directory.path(), "dangling/asset.bin").is_err());
    }

    #[cfg(windows)]
    #[test]
    fn resolver_rejects_dangling_symlink_and_missing_linked_ancestor() {
        use std::os::windows::fs::symlink_dir;

        let directory = tempdir().expect("temp project directory");
        if let Err(error) = symlink_dir(
            directory.path().join("not-created-target"),
            directory.path().join("dangling"),
        ) {
            eprintln!(
                "SKIP resolver_rejects_dangling_symlink_and_missing_linked_ancestor: symlink_dir failed: {error} (kind={:?})",
                error.kind()
            );
            return;
        }
        eprintln!("MEASURED Windows dangling directory symlink containment");
        assert!(resolve_project_path(directory.path(), "dangling").is_err());
        assert!(resolve_project_path(directory.path(), "dangling/asset.bin").is_err());
    }

    #[test]
    fn resolver_returns_canonical_path_for_existing_contained_directory() {
        let directory = tempdir().expect("temp project directory");
        fs::create_dir_all(directory.path().join("inside")).expect("inside directory");
        let resolved = resolve_project_path(directory.path(), "inside/asset.svg")
            .expect("safe missing descendant");
        let canonical_root = fs::canonicalize(directory.path()).unwrap();
        assert_eq!(resolved, canonical_root.join("inside/asset.svg"));
    }

    #[cfg(unix)]
    #[test]
    fn resolver_rejects_existing_symlink_target_outside_project() {
        use std::os::unix::fs::symlink;

        let directory = tempdir().expect("temp project directory");
        let outside = tempdir().expect("outside directory");
        fs::create_dir_all(outside.path().join("target")).expect("outside target directory");
        symlink(
            outside.path().join("target"),
            directory.path().join("linked"),
        )
        .expect("create outside symlink");

        assert!(resolve_project_path(directory.path(), "linked").is_err());
        assert!(resolve_project_path(directory.path(), "linked/asset.bin").is_err());
    }
}
