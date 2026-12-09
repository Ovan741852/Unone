//! `asset init`: create or extend the manifest and point project.unone.json at it.

use std::{
    fs,
    path::{Path, PathBuf},
};

use serde::Serialize;

use super::declaration::{
    AssetManifest, AssetSpec, SUPPORTED_ASSET_MANIFEST_VERSION, load_asset_manifest_file,
    validate_asset_paths, validate_asset_spec,
};
use crate::{
    diagnostics::{Diagnostic, EngineResult},
    project::{ProjectPaths, resolve_project_path},
};

#[derive(Debug, Clone, Serialize)]
pub struct AssetInitReport {
    pub manifest: String,
    pub created: bool,
    pub added_asset: Option<AssetSpec>,
    pub assets: Vec<AssetSpec>,
    pub changed_files: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub describe_argv: Option<Vec<String>>,
}

/// Create or extend the game's asset manifest without inventing source files.
///
/// This is a developer-tool operation. Runtime hosts consume the resulting
/// JSON contract but do not walk the project or call this function.
pub fn init_asset_manifest(
    project_root: impl AsRef<Path>,
    output_path: Option<&Path>,
    new_asset: Option<AssetSpec>,
) -> EngineResult<AssetInitReport> {
    let target = match InitTarget::resolve(project_root, output_path) {
        Ok(target) => target,
        Err(diagnostic) => return EngineResult::failure(*diagnostic),
    };
    let manifest = match manifest_with_new_asset(&target, new_asset.as_ref()) {
        Ok(manifest) => manifest,
        Err(diagnostic) => return EngineResult::failure(*diagnostic),
    };
    let created = !target.manifest_path.is_file();
    let mut writes = InitWrites::default();
    if created || new_asset.is_some() {
        let bytes = match prepare_manifest_write(&target.manifest_path, &manifest) {
            Ok(bytes) => bytes,
            Err(diagnostic) => return EngineResult::failure(*diagnostic),
        };
        if let Err(error) = fs::write(&target.manifest_path, bytes) {
            return writes.failure(Diagnostic::error(
                "ASSET_MANIFEST_WRITE_FAILED",
                "Unable to write asset manifest",
                format!("{}: {}", target.manifest_path.display(), error),
            ));
        }
        writes.record(&target.manifest_path);
    }
    match point_config_at_manifest(&target.config_path, &target.manifest_relative) {
        Ok(true) => writes.record(&target.config_path),
        Ok(false) => {}
        Err(diagnostic) => return writes.failure(*diagnostic),
    }
    let describe_argv = new_asset
        .as_ref()
        .map(|asset| describe_command_argv(&target.root, &asset.id));
    let mut result = EngineResult::success(AssetInitReport {
        manifest: target.manifest_path.display().to_string(),
        created,
        added_asset: new_asset,
        assets: manifest.assets,
        changed_files: writes.changed_files,
        describe_argv,
    });
    result.effects = writes.effects;
    result
}

/// Where asset init writes: the canonical project root, the manifest path as
/// project.unone.json records it, and the two files it may change.
struct InitTarget {
    root: PathBuf,
    manifest_relative: String,
    manifest_path: PathBuf,
    config_path: PathBuf,
}

impl InitTarget {
    fn resolve(
        project_root: impl AsRef<Path>,
        output_path: Option<&Path>,
    ) -> Result<Self, Box<Diagnostic>> {
        let (config, paths) = ProjectPaths::discover(project_root)?;
        let root = fs::canonicalize(&paths.root).map_err(|error| {
            Box::new(Diagnostic::error(
                "PROJECT_ROOT_NOT_FOUND",
                "Unone project root not found",
                format!("{}: {}", paths.root.display(), error),
            ))
        })?;
        let manifest_relative =
            init_manifest_relative(&root, output_path, config.asset_manifest.as_deref())?;
        let manifest_path = resolve_project_path(&root, &manifest_relative)?;
        let config_path = resolve_project_path(&root, "project.unone.json")?;
        Ok(Self {
            root,
            manifest_relative,
            manifest_path,
            config_path,
        })
    }
}

/// The requested output path made project-relative, else the configured
/// manifest, else assets/manifest.json.
fn init_manifest_relative(
    root: &Path,
    output_path: Option<&Path>,
    configured: Option<&str>,
) -> Result<String, Box<Diagnostic>> {
    Ok(match output_path {
        Some(path) if path.is_absolute() => match path.strip_prefix(root) {
            Ok(relative) => relative.to_string_lossy().replace('\\', "/"),
            Err(_) => {
                return Err(Box::new(Diagnostic::error(
                    "ASSET_MANIFEST_OUTPUT_OUTSIDE_PROJECT",
                    "Asset manifest output path is outside the project root",
                    "asset init only modifies the current game project's manifest and project configuration.",
                )));
            }
        },
        Some(path) => path.to_string_lossy().replace('\\', "/"),
        None => configured
            .map(|path| path.replace('\\', "/"))
            .unwrap_or_else(|| "assets/manifest.json".to_string()),
    })
}

/// The existing manifest (or a new empty one) plus the new asset, which must
/// be valid and must not reuse a declared id.
fn manifest_with_new_asset(
    target: &InitTarget,
    new_asset: Option<&AssetSpec>,
) -> Result<AssetManifest, Box<Diagnostic>> {
    let mut manifest = if target.manifest_path.is_file() {
        load_asset_manifest_file(&target.root, &target.manifest_path)?
    } else {
        AssetManifest {
            version: SUPPORTED_ASSET_MANIFEST_VERSION,
            assets: Vec::new(),
        }
    };
    let Some(asset) = new_asset else {
        return Ok(manifest);
    };
    validate_asset_spec(asset)?;
    validate_asset_paths(&target.root, asset)?;
    if manifest
        .assets
        .iter()
        .any(|existing| existing.id == asset.id)
    {
        return Err(Box::new(Diagnostic::error(
            "ASSET_MANIFEST_DUPLICATE_ID",
            "Asset manifest already has the same asset id",
            format!(
                "Asset id '{}' already exists; this prevents asset init from silently overwriting the existing declaration.",
                asset.id
            ),
        )));
    }
    manifest.assets.push(asset.clone());
    Ok(manifest)
}

/// Serialize the manifest and create its directory. Nothing has been written
/// yet, so these failures report no changed files.
fn prepare_manifest_write(
    manifest_path: &Path,
    manifest: &AssetManifest,
) -> Result<Vec<u8>, Box<Diagnostic>> {
    let bytes = serde_json::to_vec_pretty(manifest).map_err(|error| {
        Box::new(Diagnostic::error(
            "ASSET_MANIFEST_WRITE_FAILED",
            "Unable to serialize asset manifest",
            error.to_string(),
        ))
    })?;
    if let Some(parent) = manifest_path.parent()
        && let Err(error) = fs::create_dir_all(parent)
    {
        return Err(Box::new(Diagnostic::error(
            "ASSET_MANIFEST_WRITE_FAILED",
            "Unable to create asset manifest directory",
            format!("{}: {}", parent.display(), error),
        )));
    }
    Ok(bytes)
}

/// Make project.unone.json name the manifest. Returns whether the file was
/// rewritten; it is left alone when it already names this manifest.
fn point_config_at_manifest(
    config_path: &Path,
    manifest_relative: &str,
) -> Result<bool, Box<Diagnostic>> {
    let config_text = fs::read_to_string(config_path).map_err(|error| {
        Box::new(Diagnostic::error(
            "PROJECT_CONFIG_READ_FAILED",
            "Unable to update asset manifest configuration",
            format!("{}: {}", config_path.display(), error),
        ))
    })?;
    let mut config_json: serde_json::Value =
        serde_json::from_str(&config_text).map_err(|error| {
            Box::new(Diagnostic::error(
                "PROJECT_CONFIG_INVALID",
                "Unone project configuration is not valid JSON",
                error.to_string(),
            ))
        })?;
    let Some(config_object) = config_json.as_object_mut() else {
        return Err(Box::new(Diagnostic::error(
            "PROJECT_CONFIG_INVALID",
            "Project configuration must be a JSON object",
            "asset init requires asset_manifest to be set in project.unone.json.",
        )));
    };
    if config_object
        .get("asset_manifest")
        .and_then(|value| value.as_str())
        == Some(manifest_relative)
    {
        return Ok(false);
    }
    config_object.insert(
        "asset_manifest".to_string(),
        serde_json::Value::String(manifest_relative.to_string()),
    );
    let bytes = serde_json::to_vec_pretty(&config_json).map_err(|error| {
        Box::new(Diagnostic::error(
            "PROJECT_CONFIG_WRITE_FAILED",
            "Unable to serialize project configuration",
            error.to_string(),
        ))
    })?;
    fs::write(config_path, bytes).map_err(|error| {
        Box::new(Diagnostic::error(
            "PROJECT_CONFIG_WRITE_FAILED",
            "Unable to update asset_manifest configuration",
            error.to_string(),
        ))
    })?;
    Ok(true)
}

fn describe_command_argv(root: &Path, asset_id: &str) -> Vec<String> {
    vec![
        "--project".to_string(),
        root.display().to_string(),
        "asset".to_string(),
        "describe".to_string(),
        "--id".to_string(),
        asset_id.to_string(),
        "--json".to_string(),
    ]
}

/// The files asset init has written so far; a later failure still reports them.
#[derive(Default)]
struct InitWrites {
    changed_files: Vec<String>,
    effects: Vec<String>,
}

impl InitWrites {
    fn record(&mut self, path: &Path) {
        let path = path.display().to_string();
        self.changed_files.push(path.clone());
        self.effects.push(format!("asset init wrote {path}"));
    }

    fn failure(self, mut diagnostic: Diagnostic) -> EngineResult<AssetInitReport> {
        diagnostic.facts = serde_json::json!({"changed_files": self.changed_files});
        let mut result = EngineResult::failure(diagnostic);
        result.effects = self.effects;
        result
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::tempdir;

    use super::{AssetSpec, init_asset_manifest};
    use crate::asset::workflow_test_support::write_project;

    #[test]
    fn asset_init_creates_contract_and_adds_explicit_declaration() {
        let dir = tempdir().unwrap();
        write_project(
            dir.path(),
            r#"{"name":"asset-init","main_scene":"scenes/main.scene.json"}"#,
            r#"{"entities":[]}"#,
        );
        let first = init_asset_manifest(dir.path(), None, None);
        assert!(first.ok);
        assert!(first.value.as_ref().unwrap().created);
        let manifest_path = dir.path().join("assets/manifest.json");
        let manifest: super::AssetManifest =
            serde_json::from_str(&fs::read_to_string(&manifest_path).unwrap()).unwrap();
        assert_eq!(manifest.version, 1);
        assert!(manifest.assets.is_empty());
        let config: serde_json::Value = serde_json::from_str(
            &fs::read_to_string(dir.path().join("project.unone.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(config["asset_manifest"], "assets/manifest.json");

        let second = init_asset_manifest(
            dir.path(),
            None,
            Some(AssetSpec {
                id: "asset://bird".to_string(),
                source: "assets/bird.svg".to_string(),
                kind: "texture2d".to_string(),
                bundle: "content".to_string(),
                files: Vec::new(),
                encoding: None, import: None,
            }),
        );
        assert!(second.ok, "{:?}", second.diagnostics);
        let second = second.value.unwrap();
        assert_eq!(second.assets.len(), 1);
        assert_eq!(
            second.describe_argv,
            Some(vec![
                "--project".to_string(),
                dir.path().canonicalize().unwrap().display().to_string(),
                "asset".to_string(),
                "describe".to_string(),
                "--id".to_string(),
                "asset://bird".to_string(),
                "--json".to_string(),
            ])
        );
    }

    #[test]
    fn empty_asset_init_reports_actual_writes_without_inventing_a_describe_id() {
        let dir = tempdir().unwrap();
        write_project(
            dir.path(),
            r#"{"name":"asset-init-empty","main_scene":"scenes/main.scene.json"}"#,
            r#"{"entities":[]}"#,
        );
        let first = init_asset_manifest(dir.path(), None, None);
        assert!(first.ok, "{:?}", first.diagnostics);
        let first = first.value.unwrap();
        assert_eq!(first.changed_files.len(), 2);
        assert!(
            first
                .changed_files
                .iter()
                .any(|path| path.ends_with("assets\\manifest.json")
                    || path.ends_with("assets/manifest.json"))
        );
        assert!(
            first
                .changed_files
                .iter()
                .any(|path| path.ends_with("project.unone.json"))
        );
        assert_eq!(first.describe_argv, None);

        let second = init_asset_manifest(dir.path(), None, None);
        assert!(second.ok, "{:?}", second.diagnostics);
        let second = second.value.unwrap();
        assert!(second.changed_files.is_empty());
        assert_eq!(second.describe_argv, None);
    }

    #[test]
    fn asset_init_reports_a_manifest_write_when_the_followup_config_write_fails() {
        let dir = tempdir().unwrap();
        write_project(
            dir.path(),
            r#"{"name":"asset-init-partial","main_scene":"scenes/main.scene.json"}"#,
            r#"{"entities":[]}"#,
        );
        let config_path = dir.path().join("project.unone.json");
        let mut permissions = fs::metadata(&config_path).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&config_path, permissions).unwrap();

        let result = init_asset_manifest(dir.path(), None, None);
        assert!(
            !result.ok,
            "a read-only project config must not report init success"
        );
        assert_eq!(result.diagnostics[0].code, "PROJECT_CONFIG_WRITE_FAILED");
        assert!(result.effects.iter().any(|effect| {
            effect.contains("assets\\manifest.json") || effect.contains("assets/manifest.json")
        }));
        assert!(dir.path().join("assets/manifest.json").is_file());
        assert_eq!(
            result.diagnostics[0].facts["changed_files"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }
}
