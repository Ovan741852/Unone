//! Where a pack writes: the output paths, and the check that no output
//! overwrites an authoring input or another output.
use std::{fs, path::{Path, PathBuf}};

use crate::diagnostics::Diagnostic;
use crate::project::resolve_project_path;

use super::super::*;

pub(super) fn resolve_pack_output_path(
    root: &Path,
    output_path: Option<&Path>,
) -> Result<(PathBuf, String), Box<Diagnostic>> {
    let relative = match output_path {
        None => "bundles/manifest.json".to_string(),
        Some(path) if !path.is_absolute() => normalize_relative_path(path),
        Some(path) => {
            let mut existing = path;
            let canonical_existing = loop {
                match fs::symlink_metadata(existing) {
                    Ok(_) => break fs::canonicalize(existing),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        existing = existing.parent().ok_or_else(|| {
                            Box::new(Diagnostic::error(
                                "BUNDLE_OUTPUT_OUTSIDE_PROJECT",
                                "Could not resolve the bundle manifest output path",
                                format!(
                                    "{} has no existing parent directory to inspect.",
                                    path.display()
                                ),
                            ))
                        })?;
                    }
                    Err(error) => {
                        return Err(Box::new(Diagnostic::error(
                            "BUNDLE_OUTPUT_OUTSIDE_PROJECT",
                            "Could not resolve the bundle manifest output path",
                            format!("{}: {}", existing.display(), error),
                        )));
                    }
                }
            }
            .map_err(|error| {
                Box::new(Diagnostic::error(
                    "BUNDLE_OUTPUT_OUTSIDE_PROJECT",
                    "Could not resolve the bundle manifest output path",
                    format!("{}: {}", existing.display(), error),
                ))
            })?;
            if !canonical_existing.starts_with(root) {
                return Err(Box::new(Diagnostic::error(
                    "BUNDLE_OUTPUT_OUTSIDE_PROJECT",
                    "Bundle manifest output path is outside the project root",
                    format!(
                        "{} is outside project root {}.",
                        path.display(),
                        root.display()
                    ),
                )));
            }
            let suffix = path.strip_prefix(existing).map_err(|_| {
                Box::new(Diagnostic::error(
                    "BUNDLE_OUTPUT_OUTSIDE_PROJECT",
                    "Could not resolve the bundle manifest output path",
                    format!(
                        "The parent path of {} could not be reconstructed.",
                        path.display()
                    ),
                ))
            })?;
            let mut canonical_candidate = canonical_existing;
            canonical_candidate.push(suffix);
            normalize_relative_path(canonical_candidate.strip_prefix(root).map_err(|_| {
                Box::new(Diagnostic::error(
                    "BUNDLE_OUTPUT_OUTSIDE_PROJECT",
                    "Bundle manifest output path is outside the project root",
                    format!(
                        "{} is outside project root {}.",
                        path.display(),
                        root.display()
                    ),
                ))
            })?)
        }
    };
    let manifest_path = resolve_project_path(root, &relative).map_err(|diagnostic| {
        let mut diagnostic = *diagnostic;
        diagnostic.code = "BUNDLE_OUTPUT_OUTSIDE_PROJECT".to_string();
        diagnostic.summary = "Bundle manifest output path is unsafe".to_string();
        Box::new(diagnostic)
    })?;
    Ok((manifest_path, relative))
}

/// Reserve every pack destination before any config, archive or manifest write.
/// Config replacement is intentional; its temporary file must still be disjoint
/// from authoring inputs and all other pack destinations.
pub(super) fn preflight_pack_outputs(
    root: &Path,
    authoring_inputs: &[PathBuf],
    generated_outputs: &[PathBuf],
    config_update: Option<&Path>,
) -> Result<(), Box<Diagnostic>> {
    let inputs = authoring_inputs
        .iter()
        .map(|path| pack_collision_path(root, path).map(|identity| (path, identity)))
        .collect::<Result<Vec<_>, _>>()?;
    let mut outputs = Vec::new();
    for path in generated_outputs {
        outputs.push(path.clone());
        outputs.push(PathBuf::from(format!("{}.part", path.display())));
    }
    if let Some(config) = config_update {
        outputs.push(PathBuf::from(format!("{}.part", config.display())));
    }

    let mut reserved = Vec::<(PathBuf, PathBuf)>::new();
    for path in outputs {
        let identity = pack_collision_path(root, &path)?;
        for (input, input_identity) in &inputs {
            if identity.starts_with(input_identity) || input_identity.starts_with(&identity) {
                return Err(pack_output_collision(&path, input, "authoring_input"));
            }
        }
        for (output, output_identity) in &reserved {
            if identity.starts_with(output_identity) || output_identity.starts_with(&identity) {
                return Err(pack_output_collision(&path, output, "pack_output"));
            }
        }
        reserved.push((path, identity));
    }
    Ok(())
}

fn pack_output_collision(path: &Path, other: &Path, role: &str) -> Box<Diagnostic> {
    let mut diagnostic = Diagnostic::error(
        "BUNDLE_OUTPUT_COLLISION",
        "Bundle pack output conflicts with a project file",
        format!(
            "{} and {} ({role}) refer to the same or containing paths; use a separate pack output location.",
            path.display(),
            other.display()
        ),
    );
    diagnostic.facts = serde_json::json!({
        "output": path.display().to_string(),
        "conflicting_path": other.display().to_string(),
        "conflicting_role": role,
    });
    Box::new(diagnostic)
}

/// Compare existing aliases and not-yet-created descendants in the same
/// namespace. Containment and dangling-link rejection remain in the resolver.
fn pack_collision_path(root: &Path, path: &Path) -> Result<PathBuf, Box<Diagnostic>> {
    let relative = path.strip_prefix(root).map_err(|error| {
        Box::new(Diagnostic::error(
            "BUNDLE_OUTPUT_OUTSIDE_PROJECT",
            "Bundle pack path is outside the project root",
            format!("{}: {}", path.display(), error),
        ))
    })?;
    let path = resolve_project_path(root, &normalize_relative_path(relative))?;
    let resolve_error = |error: std::io::Error| {
        Box::new(Diagnostic::error(
            "BUNDLE_OUTPUT_PATH_INVALID",
            "Could not check for bundle pack path conflicts",
            format!("{}: {}", path.display(), error),
        ))
    };
    let mut existing = path.as_path();
    let identity = loop {
        match fs::symlink_metadata(existing) {
            Ok(_) => {
                let canonical = fs::canonicalize(existing).map_err(resolve_error)?;
                break canonical.join(path.strip_prefix(existing).expect("path ancestor"));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                existing = existing.parent().ok_or_else(|| resolve_error(error))?;
            }
            Err(error) => return Err(resolve_error(error)),
        }
    };
    #[cfg(windows)]
    let identity = PathBuf::from(identity.as_os_str().to_ascii_lowercase());
    Ok(identity)
}
