//! `project init`: plan the starter, check the root, then create its
//! directories and files without overwriting anything, tracking what was
//! made so a failure can report it.
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::Path,
};

use super::*;
use super::root::{InitDirectory, InitPreflightFailure, InitRootPlan, preflight_init_root};
use super::starter::{InitFileSpec, init_artifacts};

/// Bootstrap a minimal, valid game project without adding game-specific rules.
///
/// This is a developer-tool operation. It gives an AI a canonical project
/// schema and entrypoint instead of requiring it to infer required fields.
pub fn init(project_root: impl AsRef<Path>, name: &str) -> EngineResult<ProjectInitReport> {
    let mut writer = StdInitFileWriter;
    init_with_writer(project_root, name, &mut writer)
}

pub(super) fn init_with_writer<W: InitFileWriter>(
    project_root: impl AsRef<Path>,
    name: &str,
    writer: &mut W,
) -> EngineResult<ProjectInitReport> {
    let requested_root = project_root.as_ref().to_path_buf();
    let requested_root_text = path_string(&requested_root);
    let tracker = InitTracker::default();
    if name.trim().is_empty() {
        return init_failure(
            Diagnostic::error(
                "PROJECT_INIT_NAME_INVALID",
                "Project name cannot be empty",
                "Provide a non-empty --name; project init does not guess a project name for AI.",
            ),
            None,
            "preflight",
            &requested_root_text,
            &tracker,
        );
    }

    let artifacts = init_artifacts(name);
    let root_plan = match preflight_init_root(&requested_root) {
        Ok(root_plan) => root_plan,
        Err(failure) => {
            let InitPreflightFailure {
                diagnostic,
                root,
                failed_path,
            } = *failure;
            return init_failure(
                diagnostic,
                root.as_deref(),
                "preflight",
                &failed_path,
                &tracker,
            );
        }
    };
    let plan = InitPlan::new(root_plan, artifacts);
    execute_init(&plan, name, writer)
}

struct InitPlan {
    root: PathBuf,
    directories: Vec<InitDirectory>,
    files: Vec<InitFileSpecWithPath>,
}

struct InitFileSpecWithPath {
    absolute_path: PathBuf,
    project_relative_path: String,
    role: String,
    bytes: Vec<u8>,
}

impl InitPlan {
    fn new(root_plan: InitRootPlan, artifacts: Vec<InitFileSpec>) -> Self {
        let root = root_plan.root;
        let mut directories = root_plan.directories;
        for project_relative_path in ["scenes", "scripts", "tests"] {
            directories.push(InitDirectory {
                absolute_path: root.join(project_relative_path),
                project_relative_path: Some(project_relative_path.to_string()),
            });
        }

        let mut files = artifacts
            .into_iter()
            .map(|artifact| InitFileSpecWithPath {
                absolute_path: root.join(artifact.project_relative_path),
                project_relative_path: artifact.project_relative_path.to_string(),
                role: artifact.role.to_string(),
                bytes: artifact.bytes,
            })
            .collect::<Vec<_>>();
        files.sort_by(|left, right| left.project_relative_path.cmp(&right.project_relative_path));

        Self {
            root,
            directories,
            files,
        }
    }
}

#[derive(Debug, Default)]
struct InitTracker {
    created_files: Vec<CreatedInitFile>,
    created_directories: Vec<CreatedInitDirectory>,
}

#[derive(Debug, Clone)]
struct CreatedInitFile {
    absolute_path: PathBuf,
    project_relative_path: String,
    complete: bool,
}

#[derive(Debug, Clone)]
struct CreatedInitDirectory {
    absolute_path: PathBuf,
    project_relative_path: Option<String>,
}

impl InitTracker {
    fn record_directory(&mut self, directory: &InitDirectory) {
        self.created_directories.push(CreatedInitDirectory {
            absolute_path: directory.absolute_path.clone(),
            project_relative_path: directory.project_relative_path.clone(),
        });
    }

    fn record_file(&mut self, file: &InitFileSpecWithPath) -> usize {
        self.created_files.push(CreatedInitFile {
            absolute_path: file.absolute_path.clone(),
            project_relative_path: file.project_relative_path.clone(),
            complete: false,
        });
        self.created_files.len() - 1
    }

    fn complete_file(&mut self, index: usize) {
        self.created_files[index].complete = true;
    }

    fn facts(&self, root: Option<&Path>, phase: &str, failed_path: &str) -> serde_json::Value {
        let mut files = self.created_files.clone();
        files.sort_by(|left, right| left.absolute_path.cmp(&right.absolute_path));
        let mut directories = self.created_directories.clone();
        directories.sort_by(|left, right| left.absolute_path.cmp(&right.absolute_path));

        serde_json::json!({
            "root": root.map(path_string),
            "phase": phase,
            "failed_path": failed_path,
            "created_files": files
                .iter()
                .map(|file| serde_json::json!({
                    "absolute_path": path_string(&file.absolute_path),
                    "project_relative_path": file.project_relative_path.clone(),
                    "complete": file.complete,
                }))
                .collect::<Vec<_>>(),
            "created_directories": directories
                .iter()
                .map(|directory| serde_json::json!({
                    "absolute_path": path_string(&directory.absolute_path),
                    "project_relative_path": directory.project_relative_path.clone(),
                }))
                .collect::<Vec<_>>(),
        })
    }

    fn effects(&self) -> Vec<String> {
        let mut effects = self
            .created_directories
            .iter()
            .map(|directory| {
                (
                    directory.absolute_path.clone(),
                    format!(
                        "created_directory:{}",
                        path_string(&directory.absolute_path)
                    ),
                )
            })
            .chain(self.created_files.iter().map(|file| {
                (
                    file.absolute_path.clone(),
                    format!("created_file:{}", path_string(&file.absolute_path)),
                )
            }))
            .collect::<Vec<_>>();
        effects.sort_by(|left, right| left.0.cmp(&right.0));
        effects.into_iter().map(|(_, effect)| effect).collect()
    }
}

pub(super) trait InitFileWriter {
    fn create_new(&mut self, path: &Path) -> io::Result<Box<dyn Write>>;
}

struct StdInitFileWriter;

impl InitFileWriter for StdInitFileWriter {
    fn create_new(&mut self, path: &Path) -> io::Result<Box<dyn Write>> {
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map(|file| Box::new(file) as Box<dyn Write>)
    }
}

fn execute_init<W: InitFileWriter>(
    plan: &InitPlan,
    project_name: &str,
    writer: &mut W,
) -> EngineResult<ProjectInitReport> {
    let failed = |summary: &str, phase: &str, path: &Path, error: io::Error, tracker: &InitTracker| {
        init_failure(
            Diagnostic::error(
                "PROJECT_INIT_WRITE_FAILED",
                summary,
                format!("{}: {}", path.display(), error),
            ),
            Some(&plan.root),
            phase,
            &path_string(path),
            tracker,
        )
    };
    let mut tracker = InitTracker::default();
    for directory in &plan.directories {
        if let Err(error) = fs::create_dir(&directory.absolute_path) {
            return failed(
                "Could not create the project init directory",
                "create_directory",
                &directory.absolute_path,
                error,
                &tracker,
            );
        }
        tracker.record_directory(directory);
    }
    for file in &plan.files {
        let mut output = match writer.create_new(&file.absolute_path) {
            Ok(output) => output,
            Err(error) => return failed(
                "Could not create the project init file",
                "create_file",
                &file.absolute_path,
                error,
                &tracker,
            ),
        };
        let file_index = tracker.record_file(file);
        if let Err(error) = output.write_all(&file.bytes) {
            return failed(
                "Could not completely write the project init file",
                "write_file",
                &file.absolute_path,
                error,
                &tracker,
            );
        }
        tracker.complete_file(file_index);
    }

    let mut result = EngineResult::success(init_report(plan, project_name));
    result.effects = tracker.effects();
    result
}

/// The report of a finished init: the files it made and what to run next.
fn init_report(plan: &InitPlan, project_name: &str) -> ProjectInitReport {
    ProjectInitReport {
        project: project_name.to_string(),
        root: path_string(&plan.root),
        files: plan
            .files
            .iter()
            .map(|file| ProjectInitFile {
                path: file.project_relative_path.clone(),
                role: file.role.clone(),
            })
            .collect(),
        workflow_scope: "new_unmodified_scaffold".to_string(),
        suggested_next_actions: suggested_next_actions(&plan.root),
    }
}

fn init_failure<T: Serialize>(
    mut diagnostic: Diagnostic,
    root: Option<&Path>,
    phase: &str,
    failed_path: &str,
    tracker: &InitTracker,
) -> EngineResult<T> {
    diagnostic.facts = tracker.facts(root, phase, failed_path);
    let effects = tracker.effects();
    let mut result = EngineResult::failure(diagnostic);
    result.effects = effects;
    result
}

fn suggested_next_actions(root: &Path) -> Vec<ProjectInitAction> {
    let project = path_string(root);
    let action = |arguments: &[&str], reason: &str, prerequisites: Vec<usize>| {
        ProjectInitAction {
            executable: "game".to_string(),
            argv: [vec!["--project".to_string(), project.clone(), "--json".to_string()],
                arguments.iter().map(|v| v.to_string()).collect()].concat(),
            reason: reason.to_string(),
            prerequisites,
        }
    };
    vec![
        action(&["verify"], "Verify the unmodified official-player starter; these movement smoke tests are not game acceptance or renderer evidence.", vec![]),
        action(&["api", "search", "particle"], "Discover declarative particle APIs before implementing explosions, thrusters, sparks, smoke or trails.", vec![]),
        action(&["api", "search", "shader"], "Discover the engine-owned shader API; custom materials do not require replacing the renderer.", vec![]),
        action(&["systems", "list"], "Inspect available engine systems; this starter explicitly enables camera2d, ui and particle. Enable additional systems for actual game needs.", vec![]),
        action(&["project", "preflight", "--target", "web"], "Read-only discovery of a compatible official player runtime; inspect the SDK if no installed runtime is available.", vec![0]),
        action(&["project", "prepare", "--target", "web", "--output", &path_string(&root.join("dist/player"))], "Verify, synchronize declared assets and export the official player with a trusted launch descriptor. Use a fresh output directory on later prepares; renderer replacement must be an explicitly selected extension for a stated project requirement.", vec![0, 4]),
    ]
}
