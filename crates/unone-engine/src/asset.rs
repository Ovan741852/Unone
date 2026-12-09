//! The game-owned asset manifest: declarations, static scene references,
//! `asset inspect`, `asset init`, and verified reads from the active bundle.

use std::path::{Path, PathBuf};

use crate::{diagnostics::Diagnostic, project::resolve_project_path};

mod active_bytes;
mod declaration;
mod init;
mod inspection;
mod references;

pub use active_bytes::{AssetReadReport, ResolvedAssetBytes, read, resolve_asset_bytes};
pub use declaration::{
    AssetCompanion, AssetEncoding, AssetImport, AssetManifest, AssetSpec, SUPPORTED_ASSET_KINDS,
    manifest,
};
pub(crate) use declaration::{
    load_active_asset_manifest, load_declared_manifest, load_for_pack, validate_asset_spec,
};
pub use init::{AssetInitReport, init_asset_manifest};
pub use inspection::{AssetInspectBlocker, AssetInspectReport, inspect, inspect_strict};
pub(crate) use references::read_scene_references;
pub use references::{AssetReference, StaticReferenceScope};

/// Check that a path from project.unone.json lies inside the project root and
/// resolve it as a project-relative path. Shared by every part of this module.
fn project_path_from_path(
    root: &Path,
    path: &Path,
    label: &str,
) -> Result<PathBuf, Box<Diagnostic>> {
    let relative = path.strip_prefix(root).map_err(|_| {
        Box::new(Diagnostic::error(
            "ASSET_PATH_OUTSIDE_PROJECT",
            "Asset workflow path is outside the project root",
            format!(
                "{label} '{}' must be inside the project root.",
                path.display()
            ),
        ))
    })?;
    resolve_project_path(root, &relative.to_string_lossy().replace('\\', "/"))
}

#[cfg(test)]
pub(crate) mod workflow_test_support {
    use std::{
        fs,
        path::{Path, PathBuf},
    };

    use crate::bundle::{BundleManager, BundleManifest, digest_bytes, pack_project};

    pub fn installed_project() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for directory in ["assets", "scripts", "scenes"] {
            fs::create_dir_all(root.join(directory)).unwrap();
        }
        fs::write(
            root.join("project.unone.json"),
            r#"{"name":"ActiveAssetRead","entry_script":"scripts/main.luau","main_scene":"scenes/main.scene.json","asset_manifest":"assets/manifest.json","bundle_manifest":"bundles/manifest.json"}"#,
        ).unwrap();
        fs::write(root.join("scripts/main.luau"), b"return {}\n").unwrap();
        fs::write(root.join("scenes/main.scene.json"), br#"{"entities":[]}"#).unwrap();
        fs::write(
            root.join("assets/manifest.json"),
            br#"{"version":1,"assets":[{"id":"asset://a","source":"assets/a.svg","kind":"texture2d","bundle":"content","files":["assets/a.atlas","assets/a.png"]}]}"#,
        ).unwrap();
        fs::write(root.join("assets/a.svg"), b"primary").unwrap();
        fs::write(root.join("assets/a.atlas"), b"atlas").unwrap();
        fs::write(root.join("assets/a.png"), b"page").unwrap();
        let packed = pack_project(root, None);
        assert!(packed.ok, "{packed:?}");
        let installed = BundleManager::from_project(root)
            .unwrap()
            .install("content");
        assert!(installed.ok, "{installed:?}");
        dir
    }

    pub fn bundle_manifest(root: &Path) -> BundleManifest {
        serde_json::from_slice(&fs::read(root.join("bundles/manifest.json")).unwrap()).unwrap()
    }

    pub fn cache_path(root: &Path, bundle_id: &str) -> PathBuf {
        let manifest = bundle_manifest(root);
        let spec = manifest
            .bundles
            .iter()
            .find(|spec| spec.id == bundle_id)
            .unwrap();
        root.join(".unone/cache/bundles")
            .join(format!("{}.bundle", spec.sha256))
    }

    // Re-sign and install deliberately invalid inner payloads so tests reach
    // asset declaration/archive validation after bundle integrity succeeds.
    pub fn replace_installed_bundle(root: &Path, bundle_id: &str, bytes: &[u8]) {
        let manager = BundleManager::from_project(root).unwrap();
        let mut manifest = bundle_manifest(root);
        let spec = manifest
            .bundles
            .iter_mut()
            .find(|spec| spec.id == bundle_id)
            .unwrap();
        spec.source = format!("bundles/test-{bundle_id}.bin");
        spec.size_bytes = bytes.len() as u64;
        spec.sha256 = digest_bytes(bytes);
        fs::write(root.join(&spec.source), bytes).unwrap();
        fs::write(
            root.join("bundles/manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        let installed = manager.install("content");
        assert!(installed.ok, "{installed:?}");
    }

    pub fn write_project(root: &Path, config: &str, scene: &str) {
        fs::create_dir_all(root.join("scenes")).unwrap();
        fs::write(root.join("project.unone.json"), config).unwrap();
        fs::write(root.join("scenes/main.scene.json"), scene).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::tempdir;

    use crate::asset_workflow::describe_asset;
    use crate::bundle::pack_project;

    use super::{inspect, read, workflow_test_support::write_project};

    #[test]
    fn duplicate_ids_fail_closed_for_manifest_read_and_describe() {
        let dir = tempdir().unwrap();
        fs::create_dir_all(dir.path().join("assets")).unwrap();
        write_project(
            dir.path(),
            r#"{"name":"asset-duplicate","main_scene":"scenes/main.scene.json","asset_manifest":"assets/manifest.json","bundle_manifest":"bundles/manifest.json"}"#,
            r#"{"entities":[]}"#,
        );
        fs::write(dir.path().join("assets/a.svg"), b"a").unwrap();
        fs::write(
            dir.path().join("assets/manifest.json"),
            r#"{"version":1,"assets":[{"id":"asset://same","source":"assets/a.svg","kind":"texture2d","bundle":"content"},{"id":"asset://same","source":"assets/a.svg","kind":"texture2d","bundle":"content"}]}"#,
        )
        .unwrap();
        assert_eq!(
            super::manifest(dir.path()).diagnostics[0].code,
            "ASSET_MANIFEST_DUPLICATE_ID"
        );
        assert_eq!(
            read(dir.path(), "asset://same", None, None).diagnostics[0].code,
            "ASSET_MANIFEST_DUPLICATE_ID"
        );
        assert_eq!(
            describe_asset(dir.path(), "asset://same").diagnostics[0].code,
            "ASSET_MANIFEST_DUPLICATE_ID"
        );
    }

    #[test]
    fn companion_path_safety_is_shared_by_inspect_and_pack() {
        let dir = tempdir().unwrap();
        fs::create_dir_all(dir.path().join("assets")).unwrap();
        write_project(
            dir.path(),
            r#"{"name":"asset-companion-path","main_scene":"scenes/main.scene.json","asset_manifest":"assets/manifest.json","bundle_manifest":"bundles/manifest.json"}"#,
            r#"{"entities":[]}"#,
        );
        fs::write(dir.path().join("assets/a.svg"), b"a").unwrap();
        fs::write(
            dir.path().join("assets/manifest.json"),
            r#"{"version":1,"assets":[{"id":"asset://a","source":"assets/a.svg","kind":"texture2d","bundle":"content","files":["../outside.atlas"]}]}"#,
        )
        .unwrap();
        assert_eq!(
            inspect(dir.path()).diagnostics[0].code,
            "ASSET_SOURCE_OUTSIDE_PROJECT"
        );
        let packed = pack_project(dir.path(), None);
        assert!(!packed.ok, "out-of-scope companion must not be packed");
        assert!(!packed.diagnostics.is_empty());
    }
}
