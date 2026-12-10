use std::{collections::{BTreeMap, BTreeSet}, path::{Path, PathBuf}};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::diagnostics::Diagnostic;
use crate::project::resolve_project_path;

mod archive;
mod atomic;
mod manager;
mod pack;
mod verify;

pub use archive::{ASSET_ARCHIVE_VERSION, AssetArchiveEntry, build_bundle_archive, read_asset_from_archive};
pub use manager::{BundleManager, BundleReport};
pub use pack::{BundlePackReport, pack_project};
pub use verify::{BundleFetcher, BundleVerification, BundleVerifier};

#[cfg(test)]
use archive::BUNDLE_ARCHIVE_MAGIC;
use atomic::{replace_staged_file, write_atomic};
use verify::LocalBundleFetcher;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct BundleManifest {
    pub version: u32,
    pub bundles: Vec<BundleSpec>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct BundleSpec {
    pub id: String,
    pub version: String,
    pub source: String,
    pub sha256: String,
    pub size_bytes: u64,
    #[serde(default)]
    pub dependencies: Vec<String>,
}

const MAX_SAFE_BUNDLE_SIZE: u64 = 9_007_199_254_740_991;

fn validate_bundle_manifest(manifest: &BundleManifest) -> Result<(), Box<Diagnostic>> {
    if manifest.bundles.is_empty() {
        return Err(Box::new(Diagnostic::error(
            "BUNDLE_MANIFEST_EMPTY",
            "Bundle manifest has no activatable bundles",
            "Bundle activation requires at least one bundle; an empty active generation is not created.",
        )));
    }
    let mut ids = BTreeSet::new();
    for spec in &manifest.bundles {
        validate_spec(spec, &mut ids)?;
    }
    let specs = manifest
        .bundles
        .iter()
        .map(|spec| (spec.id.clone(), spec))
        .collect::<BTreeMap<_, _>>();
    let mut visiting = BTreeSet::new();
    let mut visited = BTreeSet::new();
    for spec in &manifest.bundles {
        validate_dependency_graph(&spec.id, &specs, &mut visiting, &mut visited)?;
    }
    Ok(())
}

/// One manifest entry: a new non-empty id, a source, valid integrity
/// fields and no empty dependency id.
fn validate_spec(spec: &BundleSpec, ids: &mut BTreeSet<String>) -> Result<(), Box<Diagnostic>> {
    if spec.id.trim().is_empty() {
        return Err(Box::new(Diagnostic::error(
            "BUNDLE_MANIFEST_INVALID",
            "Bundle id cannot be empty",
            "Every id in the bundle manifest must be a non-empty string.",
        )));
    }
    if !ids.insert(spec.id.clone()) {
        let mut diagnostic = Diagnostic::error(
            "BUNDLE_MANIFEST_DUPLICATE_ID",
            "Bundle manifest contains a duplicate bundle id",
            format!("Bundle id '{}' may be declared only once.", spec.id),
        );
        diagnostic.facts = serde_json::json!({"bundle_id": spec.id});
        return Err(Box::new(diagnostic));
    }
    if spec.source.trim().is_empty() {
        return Err(Box::new(Diagnostic::error(
            "BUNDLE_MANIFEST_INVALID",
            "Bundle source cannot be empty",
            format!("Bundle '{}' must declare a source.", spec.id),
        )));
    }
    if spec.size_bytes > MAX_SAFE_BUNDLE_SIZE || !is_valid_sha256(&spec.sha256) {
        let mut diagnostic = Diagnostic::error(
            "BUNDLE_MANIFEST_INVALID",
            "Bundle integrity fields are invalid",
            format!(
                "Bundle '{}' size_bytes must be a safe non-negative integer and sha256 must be a lowercase 64-character SHA-256.",
                spec.id
            ),
        );
        diagnostic.facts = serde_json::json!({
            "bundle_id": spec.id,
            "size_bytes": spec.size_bytes,
            "sha256": spec.sha256,
        });
        return Err(Box::new(diagnostic));
    }
    if spec
        .dependencies
        .iter()
        .any(|dependency| dependency.trim().is_empty())
    {
        return Err(Box::new(Diagnostic::error(
            "BUNDLE_MANIFEST_INVALID",
            "Bundle dependency id cannot be empty",
            format!("Bundle '{}' dependencies contain an empty id.", spec.id),
        )));
    }
    Ok(())
}

fn validate_dependency_graph(
    id: &str,
    specs: &BTreeMap<String, &BundleSpec>,
    visiting: &mut BTreeSet<String>,
    visited: &mut BTreeSet<String>,
) -> Result<(), Box<Diagnostic>> {
    if visited.contains(id) {
        return Ok(());
    }
    if visiting.contains(id) {
        let mut diagnostic = Diagnostic::error(
            "BUNDLE_DEPENDENCY_CYCLE",
            "Bundle dependency cycle detected",
            format!("The dependencies of bundle '{id}' form a cycle."),
        );
        diagnostic.facts = serde_json::json!({"bundle_id": id});
        return Err(Box::new(diagnostic));
    }
    let Some(spec) = specs.get(id) else {
        let mut diagnostic = Diagnostic::error(
            "BUNDLE_DEPENDENCY_NOT_FOUND",
            "Bundle dependency not found",
            format!("The manifest does not contain dependency bundle '{id}'."),
        );
        diagnostic.facts = serde_json::json!({"dependency": id});
        return Err(Box::new(diagnostic));
    };
    visiting.insert(id.to_string());
    for dependency in &spec.dependencies {
        validate_dependency_graph(dependency, specs, visiting, visited)?;
    }
    visiting.remove(id);
    visited.insert(id.to_string());
    Ok(())
}

fn is_valid_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

enum InstallSelection {
    Id(String),
    All,
}

fn validate_selection(
    bundle_id: Option<&str>,
    all: bool,
) -> Result<InstallSelection, Box<Diagnostic>> {
    match (bundle_id, all) {
        (Some(id), false) if !id.trim().is_empty() => Ok(InstallSelection::Id(id.to_string())),
        (None, true) => Ok(InstallSelection::All),
        (Some(_), false) => Err(Box::new(Diagnostic::error(
            "BUNDLE_SELECTION_INVALID",
            "Bundle install id cannot be empty",
            "Provide a non-empty id or use --all; do not omit both or provide both.",
        ))),
        _ => Err(Box::new(Diagnostic::error(
            "BUNDLE_SELECTION_INVALID",
            "Bundle install must select exactly one of id or all",
            "Provide an id or --all; do not omit both or provide both.",
        ))),
    }
}

fn select_roots(
    manifest: &BundleManifest,
    selection: InstallSelection,
) -> Result<Vec<&BundleSpec>, Box<Diagnostic>> {
    match selection {
        InstallSelection::All => Ok(manifest.bundles.iter().collect()),
        InstallSelection::Id(bundle_id) => {
            let Some(spec) = manifest
                .bundles
                .iter()
                .find(|candidate| candidate.id == bundle_id)
            else {
                let mut diagnostic = Diagnostic::error(
                    "BUNDLE_NOT_FOUND",
                    "Requested bundle was not found",
                    format!("The manifest does not contain bundle '{bundle_id}'."),
                );
                diagnostic.facts = serde_json::json!({
                    "bundle_id": bundle_id,
                    "available": manifest
                        .bundles
                        .iter()
                        .map(|spec| &spec.id)
                        .collect::<Vec<_>>(),
                });
                return Err(Box::new(diagnostic));
            };
            Ok(vec![spec])
        }
    }
}

fn resolve_bundle_source(
    root: &Path,
    label: &str,
    source: &str,
) -> Result<PathBuf, Box<Diagnostic>> {
    resolve_project_path(root, source).map_err(|diagnostic| {
        let mut diagnostic = *diagnostic;
        diagnostic.code = "BUNDLE_SOURCE_OUTSIDE_PROJECT".to_string();
        diagnostic.summary = "Bundle source is outside the project root".to_string();
        diagnostic.explanation = format!(
            "{label} path '{source}' must be a safe project-relative path: {}",
            diagnostic.explanation
        );
        Box::new(diagnostic)
    })
}

fn normalize_relative_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn normalize_source_path(source: &str) -> String {
    normalize_relative_path(Path::new(source))
}

pub(crate) fn digest_bytes(bytes: &[u8]) -> String {
    hex_digest(&Sha256::digest(bytes))
}

fn hex_digest(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use std::{
        collections::BTreeMap,
        fs,
        io::Cursor,
        path::{Path, PathBuf},
    };

    use tempfile::tempdir;

    use crate::{asset::AssetSpec, diagnostics::Diagnostic};

    use super::{
        BUNDLE_ARCHIVE_MAGIC, BundleFetcher, BundleManager, BundleManifest, BundleSpec,
        BundleVerifier, build_bundle_archive, pack_project, read_asset_from_archive,
        validate_bundle_manifest,
    };

    #[test]
    fn accepts_only_portable_project_relative_bundle_sources() {
        let directory = tempdir().unwrap();
        assert!(crate::project::resolve_project_path(directory.path(), "assets/bird.svg").is_ok());
        for source in [
            "",
            "/etc/passwd",
            r"\Windows\system32.dll",
            "C:/outside/file.bundle",
            "assets/../outside.bundle",
            "assets/./bird.svg",
        ] {
            assert!(
                crate::project::resolve_project_path(directory.path(), source).is_err(),
                "source should be rejected: {source}"
            );
        }
    }

    #[test]
    fn incremental_verifier_accepts_multiple_chunks() {
        let content = b"chunk-a-chunk-b";
        let spec = BundleSpec {
            id: "chunked".to_string(),
            version: "1".to_string(),
            source: "memory".to_string(),
            sha256: digest(content),
            size_bytes: content.len() as u64,
            dependencies: vec![],
        };
        let mut verifier = BundleVerifier::new(&spec);
        verifier.update(b"chunk-a-");
        verifier.update(b"chunk-b");
        let result = verifier.finish().unwrap();
        assert_eq!(result.bundle_id, "chunked");
        assert_eq!(result.size_bytes, content.len() as u64);
        assert_eq!(result.sha256, spec.sha256);
    }

    #[test]
    fn packs_minimal_project_and_only_increments_version_when_content_changes() {
        let dir = tempdir().unwrap();
        fs::create_dir_all(dir.path().join("scripts")).unwrap();
        fs::create_dir_all(dir.path().join("scenes")).unwrap();
        fs::write(
            dir.path().join("project.unone.json"),
            br#"{"name":"PackFixture","entry_script":"scripts/main.luau","main_scene":"scenes/main.scene.json"}"#,
        )
        .unwrap();
        fs::write(dir.path().join("scripts/main.luau"), b"return {}\n").unwrap();
        fs::write(
            dir.path().join("scenes/main.scene.json"),
            br#"{"entities":[]}"#,
        )
        .unwrap();

        let first = pack_project(dir.path(), None);
        assert!(first.ok);
        let first = first.value.unwrap();
        assert_eq!(first.manifest_version, 1);
        assert!(first.manifest_changed);
        assert!(first.project_config_changed);
        assert_eq!(first.bundles.len(), 3);
        assert!(dir.path().join("bundles/manifest.json").is_file());

        let second = pack_project(dir.path(), None);
        assert!(second.ok);
        let second = second.value.unwrap();
        assert_eq!(second.manifest_version, 1);
        assert!(!second.manifest_changed);
        assert!(!second.project_config_changed);

        fs::write(
            dir.path().join("scripts/main.luau"),
            b"return {changed=true}\n",
        )
        .unwrap();
        let third = pack_project(dir.path(), None);
        assert!(third.ok);
        assert_eq!(third.value.unwrap().manifest_version, 2);
    }

    #[test]
    fn pack_rejects_invalid_main_scene_without_asset_manifest_before_writes() {
        let dir = tempdir().unwrap();
        fs::create_dir_all(dir.path().join("scripts")).unwrap();
        fs::create_dir_all(dir.path().join("scenes")).unwrap();
        fs::write(
            dir.path().join("project.unone.json"),
            br#"{"name":"InvalidScenePack","entry_script":"scripts/main.luau","main_scene":"scenes/main.scene.json"}"#,
        )
        .unwrap();
        fs::write(dir.path().join("scripts/main.luau"), b"return {}\n").unwrap();
        fs::write(
            dir.path().join("scenes/main.scene.json"),
            br#"{"entities":[],"typo":true}"#,
        )
        .unwrap();
        let config_before = fs::read(dir.path().join("project.unone.json")).unwrap();
        let scene_before = fs::read(dir.path().join("scenes/main.scene.json")).unwrap();

        let result = pack_project(dir.path(), None);

        assert!(!result.ok);
        assert_eq!(result.diagnostics[0].code, "SCENE_INVALID");
        assert_eq!(result.diagnostics[0].facts["source_kind"], "disk_scene");
        assert_eq!(result.diagnostics[0].facts["location_scope"], "scene_file");
        assert_eq!(
            fs::read(dir.path().join("project.unone.json")).unwrap(),
            config_before
        );
        assert_eq!(
            fs::read(dir.path().join("scenes/main.scene.json")).unwrap(),
            scene_before
        );
        assert!(!dir.path().join("bundles").exists());
    }

    #[test]
    fn packs_asset_archive_deterministically_and_declares_generated_bundle() {
        let dir = tempdir().unwrap();
        fs::create_dir_all(dir.path().join("scripts")).unwrap();
        fs::create_dir_all(dir.path().join("scenes")).unwrap();
        fs::create_dir_all(dir.path().join("assets")).unwrap();
        fs::write(
            dir.path().join("project.unone.json"),
            br#"{"name":"AssetPackFixture","entry_script":"scripts/main.luau","main_scene":"scenes/main.scene.json","asset_manifest":"assets/manifest.json"}"#,
        )
        .unwrap();
        fs::write(dir.path().join("scripts/main.luau"), b"return {}\n").unwrap();
        fs::write(
            dir.path().join("scenes/main.scene.json"),
            br#"{"entities":[{"id":"bird","sprite":{"asset":"asset://bird"}}]}"#,
        )
        .unwrap();
        fs::write(dir.path().join("assets/bird.svg"), b"<svg>bird</svg>").unwrap();
        fs::write(
            dir.path().join("assets/manifest.json"),
            br#"{"version":1,"assets":[{"id":"asset://bird","source":"assets/bird.svg","kind":"texture2d","bundle":"content"},{"id":"asset://bird-alias","source":"assets/bird.svg","kind":"texture2d","bundle":"content"}]}"#,
        )
        .unwrap();

        let first = pack_project(dir.path(), None);
        assert!(first.ok);
        let first = first.value.unwrap();
        assert_eq!(first.bundles.len(), 5);
        let content = dir.path().join("bundles/content.bundle");
        let first_bytes = fs::read(&content).unwrap();
        assert!(first_bytes.starts_with(BUNDLE_ARCHIVE_MAGIC));
        let header_len_offset = BUNDLE_ARCHIVE_MAGIC.len();
        let header_len = u32::from_le_bytes(
            first_bytes[header_len_offset..header_len_offset + 4]
                .try_into()
                .unwrap(),
        ) as usize;
        let header_start = header_len_offset + 4;
        let header: serde_json::Value =
            serde_json::from_slice(&first_bytes[header_start..header_start + header_len]).unwrap();
        assert_eq!(header["version"], 1);
        assert_eq!(header["files"].as_array().unwrap().len(), 1);
        assert_eq!(header["files"][0]["path"], "assets/bird.svg");

        let second = pack_project(dir.path(), None);
        assert!(second.ok);
        let second = second.value.unwrap();
        assert_eq!(second.manifest_version, 1);
        assert!(!second.manifest_changed);
        assert_eq!(first_bytes, fs::read(content).unwrap());
    }

    #[test]
    fn asset_archive_deduplicates_same_bytes_but_rejects_path_collisions() {
        let archive = build_bundle_archive(vec![
            ("assets/bird.svg".to_string(), b"same asset".to_vec()),
            ("assets/bird.svg".to_string(), b"same asset".to_vec()),
        ])
        .unwrap();
        let header_len_offset = BUNDLE_ARCHIVE_MAGIC.len();
        let header_len = u32::from_le_bytes(
            archive[header_len_offset..header_len_offset + 4]
                .try_into()
                .unwrap(),
        ) as usize;
        let header_start = header_len_offset + 4;
        let header: serde_json::Value =
            serde_json::from_slice(&archive[header_start..header_start + header_len]).unwrap();
        assert_eq!(header["files"].as_array().unwrap().len(), 1);

        let error = build_bundle_archive(vec![
            ("assets/bird.svg".to_string(), b"first".to_vec()),
            ("assets/bird.svg".to_string(), b"different".to_vec()),
        ])
        .unwrap_err();
        assert!(error.contains("conflicting contents"));
    }

    #[test]
    fn validation_failure_does_not_leave_generated_outputs_or_config_mutation() {
        let dir = tempdir().unwrap();
        fs::create_dir_all(dir.path().join("scripts")).unwrap();
        fs::create_dir_all(dir.path().join("scenes")).unwrap();
        fs::create_dir_all(dir.path().join("assets")).unwrap();
        fs::create_dir_all(dir.path().join("bundles")).unwrap();
        fs::write(
            dir.path().join("project.unone.json"),
            br#"{"name":"AtomicPackFixture","entry_script":"scripts/main.luau","main_scene":"scenes/main.scene.json","asset_manifest":"assets/manifest.json"}"#,
        )
        .unwrap();
        fs::write(dir.path().join("scripts/main.luau"), b"return {}\n").unwrap();
        fs::write(
            dir.path().join("scenes/main.scene.json"),
            br#"{"entities":[{"id":"bird","sprite":{"asset":"asset://bird"}}]}"#,
        )
        .unwrap();
        fs::write(dir.path().join("assets/bird.svg"), b"<svg>bird</svg>").unwrap();
        fs::write(
            dir.path().join("assets/manifest.json"),
            br#"{"version":1,"assets":[{"id":"asset://bird","source":"assets/bird.svg","kind":"texture2d","bundle":"content"}]}"#,
        )
        .unwrap();
        fs::write(dir.path().join("bundles/manifest.json"), b"not-json").unwrap();
        let original_config = fs::read(dir.path().join("project.unone.json")).unwrap();

        let result = pack_project(dir.path(), None);

        assert!(!result.ok);
        assert_eq!(result.diagnostics[0].code, "BUNDLE_MANIFEST_INVALID");
        assert_eq!(
            fs::read(dir.path().join("project.unone.json")).unwrap(),
            original_config
        );
        assert!(!dir.path().join("bundles/content.bundle").exists());
    }

    #[test]
    fn pack_output_collision_rejects_manifest_over_every_authoring_input_without_writes() {
        for output in [
            "project.unone.json",
            "scripts/main.luau",
            "scenes/main.scene.json",
            "tests/smoke.json",
            "assets/manifest.json",
            "assets/bird.svg",
            "assets/bird.atlas",
        ] {
            let dir = tempdir().unwrap();
            write_pack_collision_project(dir.path(), None);
            assert_pack_collision_without_writes(dir.path(), Some(Path::new(output)));
        }
    }

    #[test]
    fn pack_output_collision_rejects_archives_and_staging_over_authoring_inputs() {
        for output in ["bundles/content.bundle", "bundles/content.bundle.part"] {
            for role in [
                "entry_script",
                "main_scene",
                "test_file",
                "asset_manifest",
                "primary",
                "companion",
            ] {
                let dir = tempdir().unwrap();
                write_pack_collision_project(dir.path(), Some((role, output)));
                assert_pack_collision_without_writes(dir.path(), None);
            }
        }
        for staged_input in ["bundles/manifest.json.part", "project.unone.json.part"] {
            let dir = tempdir().unwrap();
            write_pack_collision_project(dir.path(), Some(("companion", staged_input)));
            assert_pack_collision_without_writes(dir.path(), None);
        }
    }

    #[test]
    fn pack_output_collision_rejects_outputs_sharing_files_or_required_directories() {
        for output in [
            "bundles/content.bundle",
            "bundles/content.bundle.part",
            "bundles/content.bundle/nested.json",
            "bundles/content.bundle.part/nested.json",
            "project.unone.json.part",
        ] {
            let dir = tempdir().unwrap();
            write_pack_collision_project(dir.path(), None);
            assert_pack_collision_without_writes(dir.path(), Some(Path::new(output)));
        }
    }

    #[test]
    fn pack_output_collision_protects_missing_declared_tests() {
        let dir = tempdir().unwrap();
        write_pack_collision_project(dir.path(), None);
        let config_path = dir.path().join("project.unone.json");
        let mut config: serde_json::Value =
            serde_json::from_slice(&fs::read(&config_path).unwrap()).unwrap();
        config["test_files"] = serde_json::json!(["future/missing-test.json"]);
        fs::write(config_path, serde_json::to_vec(&config).unwrap()).unwrap();
        assert_pack_collision_without_writes(
            dir.path(),
            Some(Path::new("future/missing-test.json")),
        );
    }

    #[cfg(windows)]
    #[test]
    fn pack_output_collision_compares_windows_case_aliases() {
        let dir = tempdir().unwrap();
        write_pack_collision_project(dir.path(), None);
        assert_pack_collision_without_writes(dir.path(), Some(Path::new("ASSETS/MANIFEST.JSON")));
        assert_pack_collision_without_writes(dir.path(), Some(Path::new("BUNDLES/CONTENT.BUNDLE")));
    }

    #[cfg(unix)]
    #[test]
    fn pack_output_collision_compares_symlink_targets_and_missing_descendants() {
        use std::os::unix::fs::symlink;

        let dir = tempdir().unwrap();
        write_pack_collision_project(dir.path(), None);
        symlink(
            "assets/manifest.json",
            dir.path().join("manifest-alias.json"),
        )
        .unwrap();
        assert_pack_collision_without_writes(dir.path(), Some(Path::new("manifest-alias.json")));
        symlink("bundles", dir.path().join("bundle-alias")).unwrap();
        assert_pack_collision_without_writes(
            dir.path(),
            Some(Path::new("bundle-alias/content.bundle")),
        );
        symlink(
            "../assets/bird.atlas",
            dir.path().join("bundles/content.bundle.part"),
        )
        .unwrap();
        assert_pack_collision_without_writes(dir.path(), None);
    }

    #[test]
    fn pack_output_collision_allows_distinct_outputs_and_repacking() {
        let dir = tempdir().unwrap();
        write_pack_collision_project(dir.path(), None);
        let authoring_before = snapshot_pack_tree(dir.path());
        let output = Some(Path::new("build/custom-manifest.json"));
        let first = pack_project(dir.path(), output);
        assert!(first.ok, "{:?}", first.diagnostics);
        for (path, entry) in authoring_before {
            if path != Path::new("project.unone.json") && entry.0 == "file" {
                assert_eq!(fs::read(dir.path().join(path)).unwrap(), entry.1);
            }
        }
        let packed = snapshot_pack_tree(dir.path());
        let second = pack_project(dir.path(), output);
        assert!(second.ok, "{:?}", second.diagnostics);
        assert!(!second.value.unwrap().manifest_changed);
        assert_eq!(snapshot_pack_tree(dir.path()), packed);
    }

    fn assert_pack_collision_without_writes(root: &Path, output: Option<&Path>) {
        let before = snapshot_pack_tree(root);
        let result = pack_project(root, output);
        assert!(!result.ok, "output {output:?} unexpectedly succeeded");
        assert_eq!(
            result.diagnostics[0].code, "BUNDLE_OUTPUT_COLLISION",
            "output {output:?}: {:?}",
            result.diagnostics
        );
        assert!(result.effects.is_empty());
        assert_eq!(
            snapshot_pack_tree(root),
            before,
            "output {output:?} mutated project files"
        );
    }

    // Include directories and symlink entries so a failed preflight cannot hide
    // newly created output directories, temporary files or replaced aliases.
    fn snapshot_pack_tree(root: &Path) -> BTreeMap<PathBuf, (String, Vec<u8>)> {
        fn visit(
            root: &Path,
            directory: &Path,
            entries: &mut BTreeMap<PathBuf, (String, Vec<u8>)>,
        ) {
            for entry in fs::read_dir(directory).unwrap() {
                let entry = entry.unwrap();
                let path = entry.path();
                let file_type = entry.file_type().unwrap();
                let value = if file_type.is_symlink() {
                    (
                        "link",
                        fs::read_link(&path)
                            .unwrap()
                            .to_string_lossy()
                            .as_bytes()
                            .to_vec(),
                    )
                } else if file_type.is_dir() {
                    visit(root, &path, entries);
                    ("directory", Vec::new())
                } else {
                    ("file", fs::read(&path).unwrap())
                };
                entries.insert(
                    path.strip_prefix(root).unwrap().to_path_buf(),
                    (value.0.to_string(), value.1),
                );
            }
        }
        let mut entries = BTreeMap::new();
        visit(root, root, &mut entries);
        entries
    }

    fn write_pack_collision_project(root: &Path, relocated_input: Option<(&str, &str)>) {
        let mut config = serde_json::json!({
            "name": "PackCollisionFixture",
            "entry_script": "scripts/main.luau",
            "main_scene": "scenes/main.scene.json",
            "test_files": ["tests/smoke.json"],
            "asset_manifest": "assets/manifest.json",
            "bundle_manifest": "bundles/previous.json",
        });
        let mut assets = serde_json::json!({
            "version": 1,
            "assets": [{
                "id": "asset://bird", "source": "assets/bird.svg", "kind": "texture2d",
                "bundle": "content", "files": ["assets/bird.atlas"],
            }],
        });
        if let Some((role, path)) = relocated_input {
            match role {
                "entry_script" | "main_scene" | "asset_manifest" => config[role] = path.into(),
                "test_file" => config["test_files"][0] = path.into(),
                "primary" => assets["assets"][0]["source"] = path.into(),
                "companion" => assets["assets"][0]["files"][0] = path.into(),
                _ => panic!("unknown fixture role {role}"),
            }
        }
        let files = [
            ("project.unone.json", serde_json::to_vec(&config).unwrap()),
            (
                config["entry_script"].as_str().unwrap(),
                b"return {}\n".to_vec(),
            ),
            (
                config["main_scene"].as_str().unwrap(),
                br#"{"entities":[]}"#.to_vec(),
            ),
            (
                config["test_files"][0].as_str().unwrap(),
                br#"{"version":1}"#.to_vec(),
            ),
            (
                config["asset_manifest"].as_str().unwrap(),
                serde_json::to_vec(&assets).unwrap(),
            ),
            (
                assets["assets"][0]["source"].as_str().unwrap(),
                b"<svg>bird</svg>".to_vec(),
            ),
            (
                assets["assets"][0]["files"][0].as_str().unwrap(),
                b"bird atlas".to_vec(),
            ),
            (
                "bundles/previous.json",
                br#"{"version":7,"bundles":[]}"#.to_vec(),
            ),
        ];
        for (relative, bytes) in files {
            let path = root.join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
    }

    fn write_asset_project(dir: &Path) {
        fs::create_dir_all(dir.join("scripts")).unwrap();
        fs::create_dir_all(dir.join("scenes")).unwrap();
        fs::create_dir_all(dir.join("assets")).unwrap();
        fs::write(
            dir.join("project.unone.json"),
            br#"{"name":"AssetReadFixture","entry_script":"scripts/main.luau","main_scene":"scenes/main.scene.json","asset_manifest":"assets/manifest.json"}"#,
        )
        .unwrap();
        fs::write(
            dir.join("scripts/main.luau"),
            b"return {}
",
        )
        .unwrap();
        fs::write(
            dir.join("scenes/main.scene.json"),
            br#"{"entities":[{"id":"bird","sprite":{"asset":"asset://bird"}}]}"#,
        )
        .unwrap();
        fs::write(dir.join("assets/bird.svg"), b"<svg>bird</svg>").unwrap();
        fs::write(
            dir.join("assets/manifest.json"),
            br#"{"version":1,"assets":[{"id":"asset://bird","source":"assets/bird.svg","kind":"texture2d","bundle":"content"}]}"#,
        )
        .unwrap();
    }

    fn bird_spec() -> AssetSpec {
        AssetSpec {
            id: "asset://bird".to_string(),
            source: "assets/bird.svg".to_string(),
            kind: "texture2d".to_string(),
            bundle: "content".to_string(),
            files: Vec::new(),
            encoding: None, import: None,
        }
    }

    /// Regression: the Windows replace path refused ordinary project
    /// directories, which broke `bundle pack` on every repack.
    #[test]
    fn writing_over_an_existing_file_succeeds_and_keeps_the_new_bytes() {
        let dir = tempdir().unwrap();
        let root = fs::canonicalize(dir.path()).unwrap();
        let path = root.join("nested/manifest.json");
        super::write_atomic(&root, &path, b"first").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"first");
        super::write_atomic(&root, &path, b"second").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"second");
        assert!(
            !path.with_extension("json.part").exists(),
            "staging file was left behind"
        );
    }

    #[test]
    fn reads_packed_asset_bytes_back_out_of_the_archive() {
        let dir = tempdir().unwrap();
        write_asset_project(dir.path());
        assert!(pack_project(dir.path(), None).ok);

        let archive = fs::read(dir.path().join("bundles/content.bundle")).unwrap();
        let bytes = read_asset_from_archive(&archive, &bird_spec()).unwrap();
        assert_eq!(bytes, b"<svg>bird</svg>");
    }

    #[test]
    fn rejects_archive_reads_that_are_not_declared_or_not_an_archive() {
        let dir = tempdir().unwrap();
        write_asset_project(dir.path());
        assert!(pack_project(dir.path(), None).ok);
        let archive = fs::read(dir.path().join("bundles/content.bundle")).unwrap();

        let mut undeclared = bird_spec();
        undeclared.source = "assets/pig.svg".to_string();
        let error = read_asset_from_archive(&archive, &undeclared).unwrap_err();
        assert_eq!(error.code, "ASSET_NOT_IN_BUNDLE");

        let error = read_asset_from_archive(b"not-an-archive", &bird_spec()).unwrap_err();
        assert_eq!(error.code, "ASSET_ARCHIVE_INVALID");
    }

    #[test]
    fn rejects_archive_content_that_does_not_match_its_entry_digest() {
        let dir = tempdir().unwrap();
        write_asset_project(dir.path());
        assert!(pack_project(dir.path(), None).ok);
        let mut archive = fs::read(dir.path().join("bundles/content.bundle")).unwrap();
        let last = archive.len() - 1;
        archive[last] ^= 0xff;

        let error = read_asset_from_archive(&archive, &bird_spec()).unwrap_err();
        assert_eq!(error.code, "ASSET_CONTENT_CORRUPT");
    }

    #[test]
    fn reads_assets_only_from_an_activated_generation() {
        let dir = tempdir().unwrap();
        write_asset_project(dir.path());
        assert!(pack_project(dir.path(), None).ok);
        let manager = BundleManager::from_project(dir.path()).unwrap();

        let error = manager.read_active_asset(&bird_spec()).unwrap_err();
        assert_eq!(error.code, "BUNDLE_GENERATION_MISMATCH");
        assert!(manager.active_generation().unwrap().is_none());

        assert!(manager.install("content").ok);
        assert_eq!(manager.active_generation().unwrap(), Some(1));
        assert_eq!(
            manager.read_active_asset(&bird_spec()).unwrap(),
            b"<svg>bird</svg>"
        );

        let missing = BundleSpec {
            id: "absent".to_string(),
            version: "1".to_string(),
            source: "absent".to_string(),
            sha256: String::new(),
            size_bytes: 0,
            dependencies: Vec::new(),
        };
        assert_eq!(
            manager.read_active_bundle(&missing.id).unwrap_err().code,
            "BUNDLE_NOT_FOUND"
        );
    }

    #[test]
    fn installs_verified_bundle_and_dependencies() {
        let dir = tempdir().unwrap();
        fs::create_dir_all(dir.path().join("bundles")).unwrap();
        let base = b"base-content";
        let feature = b"feature-content";
        fs::write(dir.path().join("bundles/base.bundle"), base).unwrap();
        fs::write(dir.path().join("bundles/feature.bundle"), feature).unwrap();
        let manifest = BundleManifest {
            version: 1,
            bundles: vec![
                BundleSpec {
                    id: "base".to_string(),
                    version: "1".to_string(),
                    source: "bundles/base.bundle".to_string(),
                    sha256: digest(base),
                    size_bytes: base.len() as u64,
                    dependencies: vec![],
                },
                BundleSpec {
                    id: "feature".to_string(),
                    version: "1".to_string(),
                    source: "bundles/feature.bundle".to_string(),
                    sha256: digest(feature),
                    size_bytes: feature.len() as u64,
                    dependencies: vec!["base".to_string()],
                },
            ],
        };
        fs::write(
            dir.path().join("manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        let manager = BundleManager::new(dir.path(), "manifest.json").unwrap();
        let report = manager.install("feature");
        assert!(report.ok);
        let report = report.value.unwrap();
        assert!(report.valid);
        assert_eq!(report.active_bundles.len(), 2);
        assert_eq!(report.active_generation, Some(1));
    }

    #[test]
    fn detects_tampered_bundle_before_install() {
        let dir = tempdir().unwrap();
        fs::create_dir_all(dir.path().join("bundles")).unwrap();
        fs::write(dir.path().join("bundles/base.bundle"), b"tampered").unwrap();
        let manifest = BundleManifest {
            version: 1,
            bundles: vec![BundleSpec {
                id: "base".to_string(),
                version: "1".to_string(),
                source: "bundles/base.bundle".to_string(),
                sha256: digest(b"expected"),
                size_bytes: 8,
                dependencies: vec![],
            }],
        };
        fs::write(
            dir.path().join("manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        let manager = BundleManager::new(dir.path(), "manifest.json").unwrap();
        let report = manager.install("base");
        assert!(!report.ok);
        assert_eq!(report.diagnostics[0].code, "BUNDLE_VERIFY_FAILED");
    }

    #[test]
    fn host_fetcher_can_install_without_local_source() {
        let dir = tempdir().unwrap();
        let content = b"fetched-content";
        let manifest = BundleManifest {
            version: 1,
            bundles: vec![BundleSpec {
                id: "remote-feature".to_string(),
                version: "1".to_string(),
                source: "https://cdn.example/remote-feature.bundle".to_string(),
                sha256: digest(content),
                size_bytes: content.len() as u64,
                dependencies: vec![],
            }],
        };
        fs::write(
            dir.path().join("manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        let manager = BundleManager::new(dir.path(), "manifest.json").unwrap();
        let mut fetcher = MemoryFetcher::one("remote-feature", content);

        let report = manager
            .install_with_fetcher("remote-feature", &mut fetcher)
            .value
            .unwrap();

        assert!(report.valid);
        assert_eq!(report.active_generation, Some(1));
        assert!(!report.entries[0].source_exists);
        assert!(report.entries[0].cache_valid);
        assert!(report.entries[0].available);
    }

    #[test]
    fn failed_host_fetch_keeps_previous_active_generation() {
        let dir = tempdir().unwrap();
        let base = b"base-content";
        let feature = b"feature-content";
        let manifest = BundleManifest {
            version: 1,
            bundles: vec![
                BundleSpec {
                    id: "base".to_string(),
                    version: "1".to_string(),
                    source: "remote/base.bundle".to_string(),
                    sha256: digest(base),
                    size_bytes: base.len() as u64,
                    dependencies: vec![],
                },
                BundleSpec {
                    id: "feature".to_string(),
                    version: "1".to_string(),
                    source: "remote/feature.bundle".to_string(),
                    sha256: digest(feature),
                    size_bytes: feature.len() as u64,
                    dependencies: vec!["base".to_string()],
                },
            ],
        };
        fs::write(
            dir.path().join("manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        let manager = BundleManager::new(dir.path(), "manifest.json").unwrap();
        let mut first_fetcher =
            MemoryFetcher::new([("base", base.as_slice()), ("feature", feature.as_slice())]);
        assert!(manager.install_with_fetcher("base", &mut first_fetcher).ok);

        let mut bad_fetcher = MemoryFetcher::one("feature", b"tampered");
        let failed = manager.install_with_fetcher("feature", &mut bad_fetcher);
        assert!(!failed.ok);
        assert_eq!(failed.diagnostics[0].code, "BUNDLE_VERIFY_FAILED");

        let active = manager.inspect().value.unwrap();
        assert_eq!(active.active_generation, Some(1));
        assert_eq!(active.active_bundles.len(), 1);
        assert!(active.active_bundles.contains_key("base"));
    }

    #[test]
    fn selected_install_requires_exactly_one_root_mode_and_all_is_one_generation() {
        let dir = tempdir().unwrap();
        fs::create_dir_all(dir.path().join("bundles")).unwrap();
        let base = b"base-content";
        let feature = b"feature-content";
        fs::write(dir.path().join("bundles/base.bundle"), base).unwrap();
        fs::write(dir.path().join("bundles/feature.bundle"), feature).unwrap();
        let manifest = BundleManifest {
            version: 1,
            bundles: vec![
                BundleSpec {
                    id: "base".to_string(),
                    version: "1".to_string(),
                    source: "bundles/base.bundle".to_string(),
                    sha256: digest(base),
                    size_bytes: base.len() as u64,
                    dependencies: vec![],
                },
                BundleSpec {
                    id: "feature".to_string(),
                    version: "1".to_string(),
                    source: "bundles/feature.bundle".to_string(),
                    sha256: digest(feature),
                    size_bytes: feature.len() as u64,
                    dependencies: vec!["base".to_string()],
                },
            ],
        };
        fs::write(
            dir.path().join("manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        let manager = BundleManager::new(dir.path(), "manifest.json").unwrap();

        assert_eq!(
            manager.install_selected(None, false).diagnostics[0].code,
            "BUNDLE_SELECTION_INVALID"
        );
        assert_eq!(
            manager.install_selected(Some("base"), true).diagnostics[0].code,
            "BUNDLE_SELECTION_INVALID"
        );

        let result = manager.install_selected(None, true);
        assert!(result.ok, "{:?}", result.diagnostics);
        let report = result.value.unwrap();
        assert_eq!(report.active_generation, Some(1));
        assert_eq!(report.active_bundles.len(), 2);
        assert_eq!(manager.active_generation().unwrap(), Some(1));
    }

    #[test]
    fn shared_manifest_fixture_has_matching_native_validation_failures() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/bundle-manifest-validation.json"
        ))
        .unwrap();
        let valid: BundleManifest = serde_json::from_value(fixture["valid"].clone()).unwrap();
        validate_bundle_manifest(&valid).unwrap();

        for (name, value) in fixture["invalid"].as_object().unwrap() {
            let manifest = serde_json::from_value::<BundleManifest>(value.clone());
            let expected_code = match name.as_str() {
                "empty_bundles" => "BUNDLE_MANIFEST_EMPTY",
                "unknown_root" | "unknown_spec" | "empty_id" | "invalid_hash" | "invalid_size" => {
                    "BUNDLE_MANIFEST_INVALID"
                }
                "duplicate_id" => "BUNDLE_MANIFEST_DUPLICATE_ID",
                "missing_dependency" => "BUNDLE_DEPENDENCY_NOT_FOUND",
                "dependency_cycle" => "BUNDLE_DEPENDENCY_CYCLE",
                _ if value.get("bundles").is_none() => "BUNDLE_MANIFEST_INVALID",
                _ => panic!("missing expected diagnostic code for fixture '{name}'"),
            };
            let directory = tempdir().unwrap();
            fs::write(
                directory.path().join("manifest.json"),
                serde_json::to_vec(value).unwrap(),
            )
            .unwrap();
            let manager = BundleManager::new(directory.path(), "manifest.json").unwrap();
            let root_id = manifest
                .as_ref()
                .ok()
                .and_then(|manifest| manifest.bundles.first())
                .map(|spec| spec.id.as_str())
                .filter(|id| !id.trim().is_empty())
                .unwrap_or("probe");
            let mut id_fetcher = MemoryFetcher::new(std::iter::empty());
            let id_result =
                manager.install_selected_with_fetcher(Some(root_id), false, &mut id_fetcher);
            assert!(
                !id_result.ok,
                "fixture case '{name}' unexpectedly activated by id"
            );
            assert_eq!(id_result.diagnostics[0].code, expected_code);
            assert_eq!(
                id_fetcher.fetches, 0,
                "fixture case '{name}' fetched before validation"
            );

            let mut all_fetcher = MemoryFetcher::new(std::iter::empty());
            let all_result = manager.install_selected_with_fetcher(None, true, &mut all_fetcher);
            assert!(
                !all_result.ok,
                "fixture case '{name}' unexpectedly activated by all"
            );
            assert_eq!(all_result.diagnostics[0].code, expected_code);
            assert_eq!(
                all_fetcher.fetches, 0,
                "fixture case '{name}' fetched before validation"
            );
            assert!(manager.active_generation().unwrap().is_none());
        }
    }

    #[test]
    fn missing_bundles_field_is_invalid_while_empty_array_is_empty() {
        for (manifest, expected_code) in [
            (serde_json::json!({"version": 1}), "BUNDLE_MANIFEST_INVALID"),
            (
                serde_json::json!({"version": 1, "bundles": []}),
                "BUNDLE_MANIFEST_EMPTY",
            ),
        ] {
            let dir = tempdir().unwrap();
            fs::write(
                dir.path().join("manifest.json"),
                serde_json::to_vec(&manifest).unwrap(),
            )
            .unwrap();
            let manager = BundleManager::new(dir.path(), "manifest.json").unwrap();
            let before = snapshot_pack_tree(dir.path());
            assert_eq!(manager.inspect().diagnostics[0].code, expected_code);
            for (id, all) in [(Some("base"), false), (None, true)] {
                let mut fetcher = MemoryFetcher::new(std::iter::empty());
                let result = manager.install_selected_with_fetcher(id, all, &mut fetcher);
                assert!(!result.ok);
                assert_eq!(result.diagnostics[0].code, expected_code);
                assert!(result.effects.is_empty());
                assert_eq!(fetcher.fetches, 0);
            }
            assert_eq!(snapshot_pack_tree(dir.path()), before);
        }
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn install_report_rejects_unselected_escaping_cache_before_activation() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/bundle-manifest-validation.json"
        ))
        .unwrap();
        let mut manifest: BundleManifest =
            serde_json::from_value(fixture["valid"].clone()).unwrap();
        for spec in &mut manifest.bundles {
            spec.dependencies.clear();
        }
        let dir = tempdir().unwrap();
        fs::write(
            dir.path().join("manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        let manager = BundleManager::new(dir.path(), "manifest.json").unwrap();
        let mut fetcher = MemoryFetcher::one("base", b"base-content");
        let first = manager.install_with_fetcher("base", &mut fetcher);
        assert!(first.ok, "{:?}", first.diagnostics);
        assert_eq!(manager.active_generation().unwrap(), Some(1));

        let unselected = manifest
            .bundles
            .iter()
            .find(|spec| spec.id == "feature")
            .unwrap();
        let cache_path = manager.cache_path(unselected).unwrap();
        let outside = tempdir().unwrap();
        let target = outside.path().join("feature.bundle");
        fs::write(&target, b"feature-content").unwrap();
        #[cfg(unix)]
        let link_result = std::os::unix::fs::symlink(&target, &cache_path);
        #[cfg(windows)]
        let link_result = std::os::windows::fs::symlink_file(&target, &cache_path);
        if let Err(error) = link_result {
            #[cfg(windows)]
            if error.raw_os_error() == Some(1314) {
                eprintln!(
                    "SKIP install_report_rejects_unselected_escaping_cache_before_activation: symlink_file failed: {error}"
                );
                return;
            }
            panic!("create unselected cache symlink: {error}");
        }

        let before = snapshot_pack_tree(dir.path());
        let mut retry_fetcher = MemoryFetcher::new(std::iter::empty());
        let failed = manager.install_with_fetcher("base", &mut retry_fetcher);
        assert!(!failed.ok);
        assert_eq!(failed.diagnostics[0].code, "BUNDLE_STORAGE_PATH_UNSAFE");
        assert!(failed.effects.is_empty());
        assert_eq!(retry_fetcher.fetches, 0);
        assert_eq!(manager.active_generation().unwrap(), Some(1));
        assert_eq!(snapshot_pack_tree(dir.path()), before);
        assert_eq!(fs::read(&target).unwrap(), b"feature-content");
    }

    #[test]
    fn subset_install_reports_committed_generation_without_unioning_previous_roots() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/bundle-manifest-validation.json"
        ))
        .unwrap();
        let dir = tempdir().unwrap();
        fs::write(
            dir.path().join("manifest.json"),
            serde_json::to_vec(&fixture["valid"]).unwrap(),
        )
        .unwrap();
        let manager = BundleManager::new(dir.path(), "manifest.json").unwrap();
        let mut fetcher = MemoryFetcher::new([
            ("base", b"base-content".as_slice()),
            ("feature", b"feature-content".as_slice()),
        ]);
        let first = manager.install_selected_with_fetcher(None, true, &mut fetcher);
        assert!(first.ok, "{:?}", first.diagnostics);
        assert_eq!(first.value.unwrap().active_bundles.len(), 2);

        let mut cached_fetcher = MemoryFetcher::new(std::iter::empty());
        let subset = manager.install_with_fetcher("base", &mut cached_fetcher);
        assert!(subset.ok, "{:?}", subset.diagnostics);
        assert_eq!(subset.effects, vec!["active bundle generation 2 created"]);
        let report = subset.value.unwrap();
        assert_eq!(report.active_generation, Some(2));
        assert_eq!(
            report.active_bundles,
            BTreeMap::from([("base".to_string(), digest(b"base-content"))])
        );
        assert_eq!(cached_fetcher.fetches, 0);
        assert_eq!(manager.active_generation().unwrap(), Some(2));
        assert_eq!(manager.read_active_bundle("base").unwrap(), b"base-content");
        assert_eq!(
            manager.read_active_bundle("feature").unwrap_err().code,
            "BUNDLE_GENERATION_MISMATCH"
        );
    }

    #[test]
    fn host_fetcher_installs_url_sources_for_all_roots() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/bundle-manifest-validation.json"
        ))
        .unwrap();
        let manifest: BundleManifest = serde_json::from_value(fixture["valid"].clone()).unwrap();
        let directory = tempdir().unwrap();
        fs::write(
            directory.path().join("manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        let manager = BundleManager::new(directory.path(), "manifest.json").unwrap();
        let mut fetcher = MemoryFetcher::new([
            ("base", b"base-content".as_slice()),
            ("feature", b"feature-content".as_slice()),
        ]);

        let result = manager.install_selected_with_fetcher(None, true, &mut fetcher);
        assert!(result.ok, "{:?}", result.diagnostics);
        assert_eq!(result.value.unwrap().active_bundles.len(), 2);
    }

    #[test]
    fn newest_corrupt_formal_generation_is_not_skipped() {
        let directory = tempdir().unwrap();
        let manifest = BundleManifest {
            version: 1,
            bundles: vec![BundleSpec {
                id: "base".to_string(),
                version: "1".to_string(),
                source: "https://cdn.example/base.bundle".to_string(),
                sha256: digest(b"base-content"),
                size_bytes: 12,
                dependencies: vec![],
            }],
        };
        fs::write(
            directory.path().join("manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        let active_dir = directory.path().join(".unone/active/bundles");
        fs::create_dir_all(&active_dir).unwrap();
        fs::write(
            active_dir.join("generation-00000000000000000001.json"),
            serde_json::json!({
                "generation": 1,
                "manifest_version": 1,
                "bundles": {"base": digest(b"base-content")}
            })
            .to_string(),
        )
        .unwrap();
        fs::write(
            active_dir.join("generation-00000000000000000002.json"),
            b"not-json",
        )
        .unwrap();
        let manager = BundleManager::new(directory.path(), "manifest.json").unwrap();

        assert_eq!(
            manager.active_generation().unwrap_err().code,
            "BUNDLE_ACTIVE_GENERATION_UNREADABLE"
        );
        assert_eq!(
            manager.inspect().diagnostics[0].code,
            "BUNDLE_ACTIVE_GENERATION_UNREADABLE"
        );
        assert_eq!(
            manager.read_active_bundle("base").unwrap_err().code,
            "BUNDLE_ACTIVE_GENERATION_UNREADABLE"
        );
    }

    #[test]
    fn observation_token_includes_manifest_and_active_record_state() {
        let directory = tempdir().unwrap();
        let manifest = BundleManifest {
            version: 1,
            bundles: vec![BundleSpec {
                id: "base".to_string(),
                version: "1".to_string(),
                source: "https://cdn.example/base.bundle".to_string(),
                sha256: digest(b"base-content"),
                size_bytes: 12,
                dependencies: vec![],
            }],
        };
        let manifest_bytes = serde_json::to_vec(&manifest).unwrap();
        fs::write(directory.path().join("manifest.json"), &manifest_bytes).unwrap();
        let manager = BundleManager::new(directory.path(), "manifest.json").unwrap();
        let before = manager.observation_token().unwrap();
        let mut changed_bytes = vec![b' '];
        changed_bytes.extend_from_slice(&manifest_bytes);
        fs::write(directory.path().join("manifest.json"), changed_bytes).unwrap();
        let manifest_changed = manager.observation_token().unwrap();
        assert_ne!(before, manifest_changed);

        let active_dir = directory.path().join(".unone/active/bundles");
        fs::create_dir_all(&active_dir).unwrap();
        fs::write(
            active_dir.join("generation-00000000000000000001.json"),
            serde_json::json!({
                "generation": 1,
                "manifest_version": 1,
                "bundles": {"base": digest(b"base-content")}
            })
            .to_string(),
        )
        .unwrap();
        let active_changed = manager.observation_token().unwrap();
        assert_ne!(manifest_changed, active_changed);
    }

    struct MemoryFetcher {
        bundles: BTreeMap<String, Vec<u8>>,
        fetches: usize,
    }

    impl MemoryFetcher {
        fn new<'a>(bundles: impl IntoIterator<Item = (&'a str, &'a [u8])>) -> Self {
            Self {
                bundles: bundles
                    .into_iter()
                    .map(|(id, bytes)| (id.to_string(), bytes.to_vec()))
                    .collect(),
                fetches: 0,
            }
        }

        fn one(id: &str, bytes: &[u8]) -> Self {
            Self::new([(id, bytes)])
        }
    }

    impl BundleFetcher for MemoryFetcher {
        fn open(
            &mut self,
            spec: &BundleSpec,
        ) -> Result<Box<dyn std::io::Read + '_>, Box<Diagnostic>> {
            self.fetches += 1;
            self.bundles
                .get(&spec.id)
                .cloned()
                .map(|bytes| Box::new(Cursor::new(bytes)) as Box<dyn std::io::Read>)
                .ok_or_else(|| {
                    Box::new(Diagnostic::error(
                        "BUNDLE_FETCH_FAILED",
                        "test bundle fetcher could not find content",
                        spec.id.clone(),
                    ))
                })
        }
    }

    fn digest(value: &[u8]) -> String {
        use sha2::{Digest, Sha256};
        Sha256::digest(value)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }
}
