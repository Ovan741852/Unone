//! `asset inspect`: check the manifest against the scene, the files on disk and the bundles.

use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

use serde::Serialize;

use super::images::ImageReport;
use crate::{
    asset_manifest::{
        AssetManifest, AssetReference, AssetSpec, StaticReferenceScope, load_asset_manifest_file, project_path_from_path,
        read_scene_references, read_shader_images, static_reference_scope,
    },
    bundle::BundleManifest,
    diagnostics::{ActionSuggestion, Diagnostic, DiagnosticSeverity, EngineResult},
    project::ProjectFileStatus,
    project_paths::ProjectPaths,
    project_paths::resolve_project_path,
};

#[derive(Debug, Clone, Serialize)]
pub struct AssetInspectReport {
    pub project: String,
    pub manifest: Option<ProjectFileStatus>,
    pub bundle_manifest: Option<ProjectFileStatus>,
    pub manifest_version: Option<u32>,
    pub assets: Vec<AssetSpec>,
    pub references: Vec<AssetReference>,
    pub missing_asset_ids: Vec<String>,
    pub missing_sources: Vec<String>,
    pub undeclared_bundles: Vec<String>,
    pub unreferenced_asset_ids: Vec<String>,
    pub static_reference_scope: StaticReferenceScope,
    /// What the images weigh, and which a Web player loads only when they are first drawn.
    pub images: ImageReport,
    pub ready_for_packaging: bool,
    pub blockers: Vec<AssetInspectBlocker>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AssetInspectBlocker {
    pub code: String,
    pub items: Vec<String>,
}

/// Inspect scene-declared asset references against the game-owned asset manifest.
///
/// The engine does not decode, cache, download or choose assets here. It only
/// checks the small cross-platform contract that hosts need before resolving a
/// bundle: stable asset id, project-relative source, kind and bundle id.
pub fn inspect(project_root: impl AsRef<Path>) -> EngineResult<AssetInspectReport> {
    let (config, paths) = match ProjectPaths::discover(project_root) {
        Ok(value) => value,
        Err(diagnostic) => return EngineResult::failure(*diagnostic),
    };
    let references = match read_scene_references(&paths) {
        Ok(references) => references,
        Err(diagnostic) => return EngineResult::failure(*diagnostic),
    };
    let (manifest_path, bundle_manifest_path) = match declared_manifest_paths(&paths) {
        Ok(value) => value,
        Err(diagnostic) => return EngineResult::failure(*diagnostic),
    };
    let manifest_status = manifest_path.as_deref().map(file_status);
    let Some(manifest_path) = manifest_path.as_deref() else {
        return inspect_without_manifest(config.name, &paths, bundle_manifest_path.as_deref(), references);
    };
    if !manifest_path.is_file() {
        return EngineResult::failure(manifest_not_found_diagnostic(manifest_path, &references));
    }
    let manifest = match load_asset_manifest_file(&paths.root, manifest_path) {
        Ok(manifest) => manifest,
        Err(diagnostic) => return EngineResult::failure(*diagnostic),
    };
    let bundle_ids = match read_bundle_ids(&paths) {
        Ok(ids) => ids,
        Err(diagnostic) => return EngineResult::failure(*diagnostic),
    };
    let findings = InspectFindings::find(&paths.root, &manifest, &references, &bundle_ids);
    let (sampled, plan) = match read_shader_images(&paths).and_then(|sampled| Ok((sampled, crate::image_groups::plan_images(&paths.root)?)))
    {
        Ok(value) => value,
        Err(diagnostic) => return EngineResult::failure(*diagnostic),
    };
    let images = ImageReport::find(&paths, &manifest.assets, &references, &sampled, &plan);
    let report = AssetInspectReport {
        project: config.name,
        images,
        manifest: manifest_status,
        bundle_manifest: bundle_manifest_path.as_deref().map(file_status),
        manifest_version: Some(manifest.version),
        assets: manifest.assets,
        references,
        ready_for_packaging: findings.ready_for_packaging(),
        blockers: findings.blockers(),
        missing_asset_ids: findings.missing_asset_ids,
        missing_sources: findings.missing_sources,
        undeclared_bundles: findings.undeclared_bundles,
        unreferenced_asset_ids: findings.unreferenced_asset_ids,
        static_reference_scope: static_reference_scope(&paths),
    };
    let mut warnings = inspect_warnings(&report);
    warnings.extend(report.images.notes());
    let mut result = EngineResult::success(report);
    result.diagnostics = warnings;
    result
}

/// Turn static asset warnings into a build/CI gate failure.
///
/// inspect remains useful while an AI is authoring a project: it returns the
/// partial report and explains unresolved references. A release or handoff
/// gate must call this strict form so ok=false cannot be mistaken for a
/// verified content contract.
pub fn inspect_strict(project_root: impl AsRef<Path>) -> EngineResult<AssetInspectReport> {
    let mut result = inspect(project_root);
    if result.ok {
        let has_warning = result.diagnostics.iter().any(|diagnostic| matches!(diagnostic.severity, DiagnosticSeverity::Warning));
        if has_warning {
            result.ok = false;
            for diagnostic in &mut result.diagnostics {
                if matches!(diagnostic.severity, DiagnosticSeverity::Warning) {
                    diagnostic.severity = DiagnosticSeverity::Error;
                }
            }
        }
    }
    result
}

/// Resolve the asset manifest and bundle manifest paths that
/// project.unone.json declares, checking them in that order.
fn declared_manifest_paths(paths: &ProjectPaths) -> Result<(Option<PathBuf>, Option<PathBuf>), Box<Diagnostic>> {
    let resolve = |path: Option<&Path>, label: &str| path.map(|path| project_path_from_path(&paths.root, path, label)).transpose();
    Ok((resolve(paths.asset_manifest.as_deref(), "asset manifest")?, resolve(paths.bundle_manifest.as_deref(), "bundle manifest")?))
}

/// With no asset manifest declared, every scene reference is missing, and
/// packaging is blocked only when the scene references anything.
fn inspect_without_manifest(
    project: String,
    paths: &ProjectPaths,
    bundle_manifest_path: Option<&Path>,
    references: Vec<AssetReference>,
) -> EngineResult<AssetInspectReport> {
    let reference_ids = sorted_unique(references.iter().map(|reference| reference.id.clone()));
    let diagnostics = if references.is_empty() { Vec::new() } else { vec![missing_manifest_diagnostic(&references)] };
    let report = AssetInspectReport {
        project,
        manifest: None,
        bundle_manifest: bundle_manifest_path.map(file_status),
        manifest_version: None,
        assets: Vec::new(),
        missing_asset_ids: reference_ids.clone(),
        missing_sources: Vec::new(),
        undeclared_bundles: Vec::new(),
        unreferenced_asset_ids: Vec::new(),
        static_reference_scope: static_reference_scope(paths),
        images: ImageReport::default(),
        ready_for_packaging: references.is_empty(),
        blockers: if references.is_empty() {
            Vec::new()
        } else {
            vec![AssetInspectBlocker { code: "ASSET_MANIFEST_MISSING".to_string(), items: reference_ids }]
        },
        references,
    };
    let mut result = EngineResult::success(report);
    result.diagnostics = diagnostics;
    result
}

fn manifest_not_found_diagnostic(manifest_path: &Path, references: &[AssetReference]) -> Diagnostic {
    let mut diagnostic = Diagnostic::error(
        "ASSET_MANIFEST_NOT_FOUND",
        "Project asset manifest not found",
        format!(
            "project.unone.json declares asset manifest '{}', but the file does not exist. Create the manifest first, then check the asset sources and bundle.",
            manifest_path.display()
        ),
    );
    diagnostic.facts = serde_json::json!({
        "manifest": manifest_path.display().to_string(),
        "references": references,
    });
    diagnostic.suggested_actions.push(ActionSuggestion {
        action: "create_asset_manifest".to_string(),
        description: "Create the asset manifest declared by project.unone.json in the project.".to_string(),
        command: Some("game asset inspect --json".to_string()),
    });
    diagnostic
}

/// What inspect finds by comparing the manifest with the scene references,
/// the files on disk and the bundle manifest.
struct InspectFindings {
    missing_asset_ids: Vec<String>,
    missing_sources: Vec<String>,
    undeclared_bundles: Vec<String>,
    unreferenced_asset_ids: Vec<String>,
}

impl InspectFindings {
    fn find(root: &Path, manifest: &AssetManifest, references: &[AssetReference], bundle_ids: &BTreeSet<String>) -> Self {
        let declared_ids = manifest.assets.iter().map(|asset| asset.id.as_str()).collect::<BTreeSet<_>>();
        let referenced_ids = references.iter().map(|reference| reference.id.as_str()).collect::<BTreeSet<_>>();
        Self {
            missing_asset_ids: sorted_unique(
                references.iter().filter(|reference| !declared_ids.contains(reference.id.as_str())).map(|reference| reference.id.clone()),
            ),
            missing_sources: sorted_unique(
                manifest
                    .assets
                    .iter()
                    .flat_map(|asset| std::iter::once(asset.source.clone()).chain(asset.files.iter().cloned()))
                    .filter(|source| resolve_project_path(root, source).map(|path| !path.is_file()).unwrap_or(true)),
            ),
            undeclared_bundles: sorted_unique(
                manifest.assets.iter().filter(|asset| !bundle_ids.contains(&asset.bundle)).map(|asset| asset.bundle.clone()),
            ),
            unreferenced_asset_ids: manifest
                .assets
                .iter()
                .filter(|asset| !referenced_ids.contains(asset.id.as_str()))
                .map(|asset| asset.id.clone())
                .collect(),
        }
    }

    fn ready_for_packaging(&self) -> bool {
        self.missing_asset_ids.is_empty() && self.missing_sources.is_empty() && self.undeclared_bundles.is_empty()
    }

    fn blockers(&self) -> Vec<AssetInspectBlocker> {
        [
            ("ASSET_REFERENCE_MISSING", &self.missing_asset_ids),
            ("ASSET_SOURCE_MISSING", &self.missing_sources),
            ("ASSET_BUNDLE_NOT_DECLARED", &self.undeclared_bundles),
        ]
        .into_iter()
        .filter(|(_, items)| !items.is_empty())
        .map(|(code, items)| AssetInspectBlocker { code: code.to_string(), items: items.clone() })
        .collect()
    }
}

/// One warning per kind of packaging blocker in the report, in blocker order.
fn inspect_warnings(report: &AssetInspectReport) -> Vec<Diagnostic> {
    [reference_missing_warning(report), source_missing_warning(report), bundle_not_declared_warning(report)].into_iter().flatten().collect()
}

fn reference_missing_warning(report: &AssetInspectReport) -> Option<Diagnostic> {
    if report.missing_asset_ids.is_empty() {
        return None;
    }
    let mut diagnostic = Diagnostic::warning(
        "ASSET_REFERENCE_MISSING",
        "Scene references an undeclared asset id",
        "The scene's sprite/mesh3d asset id has no corresponding manifest entry; the host cannot reliably resolve the source or bundle.",
    );
    diagnostic.facts = serde_json::json!({"missing_asset_ids": report.missing_asset_ids});
    diagnostic.suggested_actions.push(ActionSuggestion {
        action: "declare_asset".to_string(),
        description: "Declare source, kind, and bundle under the same id in the asset manifest.".to_string(),
        command: Some("game asset init --id \"<asset-id>\" --source \"<project-relative-source>\" --json".to_string()),
    });
    Some(diagnostic)
}

fn source_missing_warning(report: &AssetInspectReport) -> Option<Diagnostic> {
    if report.missing_sources.is_empty() {
        return None;
    }
    let mut diagnostic = Diagnostic::warning(
        "ASSET_SOURCE_MISSING",
        "Asset manifest declares a source that does not exist",
        "The asset id exists, but the source file does not; packing or host loading will fail here.",
    );
    diagnostic.facts = serde_json::json!({"missing_sources": report.missing_sources});
    let first_missing = report
        .assets
        .iter()
        .find(|asset| report.missing_sources.iter().any(|path| path == &asset.source || asset.files.iter().any(|file| file == path)));
    diagnostic.suggested_actions.extend(first_missing.map(|asset| {
        describe_asset_action(
            asset,
            "Inspect this declared asset's manifest pointer, shared files, references, and native-local freshness.",
        )
    }));
    Some(diagnostic)
}

fn bundle_not_declared_warning(report: &AssetInspectReport) -> Option<Diagnostic> {
    if report.undeclared_bundles.is_empty() {
        return None;
    }
    let mut diagnostic = Diagnostic::warning(
        "ASSET_BUNDLE_NOT_DECLARED",
        "Asset points to a bundle missing from the manifest",
        "The asset's bundle id does not appear in the bundle manifest; do not make the host guess which package to download.",
    );
    diagnostic.facts = serde_json::json!({"undeclared_bundles": report.undeclared_bundles});
    let first_undeclared = report.assets.iter().find(|asset| report.undeclared_bundles.iter().any(|bundle| bundle == &asset.bundle));
    diagnostic.suggested_actions.extend(first_undeclared.map(|asset| {
        describe_asset_action(
            asset,
            "First use a single-asset describe to confirm the declaration and active status, then run pack/inspect/install in order.",
        )
    }));
    Some(diagnostic)
}

fn describe_asset_action(asset: &AssetSpec, description: &str) -> ActionSuggestion {
    ActionSuggestion {
        action: "describe_asset".to_string(),
        description: description.to_string(),
        command: Some(format!("game asset describe --id {:?} --json", asset.id)),
    }
}

fn read_bundle_ids(paths: &ProjectPaths) -> Result<BTreeSet<String>, Box<Diagnostic>> {
    let Some(bundle_path) = paths.bundle_manifest.as_deref() else {
        return Ok(BTreeSet::new());
    };
    let bundle_path = project_path_from_path(&paths.root, bundle_path, "bundle manifest")?;
    if !bundle_path.is_file() {
        return Ok(BTreeSet::new());
    }
    let text = fs::read_to_string(&bundle_path).map_err(|error| {
        Box::new(Diagnostic::error(
            "BUNDLE_MANIFEST_READ_FAILED",
            "Unable to read bundle manifest",
            format!("{}: {}", bundle_path.display(), error),
        ))
    })?;
    let manifest: BundleManifest = serde_json::from_str(&text).map_err(|error| {
        Box::new(Diagnostic::error(
            "BUNDLE_MANIFEST_INVALID",
            "Bundle manifest is not valid JSON",
            format!("{}: {}", bundle_path.display(), error),
        ))
    })?;
    Ok(manifest.bundles.into_iter().map(|bundle| bundle.id).collect())
}

fn file_status(path: &Path) -> ProjectFileStatus {
    ProjectFileStatus { path: path.display().to_string(), exists: path.is_file() }
}

fn sorted_unique(values: impl IntoIterator<Item = String>) -> Vec<String> {
    values.into_iter().collect::<BTreeSet<_>>().into_iter().collect()
}

fn missing_manifest_diagnostic(references: &[AssetReference]) -> Diagnostic {
    let ids = sorted_unique(references.iter().map(|reference| reference.id.clone()));
    let mut diagnostic = Diagnostic::warning(
        "ASSET_MANIFEST_MISSING",
        "Scene has asset references but the project has no asset manifest",
        "The engine only sees asset ids in the scene; without a manifest it cannot verify the source, kind, bundle, or cross-platform host resolution result.",
    );
    diagnostic.facts = serde_json::json!({"asset_ids": ids});
    diagnostic.suggested_actions.push(ActionSuggestion {
        action: "declare_asset_manifest".to_string(),
        description: "Add asset_manifest to project.unone.json and declare source, kind, and bundle for each static asset reference."
            .to_string(),
        command: Some("game asset init --json".to_string()),
    });
    diagnostic
}

#[cfg(test)]
mod tests {
    use super::{AssetInspectReport, DiagnosticSeverity, EngineResult};
    use std::fs;

    use tempfile::tempdir;

    use super::{inspect, inspect_strict};
    use crate::asset::workflow_test_support::write_project;

    #[test]
    fn reports_scene_references_without_inventing_sources() {
        let dir = tempdir().unwrap();
        write_project(
            dir.path(),
            r#"{"name":"asset-test","main_scene":"scenes/main.scene.json"}"#,
            r#"{"entities":[{"id":"bird","sprite":{"asset":"asset://bird"}}]}"#,
        );
        let result = inspect(dir.path());
        assert!(result.ok);
        assert_eq!(result.value.as_ref().unwrap().missing_asset_ids, vec!["asset://bird"]);
        assert!(!result.value.as_ref().unwrap().ready_for_packaging);
        assert!(!result.value.as_ref().unwrap().static_reference_scope.dynamic_luau_assets_included);
        assert_eq!(result.diagnostics[0].code, "ASSET_MANIFEST_MISSING");
        assert_eq!(result.diagnostics[0].suggested_actions[0].command.as_deref(), Some("game asset init --json"));
    }

    #[test]
    fn validates_sources_and_bundle_ids() {
        let dir = tempdir().unwrap();
        fs::create_dir_all(dir.path().join("assets")).unwrap();
        fs::create_dir_all(dir.path().join("bundles")).unwrap();
        write_project(
            dir.path(),
            r#"{"name":"asset-test","main_scene":"scenes/main.scene.json","asset_manifest":"assets/manifest.json","bundle_manifest":"bundles/manifest.json"}"#,
            r#"{"entities":[{"id":"bird","sprite":{"asset":"asset://bird"}}]}"#,
        );
        fs::write(
            dir.path().join("assets/manifest.json"),
            r#"{"version":1,"assets":[{"id":"asset://bird","source":"assets/bird.svg","kind":"texture2d","bundle":"content"}]}"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("bundles/manifest.json"),
            r#"{"version":1,"bundles":[{"id":"project","version":"1","source":"project.unone.json","sha256":"0000000000000000000000000000000000000000000000000000000000000000","size_bytes":1}]}"#,
        )
        .unwrap();
        let result = inspect(dir.path());
        assert!(result.ok);
        let report = result.value.unwrap();
        assert_eq!(report.missing_sources, vec!["assets/bird.svg"]);
        assert_eq!(report.undeclared_bundles, vec!["content"]);
        assert_eq!(result.diagnostics.len(), 2);
    }

    #[test]
    fn strict_inspection_turns_unresolved_references_into_a_gate_failure() {
        let dir = tempdir().unwrap();
        fs::create_dir_all(dir.path().join("assets")).unwrap();
        write_project(
            dir.path(),
            r#"{"name":"asset-test","main_scene":"scenes/main.scene.json","asset_manifest":"assets/manifest.json"}"#,
            r#"{"entities":[{"id":"bird","sprite":{"asset":"asset://missing"}}]}"#,
        );
        fs::write(dir.path().join("assets/manifest.json"), r#"{"version":1,"assets":[]}"#).unwrap();
        let result = inspect_strict(dir.path());
        assert!(!result.ok);
        assert_eq!(result.diagnostics[0].code, "ASSET_REFERENCE_MISSING");
        assert!(matches!(result.diagnostics[0].severity, crate::diagnostics::DiagnosticSeverity::Error));
    }

    #[test]
    fn particle_textures_are_scene_asset_references() {
        let dir = tempdir().unwrap();
        fs::create_dir_all(dir.path().join("assets")).unwrap();
        write_project(
            dir.path(),
            r#"{"name":"asset-test","main_scene":"scenes/main.scene.json","asset_manifest":"assets/manifest.json"}"#,
            r#"{"entities":[],"particle_effects":{"heal":{"version":1,"duration_frames":1,"emitters":[{"id":"hearts","count":1,"interval_frames":1,"lifetime_frames":10,"size_start":1,"size_end":1,"color_start":[1,1,1,1],"color_end":[1,1,1,0],"texture":"asset://missing-heart"}]}}}"#,
        );
        fs::write(dir.path().join("assets/manifest.json"), r#"{"version":1,"assets":[]}"#).unwrap();
        let result = inspect_strict(dir.path());
        assert!(!result.ok);
        assert_eq!(result.diagnostics[0].code, "ASSET_REFERENCE_MISSING");
        assert_eq!(result.diagnostics[0].facts["missing_asset_ids"][0], "asset://missing-heart");
    }

    #[test]
    fn shader_images_outside_the_image_plan_are_reported_as_late() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let write = |name: &str, value: serde_json::Value| fs::write(root.join(name), value.to_string()).unwrap();
        write(
            "project.unone.json",
            serde_json::json!({"name":"late","entry_script":"main.luau","main_scene":"scene.json","asset_manifest":"assets.json"}),
        );
        fs::write(root.join("main.luau"), "return {start=function(api) end,update=function(api) end}").unwrap();
        let sampler = |id: &str| serde_json::json!({"source":{"asset":format!("asset://{id}")}});
        write(
            "scene.json",
            serde_json::json!({"entities":[{"id":"hero","sprite":{"asset":"asset://hero"}}],
            "shader_materials":{"glow":{"fragment":"vec4 unoneShade(vec2 uv, vec4 color){ return color; }",
                "samplers":{"a":sampler("noise"),"b":sampler("ramp")}}}}),
        );
        let ids = ["hero", "noise", "ramp", "unused"];
        for id in ids {
            fs::write(root.join(format!("{id}.png")), [0; 10]).unwrap();
        }
        let assets: Vec<_> = ids
            .iter()
            .map(|id| serde_json::json!({"id":format!("asset://{id}"),"source":format!("{id}.png"),"kind":"texture2d","bundle":"content"}))
            .collect();
        write("assets.json", serde_json::json!({"version":1,"assets":assets}));
        let late = |result: &EngineResult<AssetInspectReport>| {
            let images = &result.value.as_ref().unwrap_or_else(|| panic!("{:?}", result.diagnostics)).images;
            let noted = result
                .diagnostics
                .iter()
                .any(|note| note.code == "IMAGES_LOADED_LATE" && matches!(note.severity, DiagnosticSeverity::Info));
            (
                images.shader_images_loaded_late.clone(),
                images.shader_images_held_by_scripts.clone(),
                images.other_images_loaded_on_demand.clone(),
                noted,
            )
        };
        let list = |ids: &[&str]| ids.iter().map(|id| format!("asset://{id}")).collect::<Vec<_>>();
        let result = inspect(root);
        assert_eq!(late(&result), (list(&["noise", "ramp"]), vec![], list(&["unused"]), true));
        let images = &result.value.as_ref().unwrap().images;
        assert_eq!((images.startup.files, images.startup.bytes, images.formats["png"].bytes), (1, 10, 40));

        write("player.image-assets.json", serde_json::json!({"version":1,"groups":{"fx":["asset://noise"]},"streamable":["asset://ramp"]}));
        assert_eq!(
            late(&inspect(root)),
            (vec![], list(&["noise", "ramp"]), list(&["unused"]), false),
            "a planned image is the scripts' to hold"
        );
    }

    #[test]
    fn rejects_unsupported_manifest_version_and_kind() {
        let dir = tempdir().unwrap();
        fs::create_dir_all(dir.path().join("assets")).unwrap();
        write_project(
            dir.path(),
            r#"{"name":"asset-test","main_scene":"scenes/main.scene.json","asset_manifest":"assets/manifest.json"}"#,
            r#"{"entities":[{"id":"bird","sprite":{"asset":"asset://bird"}}]}"#,
        );
        fs::write(dir.path().join("assets/bird.svg"), b"svg").unwrap();
        fs::write(
            dir.path().join("assets/manifest.json"),
            r#"{"version":2,"assets":[{"id":"asset://bird","source":"assets/bird.svg","kind":"texture2d","bundle":"content"}]}"#,
        )
        .unwrap();
        let result = inspect(dir.path());
        assert!(!result.ok);
        assert_eq!(result.diagnostics[0].code, "ASSET_MANIFEST_VERSION_INVALID");

        fs::write(
            dir.path().join("assets/manifest.json"),
            r#"{"version":1,"assets":[{"id":"asset://bird","source":"assets/bird.svg","kind":"typo","bundle":"content"}]}"#,
        )
        .unwrap();
        let result = inspect(dir.path());
        assert!(!result.ok);
        assert_eq!(result.diagnostics[0].code, "ASSET_SPEC_INVALID");
    }
}
