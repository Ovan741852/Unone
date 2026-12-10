//! The checks a new project root passes before anything is created: an
//! absolute path whose existing components are plain directories, either
//! an empty directory or missing directories to create.
use std::{
    fs,
    io,
    path::{Component, Path},
};

use super::*;

pub(super) struct InitDirectory {
    pub(super) absolute_path: PathBuf,
    pub(super) project_relative_path: Option<String>,
}

pub(super) struct InitRootPlan {
    pub(super) root: PathBuf,
    pub(super) directories: Vec<InitDirectory>,
}

#[derive(Debug)]
pub(super) struct InitPreflightFailure {
    pub(super) diagnostic: Diagnostic,
    pub(super) root: Option<PathBuf>,
    pub(super) failed_path: String,
}

pub(super) fn preflight_init_root(requested: &Path) -> Result<InitRootPlan, Box<InitPreflightFailure>> {
    let requested_text = path_string(requested);
    // Every failure before an existing root is canonicalized is reported against the path as typed.
    let unrooted = |diagnostic: Box<Diagnostic>| {
        Box::new(InitPreflightFailure {
            diagnostic: *diagnostic,
            root: None,
            failed_path: requested_text.clone(),
        })
    };
    let absolute = absolute_init_root(requested)
        .map_err(|explanation| unrooted(invalid_init_root_diagnostic(explanation)))?;
    let (nearest_existing, target_exists) =
        nearest_existing_init_ancestor(&absolute).map_err(unrooted)?;
    reject_unsafe_init_ancestors(&nearest_existing).map_err(unrooted)?;
    if target_exists {
        return plan_existing_init_root(&absolute, &requested_text);
    }
    plan_missing_init_root(&absolute, &nearest_existing).map_err(unrooted)
}

fn invalid_init_root_diagnostic(explanation: String) -> Box<Diagnostic> {
    // Saying what is wrong without saying what to type sends the author
    // guessing at path syntax, which is where `..` came from.
    let mut diagnostic = Diagnostic::error(
        "PROJECT_ROOT_INVALID",
        "Invalid project root path",
        explanation,
    );
    diagnostic.suggested_actions.push(ActionSuggestion {
        action: "use_absolute_project_root".to_string(),
        description: "Use an absolute path; relative paths cannot contain '..'. In PowerShell, create the directory and resolve it first:"
            .to_string(),
        command: Some(
            "New-Item -ItemType Directory -Force ../my-game | Out-Null; game --project (Resolve-Path ../my-game) --json project init --name MyGame"
                .to_string(),
        ),
    });
    Box::new(diagnostic)
}

/// Walks up from the requested root to the closest path that exists, and says
/// whether that path is the root itself.
fn nearest_existing_init_ancestor(absolute: &Path) -> Result<(PathBuf, bool), Box<Diagnostic>> {
    let unreachable = || {
        Box::new(Diagnostic::error(
            "PROJECT_ROOT_INVALID",
            "Could not resolve the project root path",
            "No existing ancestor can be safely inspected.",
        ))
    };
    let mut cursor = absolute.to_path_buf();
    loop {
        match fs::symlink_metadata(&cursor) {
            Ok(_) => {
                let target_exists = cursor.as_path() == absolute;
                return Ok((cursor, target_exists));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let Some(parent) = cursor.parent() else {
                    return Err(unreachable());
                };
                if parent == cursor {
                    return Err(unreachable());
                }
                cursor = parent.to_path_buf();
            }
            Err(error) => {
                return Err(Box::new(Diagnostic::error(
                    "PROJECT_ROOT_INVALID",
                    "Could not inspect the project root path",
                    format!("{}: {}", cursor.display(), error),
                )));
            }
        }
    }
}

/// Project creation never follows a link and never nests under a file: every
/// existing path component, from the filesystem root down, must be a plain directory.
fn reject_unsafe_init_ancestors(nearest_existing: &Path) -> Result<(), Box<Diagnostic>> {
    let mut ancestors = nearest_existing
        .ancestors()
        .map(|path| path.to_path_buf())
        .collect::<Vec<_>>();
    ancestors.reverse();
    for ancestor in ancestors {
        let uninspectable = |error: io::Error| {
            Box::new(Diagnostic::error(
                "PROJECT_ROOT_INVALID",
                "Could not inspect the project root ancestor",
                format!("{}: {}", ancestor.display(), error),
            ))
        };
        let metadata = fs::symlink_metadata(&ancestor).map_err(uninspectable)?;
        if init_metadata_is_reparse(&ancestor, &metadata).map_err(uninspectable)? {
            return Err(Box::new(Diagnostic::error(
                "PROJECT_ROOT_INVALID",
                "project init rejects symlinks, junctions, and reparse points",
                format!(
                    "{} is a link/reparse path component; project creation will not follow it.",
                    ancestor.display()
                ),
            )));
        }
        if !metadata.is_dir() {
            return Err(Box::new(Diagnostic::error(
                "PROJECT_ROOT_INVALID",
                "project root path component is not a directory",
                format!(
                    "{} is not a directory; project creation will not create a project beneath it.",
                    ancestor.display()
                ),
            )));
        }
    }
    Ok(())
}

/// An existing root is accepted only as a readable, truly empty directory, and
/// then nothing needs to be created for it.
fn plan_existing_init_root(
    absolute: &Path,
    requested_text: &str,
) -> Result<InitRootPlan, Box<InitPreflightFailure>> {
    let canonical_root = fs::canonicalize(absolute).map_err(|error| {
        Box::new(InitPreflightFailure {
            diagnostic: Diagnostic::error(
                "PROJECT_ROOT_INVALID",
                "Could not canonicalize the project root",
                format!("{}: {}", absolute.display(), error),
            ),
            root: None,
            failed_path: requested_text.to_string(),
        })
    })?;
    let unlistable = |error: io::Error| {
        Box::new(InitPreflightFailure {
            diagnostic: Diagnostic::error(
                "PROJECT_ROOT_INVALID",
                "Could not list the project root",
                format!(
                    "{}: {}; an unreadable directory cannot be treated as empty.",
                    canonical_root.display(),
                    error
                ),
            ),
            root: Some(canonical_root.clone()),
            failed_path: path_string(absolute),
        })
    };
    let mut entries = fs::read_dir(&canonical_root).map_err(unlistable)?;
    match entries.next() {
        Some(Ok(entry)) => Err(Box::new(InitPreflightFailure {
            diagnostic: Diagnostic::error(
                "PROJECT_ALREADY_EXISTS",
                "project init requires a truly empty root",
                format!(
                    "{} already contains {}; project init will not clean, merge, or overwrite existing contents.",
                    canonical_root.display(),
                    entry.path().display()
                ),
            ),
            root: Some(canonical_root.clone()),
            failed_path: path_string(&canonical_root),
        })),
        Some(Err(error)) => Err(unlistable(error)),
        None => Ok(InitRootPlan {
            root: canonical_root,
            directories: Vec::new(),
        }),
    }
}

/// Plans each directory to create below the nearest existing ancestor; the last
/// one created is the project root itself.
fn plan_missing_init_root(
    absolute: &Path,
    nearest_existing: &Path,
) -> Result<InitRootPlan, Box<Diagnostic>> {
    let unresolved = |explanation: String| {
        Box::new(Diagnostic::error(
            "PROJECT_ROOT_INVALID",
            "Could not resolve the project root path",
            explanation,
        ))
    };
    let missing_components = match missing_root_components(absolute, nearest_existing) {
        Ok(components) if !components.is_empty() => components,
        Ok(_) => return Err(unresolved(
            "No missing components were found between the project root and the nearest existing ancestor."
                .to_string(),
        )),
        Err(explanation) => return Err(unresolved(explanation)),
    };
    let canonical_ancestor = fs::canonicalize(nearest_existing).map_err(|error| {
        Box::new(Diagnostic::error(
            "PROJECT_ROOT_INVALID",
            "Could not canonicalize the nearest existing ancestor",
            format!("{}: {}", nearest_existing.display(), error),
        ))
    })?;

    let mut root = canonical_ancestor;
    let last_component = missing_components.len() - 1;
    let mut directories = Vec::with_capacity(missing_components.len());
    for (index, component) in missing_components.into_iter().enumerate() {
        root.push(component);
        directories.push(InitDirectory {
            absolute_path: root.clone(),
            project_relative_path: (index == last_component).then(|| ".".to_string()),
        });
    }
    Ok(InitRootPlan { root, directories })
}

fn absolute_init_root(requested: &Path) -> Result<PathBuf, String> {
    if requested.to_string_lossy().contains('\0') {
        return Err("project root path cannot contain NUL.".to_string());
    }
    if requested
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(
            "project root path does not accept parent '..' components; provide a path already within the intended scope."
                .to_string(),
        );
    }
    #[cfg(windows)]
    if matches!(requested.components().next(), Some(Component::Prefix(_)))
        && !requested.is_absolute()
    {
        return Err(
            "Windows drive-relative project root paths are unsafe; provide a complete absolute path."
                .to_string(),
        );
    }

    if requested.is_absolute() {
        Ok(requested.to_path_buf())
    } else {
        std::env::current_dir()
            .map(|current| current.join(requested))
            .map_err(|error| format!("Could not get the current directory: {error}"))
    }
}

fn missing_root_components(
    absolute: &Path,
    nearest_existing: &Path,
) -> Result<Vec<std::ffi::OsString>, String> {
    let mut cursor = absolute.to_path_buf();
    let mut components = Vec::new();
    while cursor != nearest_existing {
        let name = cursor
            .file_name()
            .ok_or_else(|| format!("{} has no creatable path component.", cursor.display()))?;
        components.push(name.to_os_string());
        let parent = cursor
            .parent()
            .ok_or_else(|| format!("{} has no parent directory to inspect.", cursor.display()))?;
        if parent == cursor {
            return Err(format!(
                "{} cannot reach an existing ancestor.",
                cursor.display()
            ));
        }
        cursor = parent.to_path_buf();
    }
    components.reverse();
    Ok(components)
}

fn init_metadata_is_reparse(path: &Path, metadata: &fs::Metadata) -> io::Result<bool> {
    if metadata.file_type().is_symlink() {
        return Ok(true);
    }
    init_platform_reparse_point(path)
}

#[cfg(windows)]
fn init_platform_reparse_point(path: &Path) -> io::Result<bool> {
    use std::os::windows::ffi::OsStrExt;

    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, GetFileAttributesW, INVALID_FILE_ATTRIBUTES,
    };

    let wide = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect::<Vec<_>>();
    let attributes = unsafe { GetFileAttributesW(wide.as_ptr()) };
    if attributes == INVALID_FILE_ATTRIBUTES {
        return Err(io::Error::last_os_error());
    }
    Ok(attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0)
}

#[cfg(not(windows))]
fn init_platform_reparse_point(_path: &Path) -> io::Result<bool> {
    Ok(false)
}
