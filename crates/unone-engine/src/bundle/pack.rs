//! `pack_project`: build the project's bundles and archives and rewrite its
//! bundle manifest, checking everything before the first write.
use std::{collections::{BTreeMap, BTreeSet}, fs, path::{Path, PathBuf}};

use serde::Serialize;

use crate::asset::{
    AssetManifest, AssetReference, AssetSpec, load_for_pack, read_scene_references,
};
use crate::diagnostics::{Diagnostic, EngineResult};
use crate::project::{ProjectConfig, ProjectPaths};

use super::*;

mod outputs;

use outputs::{preflight_pack_outputs, resolve_pack_output_path};

/// Bundle id, project-relative source and dependency ids.
type PackSource = (String, String, Vec<String>);
/// Archive entries (path inside the archive, bytes) per asset bundle id.
type AssetArchiveEntries = BTreeMap<String, Vec<(String, Vec<u8>)>>;

#[derive(Debug, Clone, Serialize)]
pub struct BundlePackReport {
    pub project_root: String,
    pub manifest_path: String,
    pub manifest_version: u32,
    pub manifest_changed: bool,
    pub project_config_changed: bool,
    pub bundles: Vec<BundleSpec>,
}

/// Generate the smallest runtime bundle manifest for a project.
///
/// Package the project sources and, when configured, deterministic asset
/// bundles. The archive is intentionally uncompressed and host-readable: the
/// engine owns content boundaries and integrity metadata, while each host owns
/// decoding and GPU/resource lifetime.
pub fn pack_project(
    project_root: impl AsRef<Path>,
    output_path: Option<&Path>,
) -> EngineResult<BundlePackReport> {
    match pack_project_at(project_root.as_ref(), output_path) {
        Ok(report) => EngineResult::success(report),
        Err(diagnostic) => EngineResult::failure(*diagnostic),
    }
}

/// Plan every bundle in memory, reserve all destinations, then write only what changed.
fn pack_project_at(
    project_root: &Path,
    output_path: Option<&Path>,
) -> Result<BundlePackReport, Box<Diagnostic>> {
    let root = fs::canonicalize(project_root).map_err(|error| {
        Box::new(Diagnostic::error(
            "PROJECT_ROOT_NOT_FOUND",
            "Unone project root was not found",
            format!("{}: {}", project_root.display(), error),
        ))
    })?;
    // Imported assets' files are produced before they are packed.
    #[cfg(feature = "dev-tools")]
    crate::import::prepare_imports(&root)?;
    let (config, paths) = ProjectPaths::discover(&root)?;
    let (manifest_path, manifest_relative) = resolve_pack_output_path(&root, output_path)?;
    let updated_config = config_pointing_at_manifest(&paths.config, &manifest_relative)?;
    let config_changed = updated_config.is_some();
    let plan = PackPlan::collect(&root, &config, &paths)?;
    plan.preflight(
        &root,
        &manifest_path,
        config_changed.then_some(paths.config.as_path()),
    )?;
    let config_bytes = updated_config
        .as_ref()
        .map(serialize_pack_config)
        .transpose()?;
    let bundles = plan.bundle_specs(&root, config_bytes.as_deref())?;
    let manifest = ManifestUpdate::prepare(&manifest_path, bundles)?;
    if let Some(bytes) = &config_bytes {
        write_atomic(&root, &paths.config, bytes).map_err(|error| {
            Box::new(Diagnostic::error(
                "PROJECT_CONFIG_WRITE_FAILED",
                "Could not update the bundle_manifest setting",
                error,
            ))
        })?;
    }
    plan.write_archives(&root)?;
    manifest.write(&root, &manifest_path)?;

    Ok(BundlePackReport {
        project_root: root.display().to_string(),
        manifest_path: manifest_path.display().to_string(),
        manifest_version: manifest.manifest.version,
        manifest_changed: manifest.changed,
        project_config_changed: config_changed,
        bundles: manifest.manifest.bundles,
    })
}

/// Read the project config and return it with `bundle_manifest` set to the
/// pack's manifest, or None when it already names that manifest.
fn config_pointing_at_manifest(
    config_path: &Path,
    manifest_relative: &str,
) -> Result<Option<serde_json::Value>, Box<Diagnostic>> {
    let mut config_json: serde_json::Value = fs::read_to_string(config_path)
        .map_err(|error| error.to_string())
        .and_then(|text| serde_json::from_str(&text).map_err(|error| error.to_string()))
        .map_err(|error| {
            Box::new(Diagnostic::error(
                "PROJECT_CONFIG_INVALID",
                "Could not prepare the project configuration for the bundle",
                error,
            ))
        })?;
    let Some(config_object) = config_json.as_object_mut() else {
        return Err(Box::new(Diagnostic::error(
            "PROJECT_CONFIG_INVALID",
            "Project configuration must be a JSON object",
            "bundle pack requires bundle_manifest to be set in project.unone.json.",
        )));
    };
    if config_object
        .get("bundle_manifest")
        .and_then(|value| value.as_str())
        == Some(manifest_relative)
    {
        return Ok(None);
    }
    config_object.insert(
        "bundle_manifest".to_string(),
        serde_json::Value::String(manifest_relative.to_string()),
    );
    Ok(Some(config_json))
}

fn serialize_pack_config(config_json: &serde_json::Value) -> Result<Vec<u8>, Box<Diagnostic>> {
    serde_json::to_vec_pretty(config_json).map_err(|error| {
        Box::new(Diagnostic::error(
            "PROJECT_CONFIG_WRITE_FAILED",
            "Could not serialize the bundle project configuration",
            error.to_string(),
        ))
    })
}

/// Everything one pack publishes, gathered in memory before any file is written.
struct PackPlan {
    /// Bundle id, project-relative source and dependency ids, in manifest order.
    sources: Vec<PackSource>,
    /// Asset archives built in memory, keyed by their `bundles/<id>.bundle` source.
    generated_archives: BTreeMap<String, Vec<u8>>,
    /// Files the pack reads; no pack output may land on or around them.
    authoring_inputs: Vec<PathBuf>,
}

impl PackPlan {
    fn collect(
        root: &Path,
        config: &ProjectConfig,
        paths: &ProjectPaths,
    ) -> Result<Self, Box<Diagnostic>> {
        let mut authoring_inputs = vec![paths.config.clone(), paths.entry_script.clone()];
        authoring_inputs.extend(paths.main_scene.iter().cloned());
        authoring_inputs.extend(paths.test_files.iter().cloned());
        authoring_inputs.extend(paths.asset_manifest.iter().cloned());
        let mut plan = Self {
            sources: project_sources(root, config)?,
            generated_archives: BTreeMap::new(),
            authoring_inputs,
        };
        let scene_references = read_scene_references(paths)?;
        if let Some(asset_manifest_path) = &paths.asset_manifest {
            plan.add_asset_bundles(root, asset_manifest_path, &scene_references)?;
        }
        Ok(plan)
    }

    /// Add the asset manifest itself and one generated archive per asset bundle id.
    fn add_asset_bundles(
        &mut self,
        root: &Path,
        asset_manifest_path: &Path,
        scene_references: &[AssetReference],
    ) -> Result<(), Box<Diagnostic>> {
        let asset_manifest_source = match asset_manifest_path.strip_prefix(root) {
            Ok(path) => normalize_relative_path(path),
            Err(_) => {
                return Err(Box::new(Diagnostic::error(
                    "BUNDLE_SOURCE_OUTSIDE_PROJECT",
                    "Asset manifest is outside the project root",
                    "The asset manifest must be a project-relative path.",
                )));
            }
        };
        validate_pack_source(root, "asset manifest", &asset_manifest_source)?;
        let asset_manifest = load_for_pack(root, asset_manifest_path)?;
        validate_pack_asset_references(scene_references, &asset_manifest)?;
        validate_generated_asset_bundle_ids(&asset_manifest, &self.sources)?;
        self.sources.push((
            "asset-manifest".to_string(),
            asset_manifest_source,
            vec!["project".to_string()],
        ));
        let grouped = self.read_asset_files(root, asset_manifest.assets)?;
        self.add_asset_archives(grouped)
    }

    /// Read each asset's source and companion files, grouped by bundle id.
    fn read_asset_files(
        &mut self,
        root: &Path,
        assets: Vec<AssetSpec>,
    ) -> Result<AssetArchiveEntries, Box<Diagnostic>> {
        let mut grouped = AssetArchiveEntries::new();
        for asset in assets {
            // A Spine skeleton without its atlas, or an effect without its
            // textures, is not usable content: companion files ship in the
            // same archive as the source they belong to.
            let sources = std::iter::once(asset.source.clone()).chain(asset.files.iter().cloned());
            for source in sources {
                let path = resolve_bundle_source(root, "asset bundle source", &source)?;
                self.authoring_inputs.push(path.clone());
                let bytes = fs::read(&path).map_err(|error| {
                    Box::new(Diagnostic::error(
                        "BUNDLE_ASSET_SOURCE_READ_FAILED",
                        "Could not read the asset bundle source",
                        format!("{}: {}", path.display(), error),
                    ))
                })?;
                grouped
                    .entry(asset.bundle.clone())
                    .or_default()
                    .push((normalize_source_path(&source), bytes));
            }
        }
        Ok(grouped)
    }

    fn add_asset_archives(
        &mut self,
        grouped: AssetArchiveEntries,
    ) -> Result<(), Box<Diagnostic>> {
        for (bundle_id, entries) in grouped {
            let archive = build_bundle_archive(entries).map_err(|error| {
                Box::new(Diagnostic::error(
                    "BUNDLE_ASSET_ARCHIVE_FAILED",
                    "Could not create the asset bundle archive",
                    error,
                ))
            })?;
            let source = format!("bundles/{bundle_id}.bundle");
            self.generated_archives.insert(source.clone(), archive);
            self.sources.push((
                bundle_id,
                source,
                vec!["project".to_string(), "asset-manifest".to_string()],
            ));
        }
        Ok(())
    }

    /// Reserve the manifest, every generated archive and the config staging file.
    fn preflight(
        &self,
        root: &Path,
        manifest_path: &Path,
        config_update: Option<&Path>,
    ) -> Result<(), Box<Diagnostic>> {
        let mut generated_outputs = vec![manifest_path.to_path_buf()];
        generated_outputs.extend(
            self.generated_archives
                .keys()
                .map(|source| root.join(source)),
        );
        preflight_pack_outputs(
            root,
            &self.authoring_inputs,
            &generated_outputs,
            config_update,
        )
    }

    /// Hash each source as it will ship: the updated config, a generated
    /// archive, or the file on disk.
    fn bundle_specs(
        &self,
        root: &Path,
        config_bytes: Option<&[u8]>,
    ) -> Result<Vec<BundleSpec>, Box<Diagnostic>> {
        let mut bundles = Vec::with_capacity(self.sources.len());
        for (id, source, dependencies) in &self.sources {
            let bytes = if id == "project"
                && let Some(bytes) = config_bytes
            {
                bytes.to_vec()
            } else if let Some(bytes) = self.generated_archives.get(source) {
                bytes.clone()
            } else {
                read_bundle_source(root, source)?
            };
            bundles.push(BundleSpec {
                id: id.clone(),
                version: "1".to_string(),
                source: source.clone(),
                sha256: digest_bytes(&bytes),
                size_bytes: bytes.len() as u64,
                dependencies: dependencies.clone(),
            });
        }
        Ok(bundles)
    }

    /// Write each generated archive whose bytes differ from the file on disk.
    fn write_archives(&self, root: &Path) -> Result<(), Box<Diagnostic>> {
        for (source, archive) in &self.generated_archives {
            let path = resolve_bundle_source(root, "generated bundle source", source)?;
            let changed = fs::read(&path)
                .map(|current| current != *archive)
                .unwrap_or(true);
            if changed {
                write_atomic(root, &path, archive).map_err(|error| {
                    Box::new(Diagnostic::error(
                        "BUNDLE_ASSET_ARCHIVE_WRITE_FAILED",
                        "Could not write the asset bundle archive",
                        error,
                    ))
                })?;
            }
        }
        Ok(())
    }
}

/// The project config, entry script and main scene, each checked to exist.
fn project_sources(
    root: &Path,
    config: &ProjectConfig,
) -> Result<Vec<PackSource>, Box<Diagnostic>> {
    validate_pack_source(root, "project config", "project.unone.json")?;
    let mut sources = vec![(
        "project".to_string(),
        "project.unone.json".to_string(),
        Vec::new(),
    )];
    validate_pack_source(root, "entry script", &config.entry_script)?;
    sources.push((
        "script".to_string(),
        normalize_source_path(&config.entry_script),
        vec!["project".to_string()],
    ));
    if let Some(scene) = &config.main_scene {
        validate_pack_source(root, "main scene", scene)?;
        sources.push((
            "scene".to_string(),
            normalize_source_path(scene),
            vec!["project".to_string()],
        ));
    }
    Ok(sources)
}

fn read_bundle_source(root: &Path, source: &str) -> Result<Vec<u8>, Box<Diagnostic>> {
    let path = resolve_bundle_source(root, "bundle source", source)?;
    fs::read(&path).map_err(|error| {
        Box::new(Diagnostic::error(
            "BUNDLE_SOURCE_READ_FAILED",
            "Could not read the bundle source",
            format!("{}: {}", path.display(), error),
        ))
    })
}

/// The next bundle manifest and whether its bytes differ from the file on disk.
struct ManifestUpdate {
    manifest: BundleManifest,
    bytes: Vec<u8>,
    changed: bool,
}

impl ManifestUpdate {
    /// Keep the previous version when the bundles are unchanged; otherwise bump it.
    fn prepare(manifest_path: &Path, bundles: Vec<BundleSpec>) -> Result<Self, Box<Diagnostic>> {
        let version = match read_existing_manifest(manifest_path)? {
            Some(previous) if previous.bundles == bundles => previous.version,
            Some(previous) => previous.version.saturating_add(1).max(1),
            None => 1,
        };
        let manifest = BundleManifest { version, bundles };
        let bytes = serde_json::to_vec_pretty(&manifest).map_err(|error| {
            Box::new(Diagnostic::error(
                "BUNDLE_MANIFEST_WRITE_FAILED",
                "Could not serialize the bundle manifest",
                error.to_string(),
            ))
        })?;
        let changed = fs::read(manifest_path)
            .map(|current| current != bytes)
            .unwrap_or(true);
        Ok(Self {
            manifest,
            bytes,
            changed,
        })
    }

    fn write(&self, root: &Path, manifest_path: &Path) -> Result<(), Box<Diagnostic>> {
        if self.changed {
            write_atomic(root, manifest_path, &self.bytes).map_err(|error| {
                Box::new(Diagnostic::error(
                    "BUNDLE_MANIFEST_WRITE_FAILED",
                    "Could not write the bundle manifest",
                    error,
                ))
            })?;
        }
        Ok(())
    }
}

fn validate_generated_asset_bundle_ids(
    manifest: &AssetManifest,
    sources: &[PackSource],
) -> Result<(), Box<Diagnostic>> {
    for asset in &manifest.assets {
        if sources.iter().any(|(id, _, _)| id == &asset.bundle) || asset.bundle == "asset-manifest"
        {
            return Err(Box::new(Diagnostic::error(
                "BUNDLE_ASSET_ID_COLLISION",
                "Asset bundle id conflicts with an existing bundle",
                format!(
                    "Asset '{}' points to bundle '{}', but that id is already used by the project, script, scene, or asset manifest.",
                    asset.id, asset.bundle
                ),
            )));
        }
    }
    Ok(())
}

fn validate_pack_asset_references(
    references: &[AssetReference],
    manifest: &AssetManifest,
) -> Result<(), Box<Diagnostic>> {
    let ids = manifest
        .assets
        .iter()
        .map(|asset| asset.id.as_str())
        .collect::<BTreeSet<_>>();
    let missing = references
        .iter()
        .filter(|reference| !ids.contains(reference.id.as_str()))
        .map(|reference| reference.id.clone())
        .collect::<BTreeSet<_>>();
    if missing.is_empty() {
        return Ok(());
    }
    let mut diagnostic = Diagnostic::error(
        "ASSET_REFERENCE_MISSING",
        "Bundle pack rejected an unresolved scene asset reference",
        "Every sprite/mesh3d asset id in the static main scene must be declared in the asset manifest first; do not package a project that the host cannot resolve reliably.",
    );
    diagnostic.facts = serde_json::json!({
        "missing_asset_ids": missing,
        "static_reference_scope": "main_scene only; assets created or selected by Luau are not statically discoverable",
    });
    diagnostic
        .suggested_actions
        .push(crate::diagnostics::ActionSuggestion {
            action: "declare_asset".to_string(),
            description: "Add the same id, source, kind, and bundle for the scene reference in the asset manifest."
                .to_string(),
            command: Some("game asset inspect --strict --json".to_string()),
        });
    Err(Box::new(diagnostic))
}

fn validate_pack_source(root: &Path, label: &str, source: &str) -> Result<(), Box<Diagnostic>> {
    let path = resolve_bundle_source(root, label, source)?;
    if !path.is_file() {
        return Err(Box::new(Diagnostic::error(
            "BUNDLE_SOURCE_NOT_FOUND",
            "Bundle source was not found",
            format!(
                "{label} points to '{}'; create the file or fix project.unone.json first.",
                path.display()
            ),
        )));
    }
    Ok(())
}

fn read_existing_manifest(path: &Path) -> Result<Option<BundleManifest>, Box<Diagnostic>> {
    match fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text).map(Some).map_err(|error| {
            Box::new(Diagnostic::error(
                "BUNDLE_MANIFEST_INVALID",
                "The existing bundle manifest is not valid JSON",
                format!("{}: {}", path.display(), error),
            ))
        }),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(Box::new(Diagnostic::error(
            "BUNDLE_MANIFEST_READ_FAILED",
            "Could not read the existing bundle manifest",
            format!("{}: {}", path.display(), error),
        ))),
    }
}
