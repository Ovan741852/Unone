//! Where the files of a project on disk are. What they say is `crate::project`.
use std::path::PathBuf;
#[cfg(feature = "dev-tools")]
use std::{fs, path::Path};

#[cfg(feature = "dev-tools")]
use crate::{diagnostics::Diagnostic, project::ProjectConfig};

#[derive(Debug, Clone)]
pub struct ProjectPaths {
    pub root: PathBuf,
    pub config: PathBuf,
    pub entry_script: PathBuf,
    pub main_scene: Option<PathBuf>,
    pub test_files: Vec<PathBuf>,
    pub bundle_manifest: Option<PathBuf>,
    pub asset_manifest: Option<PathBuf>,
}

#[cfg(feature = "dev-tools")]
impl ProjectPaths {
    /// The project in the folder `root`: its checked configuration and where its files are.
    pub fn discover(root: impl AsRef<Path>) -> Result<(ProjectConfig, Self), Box<Diagnostic>> {
        let root = root.as_ref();
        let root = fs::canonicalize(root).map_err(|error| {
            Box::new(Diagnostic::error(
                "PROJECT_ROOT_NOT_FOUND",
                "Unone project root was not found",
                format!("{}: {}", root.display(), error),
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
        let main_scene = config.main_scene.as_deref().map(|path| resolve_project_path(&root, path)).transpose()?;
        let test_files = config.test_files.iter().map(|path| resolve_project_path(&root, path)).collect::<Result<Vec<_>, _>>()?;
        let asset_manifest = config.asset_manifest.as_deref().map(|path| resolve_project_path(&root, path)).transpose()?;
        let bundle_manifest = config.bundle_manifest.as_deref().map(|path| resolve_project_path(&root, path)).transpose()?;
        Ok((config, Self { root, config: config_path, entry_script, main_scene, test_files, bundle_manifest, asset_manifest }))
    }
}

/// Resolve a project-relative path without allowing lexical traversal or
/// symlinks to escape the project root.
///
/// Project paths use `/` as their portable separator. The final component may
/// be missing so callers can report a useful missing-file diagnostic; every
/// existing target or ancestor is still checked canonically.
#[cfg(feature = "dev-tools")]
pub(crate) fn resolve_project_path(root: &Path, relative: &str) -> Result<PathBuf, Box<Diagnostic>> {
    check_relative_syntax(relative)?;
    let canonical_root = fs::canonicalize(root).map_err(|error| {
        Box::new(Diagnostic::error("PROJECT_ROOT_INVALID", "Could not resolve the project root", format!("{}: {}", root.display(), error)))
    })?;
    let candidate = canonical_root.join(relative);
    let canonical_existing = canonical_existing(&candidate, relative)?;
    if !canonical_existing.starts_with(&canonical_root) {
        return Err(Box::new(Diagnostic::error(
            "PROJECT_PATH_OUTSIDE_PROJECT",
            "Project path escapes the project root through a symlink",
            format!("'{relative}' resolves to '{}', outside project root '{}'.", canonical_existing.display(), canonical_root.display()),
        )));
    }

    Ok(candidate)
}

/// Rejects a path that is blank, absolute, a drive path or has backslashes,
/// and any blank, `.`, `..` or drive-marked component.
#[cfg(feature = "dev-tools")]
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
#[cfg(feature = "dev-tools")]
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

#[cfg(all(test, feature = "dev-tools"))]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn resolver_returns_safe_missing_leaf_and_rejects_lexical_escape() {
        let directory = tempdir().expect("temp project directory");
        let missing = resolve_project_path(directory.path(), "assets/missing.svg").expect("missing final file is a caller-reportable path");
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
        symlink(directory.path().join("not-created-target"), directory.path().join("dangling")).expect("create dangling symlink");
        assert!(resolve_project_path(directory.path(), "dangling").is_err());
        assert!(resolve_project_path(directory.path(), "dangling/asset.bin").is_err());
    }

    #[cfg(windows)]
    #[test]
    fn resolver_rejects_dangling_symlink_and_missing_linked_ancestor() {
        use std::os::windows::fs::symlink_dir;

        let directory = tempdir().expect("temp project directory");
        if let Err(error) = symlink_dir(directory.path().join("not-created-target"), directory.path().join("dangling")) {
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
        let resolved = resolve_project_path(directory.path(), "inside/asset.svg").expect("safe missing descendant");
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
        symlink(outside.path().join("target"), directory.path().join("linked")).expect("create outside symlink");

        assert!(resolve_project_path(directory.path(), "linked").is_err());
        assert!(resolve_project_path(directory.path(), "linked/asset.bin").is_err());
    }
}
