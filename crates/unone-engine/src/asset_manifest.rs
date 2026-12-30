//! The game-owned asset manifest: declarations and static scene references.

use std::path::{Path, PathBuf};

use crate::{diagnostics::Diagnostic, project_paths::resolve_project_path};

mod declaration;
mod references;

pub use declaration::{AssetCompanion, AssetEncoding, AssetImport, AssetManifest, AssetSpec, SUPPORTED_ASSET_KINDS, manifest};
pub(crate) use declaration::{
    SUPPORTED_ASSET_MANIFEST_VERSION, load_asset_manifest_file, load_declared_manifest, load_for_pack, validate_asset_manifest,
    validate_asset_paths, validate_asset_spec,
};
pub use references::{AssetReference, StaticReferenceScope};
pub(crate) use references::{read_scene_references, read_shader_images, static_reference_scope};

/// Check that a path from project.unone.json lies inside the project root and
/// resolve it as a project-relative path. Shared by every part of this module.
pub(crate) fn project_path_from_path(root: &Path, path: &Path, label: &str) -> Result<PathBuf, Box<Diagnostic>> {
    let relative = path.strip_prefix(root).map_err(|_| {
        Box::new(Diagnostic::error(
            "ASSET_PATH_OUTSIDE_PROJECT",
            "Asset workflow path is outside the project root",
            format!("{label} '{}' must be inside the project root.", path.display()),
        ))
    })?;
    resolve_project_path(root, &relative.to_string_lossy().replace('\\', "/"))
}
