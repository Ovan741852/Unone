//! Read a declared asset's verified bytes from the active bundle generation.

use std::{fs, path::Path};

use serde::Serialize;

use super::declaration::{
    AssetManifest, AssetSpec, load_active_asset_manifest, load_declared_manifest,
};
use crate::{
    bundle::{BundleManager, digest_bytes},
    diagnostics::{ActionSuggestion, Diagnostic, EngineResult},
    project::ProjectPaths,
};

#[derive(Debug, Clone, Serialize)]
pub struct AssetReadReport {
    pub project: String,
    pub asset: AssetSpec,
    /// Companion file that was read, when the request was not for the source.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    pub bundle_generation: u64,
    pub size_bytes: u64,
    pub sha256: String,
    pub output: Option<String>,
    pub host_responsibilities: Vec<String>,
}

/// Verified native-local bytes and their matching active declaration.
/// This Rust-only value is not a JSON report; decoding remains a host concern.
#[derive(Debug)]
pub struct ResolvedAssetBytes {
    pub project: String,
    pub asset: AssetSpec,
    pub bundle_generation: u64,
    pub bytes: Vec<u8>,
}

/// Resolve one declared asset from the project's active bundle generation.
///
/// This is the native half of the cross-host asset contract: the same asset id
/// must produce the same bytes and digest in the Web host and here. The engine
/// verifies the complete active declaration, bundle/archive integrity and the
/// observation token; decoding, texture upload and download policy stay in each host.
pub fn read(
    project_root: impl AsRef<Path>,
    asset_id: &str,
    file: Option<&str>,
    output: Option<&Path>,
) -> EngineResult<AssetReadReport> {
    read_with_observation_hook(project_root, asset_id, file, output, || {})
}

/// Resolve a primary or declared companion with matching authoring/active specs.
/// A changing manifest or active record fails before bytes reach the caller.
pub fn resolve_asset_bytes(
    project_root: impl AsRef<Path>,
    asset_id: &str,
    file: Option<&str>,
) -> Result<ResolvedAssetBytes, Box<Diagnostic>> {
    resolve_asset_bytes_with_observation_hook(project_root, asset_id, file, || {})
}

// A private hook makes external host-state changes deterministic in tests.
fn resolve_asset_bytes_with_observation_hook(
    project_root: impl AsRef<Path>,
    asset_id: &str,
    file: Option<&str>,
    after_read: impl FnOnce(),
) -> Result<ResolvedAssetBytes, Box<Diagnostic>> {
    let (config, paths) = ProjectPaths::discover(project_root)?;
    let manifest = load_declared_manifest(&paths)?;
    let asset = authoring_spec(&manifest, asset_id)?;
    let manager = BundleManager::from_project(&paths.root)?;
    let observation_before = manager.observation_token()?;
    let Some(bundle_generation) = manager.active_generation()? else {
        return Err(Box::new(Diagnostic::error(
            "BUNDLE_GENERATION_MISMATCH",
            "No bundle generation is active",
            "A generation must be installed and activated before reading assets.",
        )));
    };
    let active_manifest = load_active_asset_manifest(&paths.root, &manager)?;
    let active_asset = matching_active_spec(&active_manifest, asset, bundle_generation)?;
    let resolved = requested_spec(active_asset, file)?;
    let bytes = manager.read_active_asset(&resolved)?;
    after_read();
    let observation_after = manager.observation_token()?;
    if observation_before != observation_after {
        let mut diagnostic = Diagnostic::error(
            "BUNDLE_GENERATION_MISMATCH",
            "Active observation changed during asset read",
            "The bundle manifest or active record changed during the read; metadata, generation, and bytes cannot be confirmed to come from the same observation, so no output was written.",
        );
        diagnostic.facts = serde_json::json!({
            "asset_id": asset_id,
            "generation": bundle_generation,
            "observation_token_before": observation_before,
            "observation_token_after": observation_after,
        });
        return Err(Box::new(diagnostic));
    }
    Ok(ResolvedAssetBytes {
        project: config.name,
        asset: active_asset.clone(),
        bundle_generation,
        bytes,
    })
}

/// The authoring declaration of `asset_id`; the engine never guesses one.
fn authoring_spec<'a>(manifest: &'a AssetManifest, asset_id: &str) -> Result<&'a AssetSpec, Box<Diagnostic>> {
    if let Some(asset) = manifest
        .assets
        .iter()
        .find(|candidate| candidate.id == asset_id)
    {
        return Ok(asset);
    }
    let mut diagnostic = Diagnostic::error(
        "ASSET_ID_NOT_DECLARED",
        "Asset manifest does not contain this asset id",
        format!(
            "The manifest does not declare asset '{asset_id}'; the engine will not guess the asset source."
        ),
    );
    diagnostic.facts = serde_json::json!({
        "asset_id": asset_id,
        "declared": manifest
            .assets
            .iter()
            .map(|asset| asset.id.clone())
            .collect::<Vec<_>>(),
    });
    diagnostic.suggested_actions.push(ActionSuggestion {
        action: "inspect_assets".to_string(),
        description: "List currently declared and scene-referenced asset ids.".to_string(),
        command: Some("game asset inspect --json".to_string()),
    });
    Err(Box::new(diagnostic))
}

/// The active generation's declaration of the asset, which must equal the
/// authoring one in full: authoring metadata is never combined with active
/// bytes.
fn matching_active_spec<'a>(
    active_manifest: &'a AssetManifest,
    asset: &AssetSpec,
    bundle_generation: u64,
) -> Result<&'a AssetSpec, Box<Diagnostic>> {
    let asset_id = &asset.id;
    let active_asset = active_manifest
        .assets
        .iter()
        .find(|candidate| candidate.id == *asset_id);
    if let Some(active_asset) = active_asset
        && active_asset == asset
    {
        return Ok(active_asset);
    }
    let mut diagnostic = Diagnostic::error(
        "BUNDLE_GENERATION_MISMATCH",
        "Asset declaration does not match the active generation",
        format!(
            "The complete declaration for asset '{asset_id}' in the active asset manifest must match the authoring declaration; authoring metadata will not be combined with active bytes."
        ),
    );
    diagnostic.facts = serde_json::json!({
        "asset_id": asset_id,
        "generation": bundle_generation,
        "authoring_asset": asset,
        "active_asset": active_asset,
    });
    Err(Box::new(diagnostic))
}

/// The declaration to read: the asset itself, or with a declared companion
/// file as its source.
fn requested_spec(active_asset: &AssetSpec, file: Option<&str>) -> Result<AssetSpec, Box<Diagnostic>> {
    let mut resolved = active_asset.clone();
    let Some(file) = file else {
        return Ok(resolved);
    };
    if !active_asset.files.iter().any(|candidate| candidate == file) {
        let asset_id = &active_asset.id;
        let mut diagnostic = Diagnostic::error(
            "ASSET_FILE_NOT_DECLARED",
            "Asset has not declared this companion file",
            format!(
                "The files for asset '{asset_id}' do not include '{file}'; the engine will not read undeclared content."
            ),
        );
        diagnostic.facts = serde_json::json!({
            "asset_id": asset_id,
            "requested": file,
            "declared": active_asset.files,
        });
        return Err(Box::new(diagnostic));
    }
    resolved.source = file.to_string();
    Ok(resolved)
}

fn read_with_observation_hook(
    project_root: impl AsRef<Path>,
    asset_id: &str,
    file: Option<&str>,
    output: Option<&Path>,
    after_read: impl FnOnce(),
) -> EngineResult<AssetReadReport> {
    let ResolvedAssetBytes {
        project,
        asset,
        bundle_generation,
        bytes,
    } = match resolve_asset_bytes_with_observation_hook(project_root, asset_id, file, after_read) {
        Ok(resolved) => resolved,
        Err(diagnostic) => return EngineResult::failure(*diagnostic),
    };
    let mut effects = Vec::new();
    let written = match output {
        Some(path) => {
            if let Err(diagnostic) = write_output(path, &bytes) {
                return EngineResult::failure(*diagnostic);
            }
            effects.push(format!(
                "asset '{}' ({}) written to {}",
                asset.id,
                file.unwrap_or(&asset.source),
                path.display()
            ));
            Some(path.display().to_string())
        }
        None => None,
    };
    let mut result = EngineResult::success(AssetReadReport {
        project,
        asset,
        file: file.map(str::to_string),
        bundle_generation,
        size_bytes: bytes.len() as u64,
        sha256: digest_bytes(&bytes),
        output: written,
        host_responsibilities: vec![
            "Decoding and GPU resource lifetime belong to the host.".to_string(),
            "Downloading, retries, cache capacity, and CDN policy belong to the host.".to_string(),
            "The engine only verifies the integrity of the bundle and archive entry.".to_string(),
        ],
    });
    result.effects = effects;
    result
}

/// Writes the bytes to `path`, creating its directory first.
fn write_output(path: &Path, bytes: &[u8]) -> Result<(), Box<Diagnostic>> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
        && let Err(error) = fs::create_dir_all(parent)
    {
        return Err(Box::new(Diagnostic::error(
            "ASSET_OUTPUT_WRITE_FAILED",
            "Unable to create asset output directory",
            format!("{}: {}", parent.display(), error),
        )));
    }
    fs::write(path, bytes).map_err(|error| {
        Box::new(Diagnostic::error(
            "ASSET_OUTPUT_WRITE_FAILED",
            "Unable to write asset contents",
            format!("{}: {}", path.display(), error),
        ))
    })
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::tempdir;

    use super::{read, read_with_observation_hook};
    use crate::asset::workflow_test_support::{
        bundle_manifest, cache_path, installed_project, replace_installed_bundle, write_project,
    };
    use crate::bundle::{BundleManager, pack_project};

    #[test]
    fn reads_primary_and_companions_with_verified_active_metadata() {
        let dir = installed_project();
        let exports = tempdir().unwrap();
        // Authoring byte changes alone do not authorize a source fallback.
        fs::write(dir.path().join("assets/a.svg"), b"unpacked-primary").unwrap();
        fs::write(dir.path().join("assets/a.atlas"), b"unpacked-atlas").unwrap();
        for (file, expected) in [
            (None, b"primary".as_slice()),
            (Some("assets/a.atlas"), b"atlas".as_slice()),
            (Some("assets/a.png"), b"page".as_slice()),
        ] {
            let output = exports.path().join("export.bin");
            let result = read(dir.path(), "asset://a", file, Some(&output));
            assert!(result.ok, "{result:?}");
            let report = result.value.unwrap();
            assert_eq!(report.asset.kind, "texture2d");
            assert_eq!(report.asset.source, "assets/a.svg");
            assert_eq!(report.asset.files, vec!["assets/a.atlas", "assets/a.png"]);
            assert_eq!(report.file.as_deref(), file);
            assert_eq!(report.bundle_generation, 1);
            assert_eq!(report.sha256, crate::bundle::digest_bytes(expected));
            assert_eq!(report.size_bytes, expected.len() as u64);
            assert_eq!(fs::read(output).unwrap(), expected);
        }
        let undeclared = read(dir.path(), "asset://a", Some("assets/other.png"), None);
        assert!(!undeclared.ok);
        assert_eq!(undeclared.diagnostics[0].code, "ASSET_FILE_NOT_DECLARED");
    }

    #[test]
    fn read_rejects_every_unpacked_asset_spec_change_before_export() {
        let dir = installed_project();
        let manifest_path = dir.path().join("assets/manifest.json");
        let original: serde_json::Value =
            serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
        let output = dir.path().join("existing-export.bin");
        fs::write(&output, b"keep-existing-output").unwrap();
        let new_output = dir.path().join("uncreated-export/result.bin");
        for (field, value) in [
            (
                "encoding",
                serde_json::json!({"format":"svg","mime":"image/svg+xml","decoder":"image","companions":[
                    {"path":"assets/a.atlas","role":"atlas","mime":"text/plain"},
                    {"path":"assets/a.png","role":"texture","mime":"image/png"}
                ]}),
            ),
            ("kind", serde_json::json!("spine")),
            ("source", serde_json::json!("assets/moved.svg")),
            ("bundle", serde_json::json!("other")),
            ("files", serde_json::json!([])),
            (
                "files",
                serde_json::json!(["assets/a.atlas", "assets/a.png", "assets/new.png"]),
            ),
            (
                "files",
                serde_json::json!(["assets/a.png", "assets/a.atlas"]),
            ),
        ] {
            let mut changed = original.clone();
            changed["assets"][0][field] = value;
            fs::write(&manifest_path, serde_json::to_vec(&changed).unwrap()).unwrap();
            for (file, destination) in [(None, &output), (Some("assets/a.atlas"), &new_output)] {
                let result = read(dir.path(), "asset://a", file, Some(destination));
                assert!(!result.ok, "{field}: {result:?}");
                assert!(result.value.is_none());
                assert!(result.effects.is_empty());
                assert_eq!(result.diagnostics[0].code, "BUNDLE_GENERATION_MISMATCH");
                assert_eq!(
                    result.diagnostics[0].facts["active_asset"],
                    original["assets"][0]
                );
                assert_eq!(fs::read(&output).unwrap(), b"keep-existing-output");
                assert!(!new_output.parent().unwrap().exists());
            }
        }
    }

    #[test]
    fn read_validates_missing_and_invalid_active_declarations_before_export() {
        let valid = serde_json::json!({
            "id": "asset://a", "source": "assets/a.svg", "kind": "texture2d",
            "bundle": "content", "files": ["assets/a.atlas", "assets/a.png"]
        });
        let mut invalid_kind = valid.clone();
        invalid_kind["kind"] = serde_json::json!("unknown");
        let mut unsafe_companion = valid.clone();
        unsafe_companion["files"] = serde_json::json!(["../outside.png"]);
        for (bytes, code) in [
            (b"not-json".to_vec(), "ASSET_ACTIVE_MANIFEST_INVALID"),
            (
                serde_json::to_vec(&serde_json::json!({"version":1,"assets":[]})).unwrap(),
                "BUNDLE_GENERATION_MISMATCH",
            ),
            (
                serde_json::to_vec(
                    &serde_json::json!({"version":1,"assets":[valid.clone(), valid.clone()]}),
                )
                .unwrap(),
                "ASSET_MANIFEST_DUPLICATE_ID",
            ),
            (
                serde_json::to_vec(&serde_json::json!({"version":1,"assets":[invalid_kind]}))
                    .unwrap(),
                "ASSET_SPEC_INVALID",
            ),
            (
                serde_json::to_vec(&serde_json::json!({"version":1,"assets":[unsafe_companion]}))
                    .unwrap(),
                "ASSET_SOURCE_OUTSIDE_PROJECT",
            ),
            (
                serde_json::to_vec(&serde_json::json!({"version":2,"assets":[valid]})).unwrap(),
                "ASSET_MANIFEST_VERSION_INVALID",
            ),
        ] {
            let dir = installed_project();
            replace_installed_bundle(dir.path(), "asset-manifest", &bytes);
            let output = dir.path().join("export/result.bin");
            for file in [None, Some("assets/a.atlas")] {
                let result = read(dir.path(), "asset://a", file, Some(&output));
                assert!(!result.ok, "{code}: {result:?}");
                assert_eq!(result.diagnostics[0].code, code);
                assert!(result.effects.is_empty());
                assert!(!output.parent().unwrap().exists());
            }
        }
    }

    #[test]
    fn read_requires_verified_reserved_manifest_bundle_before_export() {
        for (failure, code) in [
            ("missing_bundle", "BUNDLE_NOT_FOUND"),
            ("cache_miss", "BUNDLE_CACHE_MISS"),
            ("cache_corrupt", "BUNDLE_CACHE_CORRUPT"),
        ] {
            let dir = installed_project();
            let manager = BundleManager::from_project(dir.path()).unwrap();
            match failure {
                "missing_bundle" => {
                    let mut manifest = bundle_manifest(dir.path());
                    manifest.bundles.retain(|spec| spec.id != "asset-manifest");
                    for spec in &mut manifest.bundles {
                        spec.dependencies.retain(|id| id != "asset-manifest");
                    }
                    fs::write(
                        dir.path().join("bundles/manifest.json"),
                        serde_json::to_vec(&manifest).unwrap(),
                    )
                    .unwrap();
                    let installed = manager.install("content");
                    assert!(installed.ok, "{installed:?}");
                }
                "cache_miss" => fs::remove_file(cache_path(dir.path(), "asset-manifest")).unwrap(),
                "cache_corrupt" => {
                    fs::write(cache_path(dir.path(), "asset-manifest"), b"corrupt").unwrap()
                }
                _ => unreachable!(),
            }
            let output = dir.path().join("export.bin");
            fs::write(&output, b"keep-existing-output").unwrap();
            let result = read(dir.path(), "asset://a", None, Some(&output));
            assert!(!result.ok, "{failure}: {result:?}");
            assert_eq!(result.diagnostics[0].code, code);
            assert!(result.effects.is_empty());
            assert_eq!(fs::read(&output).unwrap(), b"keep-existing-output");
        }
    }

    #[test]
    fn read_rejects_observation_changes_and_token_errors_before_export() {
        for change in ["generation", "manifest", "corrupt_record"] {
            for file in [None, Some("assets/a.atlas")] {
                let dir = installed_project();
                let output = dir.path().join("export.bin");
                fs::write(&output, b"keep-existing-output").unwrap();
                let result = read_with_observation_hook(
                    dir.path(),
                    "asset://a",
                    file,
                    Some(&output),
                    || match change {
                        "generation" => {
                            fs::write(dir.path().join("assets/a.svg"), b"new-primary").unwrap();
                            fs::write(dir.path().join("assets/a.atlas"), b"new-atlas").unwrap();
                            let packed = pack_project(dir.path(), None);
                            assert!(packed.ok, "{packed:?}");
                            let installed = BundleManager::from_project(dir.path())
                                .unwrap()
                                .install("content");
                            assert!(installed.ok, "{installed:?}");
                        }
                        "manifest" => {
                            let path = dir.path().join("bundles/manifest.json");
                            let mut bytes = fs::read(&path).unwrap();
                            bytes.push(b'\n');
                            fs::write(path, bytes).unwrap();
                        }
                        "corrupt_record" => {
                            fs::write(
                                dir.path().join(
                                    ".unone/active/bundles/generation-00000000000000000001.json",
                                ),
                                b"corrupt",
                            )
                            .unwrap();
                        }
                        _ => unreachable!(),
                    },
                );
                assert!(!result.ok, "{change}: {result:?}");
                assert!(result.value.is_none());
                assert!(result.effects.is_empty());
                assert_eq!(result.diagnostics.len(), 1);
                assert_eq!(
                    result.diagnostics[0].code,
                    if change == "corrupt_record" {
                        "BUNDLE_ACTIVE_GENERATION_UNREADABLE"
                    } else {
                        "BUNDLE_GENERATION_MISMATCH"
                    }
                );
                assert_eq!(fs::read(&output).unwrap(), b"keep-existing-output");
                if change == "generation" {
                    let next = read(dir.path(), "asset://a", file, None);
                    assert!(next.ok, "{next:?}");
                    let next = next.value.unwrap();
                    assert_eq!(next.bundle_generation, 2);
                    let expected = if file.is_some() {
                        b"new-atlas".as_slice()
                    } else {
                        b"new-primary".as_slice()
                    };
                    assert_eq!(next.sha256, crate::bundle::digest_bytes(expected));
                }
            }
        }
    }

    #[test]
    fn reads_declared_asset_from_the_active_generation_and_reports_its_digest() {
        let dir = tempdir().unwrap();
        write_project(
            dir.path(),
            r#"{"name":"AssetReadCli","entry_script":"scripts/main.luau","main_scene":"scenes/main.scene.json","asset_manifest":"assets/manifest.json"}"#,
            r#"{"entities":[{"id":"bird","sprite":{"asset":"asset://bird"}}]}"#,
        );
        fs::create_dir_all(dir.path().join("scripts")).unwrap();
        fs::write(
            dir.path().join("scripts/main.luau"),
            "return {}
",
        )
        .unwrap();
        fs::create_dir_all(dir.path().join("assets")).unwrap();
        fs::write(dir.path().join("assets/bird.svg"), b"<svg>bird</svg>").unwrap();
        fs::write(
            dir.path().join("assets/manifest.json"),
            r#"{"version":1,"assets":[{"id":"asset://bird","source":"assets/bird.svg","kind":"texture2d","bundle":"content"}]}"#,
        )
        .unwrap();
        assert!(pack_project(dir.path(), None).ok);

        let before_install = read(dir.path(), "asset://bird", None, None);
        assert!(!before_install.ok);
        assert_eq!(
            before_install.diagnostics[0].code,
            "BUNDLE_GENERATION_MISMATCH"
        );

        assert!(
            BundleManager::from_project(dir.path())
                .unwrap()
                .install("content")
                .ok
        );

        let output = dir.path().join("out/bird.svg");
        let result = read(dir.path(), "asset://bird", None, Some(&output));
        assert!(result.ok, "{:?}", result.diagnostics);
        let report = result.value.unwrap();
        assert_eq!(report.asset.id, "asset://bird");
        assert_eq!(report.bundle_generation, 1);
        assert_eq!(report.size_bytes, 15);
        assert_eq!(
            report.sha256,
            crate::bundle::digest_bytes(b"<svg>bird</svg>")
        );
        assert_eq!(fs::read(&output).unwrap(), b"<svg>bird</svg>");

        let unknown = read(dir.path(), "asset://missing", None, None);
        assert!(!unknown.ok);
        assert_eq!(unknown.diagnostics[0].code, "ASSET_ID_NOT_DECLARED");
    }
}
