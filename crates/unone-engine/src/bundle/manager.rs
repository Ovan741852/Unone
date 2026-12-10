//! `BundleManager`: inspect, install and read the active generation of a
//! project's bundles.
use std::{collections::{BTreeMap, BTreeSet}, fs, path::{Path, PathBuf}};

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::asset::AssetSpec;
use crate::diagnostics::{ActionSuggestion, Diagnostic, EngineResult};
use crate::project::{ProjectPaths, resolve_project_path};

use super::*;

mod generation;
mod install;

use generation::{ActiveGeneration, LoadedActiveGeneration, active_generation_error};

#[derive(Debug, Clone, Serialize)]
pub struct BundleEntryReport {
    pub id: String,
    pub source: String,
    pub source_exists: bool,
    pub size_valid: bool,
    pub hash_valid: bool,
    pub cached: bool,
    pub cache_valid: bool,
    pub available: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BundleReport {
    pub manifest_version: u32,
    pub valid: bool,
    pub entries: Vec<BundleEntryReport>,
    pub active_generation: Option<u64>,
    pub active_bundles: BTreeMap<String, String>,
}

#[derive(Debug, Clone)]
pub struct BundleManager {
    root: PathBuf,
    manifest_path: PathBuf,
    cache_dir: PathBuf,
    staging_dir: PathBuf,
    active_dir: PathBuf,
}

impl BundleManager {
    pub fn from_project(project_root: impl AsRef<Path>) -> Result<Self, Box<Diagnostic>> {
        let (config, paths) = ProjectPaths::discover(project_root)?;
        let manifest = config
            .bundle_manifest
            .as_deref()
            .ok_or_else(|| {
                Box::new(Diagnostic::error(
                    "BUNDLE_MANIFEST_NOT_CONFIGURED",
                    "The project has no bundle manifest configured",
                    "Set bundle_manifest in project.unone.json; the engine does not guess a remote content directory.",
                ))
            })?;
        Self::new(paths.root, manifest)
    }

    pub fn new(
        root: impl AsRef<Path>,
        manifest_path: impl AsRef<Path>,
    ) -> Result<Self, Box<Diagnostic>> {
        let root = fs::canonicalize(root.as_ref()).map_err(|error| {
            Box::new(Diagnostic::error(
                "BUNDLE_PROJECT_ROOT_INVALID",
                "Could not resolve the bundle project root",
                format!("{}: {}", root.as_ref().display(), error),
            ))
        })?;
        let manifest_path = project_manifest_path(&root, manifest_path.as_ref())?;
        let manager = Self {
            root,
            manifest_path,
            cache_dir: PathBuf::new(),
            staging_dir: PathBuf::new(),
            active_dir: PathBuf::new(),
        };
        let storage_root = manager.root.join(".unone");
        let cache_dir = manager.checked_project_path(
            &storage_root.join("cache/bundles"),
            "bundle cache",
            "BUNDLE_STORAGE_PATH_UNSAFE",
        )?;
        let staging_dir = manager.checked_project_path(
            &storage_root.join("staging/bundles"),
            "bundle staging",
            "BUNDLE_STORAGE_PATH_UNSAFE",
        )?;
        let active_dir = manager.checked_project_path(
            &storage_root.join("active/bundles"),
            "active bundle storage",
            "BUNDLE_STORAGE_PATH_UNSAFE",
        )?;
        Ok(Self {
            cache_dir,
            staging_dir,
            active_dir,
            ..manager
        })
    }

    /// `spec` (bundle `bundle_id`) belongs to the active generation.
    fn check_active(&self, bundle_id: &str, spec: &BundleSpec) -> Result<(), Box<Diagnostic>> {
        let active = self
            .latest_active()
            .map_err(|error| Box::new(active_generation_error(error)))?;
        let Some(active) = active else {
            let mut diagnostic = Diagnostic::error(
                "BUNDLE_GENERATION_MISMATCH",
                "No bundle generation is active",
                format!("Install and activate a generation before reading bundle '{bundle_id}'."),
            );
            diagnostic.suggested_actions.push(ActionSuggestion {
                action: "install_bundle".to_string(),
                description: format!("Install and activate bundle '{bundle_id}'."),
                command: Some(format!("game bundle install {bundle_id}")),
            });
            return Err(Box::new(diagnostic));
        };
        if active.record.bundles.get(bundle_id) != Some(&spec.sha256) {
            let mut diagnostic = Diagnostic::error(
                "BUNDLE_GENERATION_MISMATCH",
                "Bundle does not belong to the active generation",
                format!(
                    "Bundle '{bundle_id}' manifest digest does not match the active generation; inactive content will not be read."
                ),
            );
            diagnostic.facts = serde_json::json!({
                "bundle_id": bundle_id,
                "generation": active.record.generation,
                "manifest_sha256": spec.sha256,
                "active_sha256": active.record.bundles.get(bundle_id),
            });
            diagnostic.suggested_actions.push(ActionSuggestion {
                action: "install_bundle".to_string(),
                description: format!(
                    "Reinstall bundle '{bundle_id}' to activate the current manifest."
                ),
                command: Some(format!("game bundle install {bundle_id}")),
            });
            return Err(Box::new(diagnostic));
        }
        Ok(())
    }

    pub fn inspect(&self) -> EngineResult<BundleReport> {
        let manifest = match self.read_manifest() {
            Ok(manifest) => manifest,
            Err(diagnostic) => return EngineResult::failure(*diagnostic),
        };
        let active = match self.latest_active() {
            Ok(active) => active,
            Err(error) => return EngineResult::failure(active_generation_error(error)),
        };
        match self.inspect_snapshot(&manifest, active.as_ref().map(|active| &active.record)) {
            Ok(report) => EngineResult::success(report),
            Err(diagnostic) => EngineResult::failure(*diagnostic),
        }
    }

    /// All report IO happens before activation. Install supplies the same
    /// validated manifest and selected closure that its new record will contain.
    fn inspect_snapshot(
        &self,
        manifest: &BundleManifest,
        active: Option<&ActiveGeneration>,
    ) -> Result<BundleReport, Box<Diagnostic>> {
        let mut valid = true;
        let mut entries = Vec::with_capacity(manifest.bundles.len());
        for spec in &manifest.bundles {
            let verification = self.verify_source(spec);
            let source_exists = verification.is_ok();
            let (size_valid, hash_valid, error) = match verification {
                Ok(result) => (
                    result.size == spec.size_bytes,
                    result.sha256 == spec.sha256,
                    None,
                ),
                Err(error) => (false, false, Some(error)),
            };
            let cache_path = self.cache_path(spec)?;
            let cached = cache_path.is_file();
            let cache_valid = cached && self.verify_cache(spec);
            let source_valid = source_exists && size_valid && hash_valid;
            let available = source_valid || cache_valid;
            if !available || (cached && !cache_valid) {
                valid = false;
            }
            entries.push(BundleEntryReport {
                id: spec.id.clone(),
                source: spec.source.clone(),
                source_exists,
                size_valid,
                hash_valid,
                cached,
                cache_valid,
                available,
                error,
            });
        }
        let active_generation = active.map(|value| value.generation);
        let active_bundles = active
            .map(|value| value.bundles.clone())
            .unwrap_or_default();
        Ok(BundleReport {
            manifest_version: manifest.version,
            valid,
            entries,
            active_generation,
            active_bundles,
        })
    }

    pub fn install(&self, bundle_id: &str) -> EngineResult<BundleReport> {
        self.install_selected(Some(bundle_id), false)
    }

    pub fn install_selected(
        &self,
        bundle_id: Option<&str>,
        all: bool,
    ) -> EngineResult<BundleReport> {
        let mut fetcher = LocalBundleFetcher { root: &self.root };
        self.install_selected_with_fetcher(bundle_id, all, &mut fetcher)
    }

    pub fn install_with_fetcher(
        &self,
        bundle_id: &str,
        fetcher: &mut dyn BundleFetcher,
    ) -> EngineResult<BundleReport> {
        self.install_selected_with_fetcher(Some(bundle_id), false, fetcher)
    }

    pub fn install_selected_with_fetcher(
        &self,
        bundle_id: Option<&str>,
        all: bool,
        fetcher: &mut dyn BundleFetcher,
    ) -> EngineResult<BundleReport> {
        let roots = match validate_selection(bundle_id, all) {
            Ok(selection) => selection,
            Err(diagnostic) => return EngineResult::failure(*diagnostic),
        };
        let manifest = match self.read_manifest() {
            Ok(manifest) => manifest,
            Err(diagnostic) => return EngineResult::failure(*diagnostic),
        };
        let roots = match select_roots(&manifest, roots) {
            Ok(roots) => roots,
            Err(diagnostic) => return EngineResult::failure(*diagnostic),
        };
        let previous = match self.latest_active() {
            Ok(active) => active,
            Err(error) => return EngineResult::failure(active_generation_error(error)),
        };
        let mut visiting = BTreeSet::new();
        let mut installed = BTreeMap::new();
        for root_spec in roots {
            if let Err(diagnostic) =
                self.install_recursive(&manifest, root_spec, &mut visiting, &mut installed, fetcher)
            {
                return EngineResult::failure(*diagnostic);
            }
        }
        let generation = match next_generation(previous.as_ref()) {
            Ok(generation) => generation,
            Err(diagnostic) => return EngineResult::failure(*diagnostic),
        };
        let active = ActiveGeneration {
            generation,
            manifest_version: manifest.version,
            bundles: installed,
        };
        let report = match self.inspect_snapshot(&manifest, Some(&active)) {
            Ok(report) => report,
            Err(diagnostic) => return EngineResult::failure(*diagnostic),
        };
        if let Err(err) = self.write_generation(&active) {
            return EngineResult::failure(Diagnostic::error(
                "BUNDLE_ACTIVATE_FAILED",
                "Bundle was verified but activation failed",
                format!("Could not create the active generation: {err}"),
            ));
        }
        let mut result = EngineResult::success(report);
        result
            .effects
            .push(format!("active bundle generation {} created", generation));
        result
    }

    /// Report the currently active bundle generation, if one was activated.
    pub fn active_generation(&self) -> Result<Option<u64>, Box<Diagnostic>> {
        self.latest_active()
            .map(|active| active.map(|active| active.record.generation))
            .map_err(|error| Box::new(active_generation_error(error)))
    }

    /// Return a token for one consistent manifest/active-record observation.
    ///
    /// The token is deliberately derived from the raw current manifest bytes
    /// and the identity/content of the newest formal active record. Callers can
    /// compare tokens before and after a read without combining generations.
    pub(crate) fn observation_token(&self) -> Result<String, Box<Diagnostic>> {
        let (_, manifest_bytes) = self.load_manifest()?;
        let active = self
            .latest_active()
            .map_err(|error| Box::new(active_generation_error(error)))?;
        let mut hasher = Sha256::new();
        hasher.update(b"unone-observation-v1\0manifest\0");
        hasher.update((manifest_bytes.len() as u64).to_le_bytes());
        hasher.update(&manifest_bytes);
        match active {
            Some(active) => {
                hasher.update(b"\0active\0");
                hasher.update(active.record.generation.to_le_bytes());
                if let Some(name) = active.path.file_name().and_then(|name| name.to_str()) {
                    hasher.update((name.len() as u64).to_le_bytes());
                    hasher.update(name.as_bytes());
                } else {
                    hasher.update(0_u64.to_le_bytes());
                }
                hasher.update((active.bytes.len() as u64).to_le_bytes());
                hasher.update(&active.bytes);
            }
            None => hasher.update(b"\0no-active-record\0"),
        }
        Ok(hex_digest(&hasher.finalize()))
    }

    /// Read the cached bytes of an activated bundle.
    ///
    /// Mirrors the Web host's `readActiveBundle`: the bundle must exist in the
    /// manifest, be part of the active generation, be cached and still match
    /// the manifest digest. The engine never fetches here; installing a
    /// generation stays a host-driven action.
    pub fn read_active_bundle(&self, bundle_id: &str) -> Result<Vec<u8>, Box<Diagnostic>> {
        let manifest = self.read_manifest()?;
        let Some(spec) = manifest.bundles.iter().find(|spec| spec.id == bundle_id) else {
            let mut diagnostic = Diagnostic::error(
                "BUNDLE_NOT_FOUND",
                "Requested bundle to read was not found",
                format!("The manifest does not contain bundle '{bundle_id}'."),
            );
            diagnostic.facts = serde_json::json!({
                "bundle_id": bundle_id,
                "available": manifest
                    .bundles
                    .iter()
                    .map(|spec| spec.id.clone())
                    .collect::<Vec<_>>(),
            });
            return Err(Box::new(diagnostic));
        };
        self.check_active(bundle_id, spec)?;
        let cache_path = self.cache_path(spec)?;
        let bytes = fs::read(&cache_path).map_err(|error| {
            Box::new(Diagnostic::error(
                "BUNDLE_CACHE_MISS",
                "Active bundle cache content was not found",
                format!("{}: {}", cache_path.display(), error),
            ))
        })?;
        if bytes.len() as u64 != spec.size_bytes || digest_bytes(&bytes) != spec.sha256 {
            return Err(Box::new(Diagnostic::error(
                "BUNDLE_CACHE_CORRUPT",
                "Active bundle cache content is corrupt",
                format!("Bundle '{bundle_id}' cache size or digest does not match the manifest."),
            )));
        }
        Ok(bytes)
    }

    /// Resolve one declared asset from the active generation.
    pub fn read_active_asset(&self, asset: &AssetSpec) -> Result<Vec<u8>, Box<Diagnostic>> {
        let archive = self.read_active_bundle(&asset.bundle)?;
        read_asset_from_archive(&archive, asset)
    }

    fn read_manifest(&self) -> Result<BundleManifest, Box<Diagnostic>> {
        self.load_manifest().map(|(manifest, _)| manifest)
    }

    fn load_manifest(&self) -> Result<(BundleManifest, Vec<u8>), Box<Diagnostic>> {
        let manifest_path = self.checked_project_path(
            &self.manifest_path,
            "bundle manifest",
            "BUNDLE_MANIFEST_PATH_UNSAFE",
        )?;
        let bytes = fs::read(&manifest_path).map_err(|err| {
            Box::new(Diagnostic::error(
                "BUNDLE_MANIFEST_READ_FAILED",
                "Could not read the bundle manifest",
                format!("{}: {}", manifest_path.display(), err),
            ))
        })?;
        let manifest = serde_json::from_slice(&bytes).map_err(|err| {
            Box::new(Diagnostic::error(
                "BUNDLE_MANIFEST_INVALID",
                "Bundle manifest is not valid JSON",
                format!("{}: {}", manifest_path.display(), err),
            ))
        })?;
        validate_bundle_manifest(&manifest)?;
        Ok((manifest, bytes))
    }

    fn checked_project_path(
        &self,
        path: &Path,
        label: &str,
        code: &str,
    ) -> Result<PathBuf, Box<Diagnostic>> {
        let relative = path.strip_prefix(&self.root).map_err(|_| {
            Box::new(Diagnostic::error(
                code,
                format!("{label} is not inside the project root"),
                format!("{} must be inside the project root.", path.display()),
            ))
        })?;
        resolve_project_path(&self.root, &normalize_relative_path(relative)).map_err(|diagnostic| {
            let mut diagnostic = *diagnostic;
            diagnostic.code = code.to_string();
            diagnostic.summary = format!("{label} path is unsafe");
            diagnostic.explanation = format!("{}: {}", label, diagnostic.explanation);
            Box::new(diagnostic)
        })
    }

    fn source_path(&self, spec: &BundleSpec) -> Result<PathBuf, String> {
        resolve_project_path(&self.root, &spec.source)
            .map_err(|diagnostic| format!("{}: {}", diagnostic.code, diagnostic.explanation))
    }

}

/// The manifest path inside `root`: a relative path, or an absolute one
/// under the root, either of which must be a safe project path.
fn project_manifest_path(root: &Path, manifest_path: &Path) -> Result<PathBuf, Box<Diagnostic>> {
    Ok(if manifest_path.is_absolute() {
        let relative = manifest_path.strip_prefix(root).map_err(|_| {
            Box::new(Diagnostic::error(
                "BUNDLE_MANIFEST_OUTSIDE_PROJECT",
                "Bundle manifest is outside the project root",
                format!(
                    "{} must be inside the project root.",
                    manifest_path.display()
                ),
            ))
        })?;
        resolve_project_path(root, &normalize_relative_path(relative)).map_err(|_| {
            Box::new(Diagnostic::error(
                "BUNDLE_MANIFEST_OUTSIDE_PROJECT",
                "Bundle manifest is outside the project root",
                format!(
                    "{} must be a safe project-relative path.",
                    manifest_path.display()
                ),
            ))
        })?
    } else {
        resolve_project_path(root, &manifest_path.to_string_lossy()).map_err(
            |_| {
                Box::new(Diagnostic::error(
                    "BUNDLE_MANIFEST_OUTSIDE_PROJECT",
                    "Bundle manifest is outside the project root",
                    format!(
                        "{} must be a safe project-relative path.",
                        manifest_path.display()
                    ),
                ))
            },
        )?
    })
}

/// The number after the previous active generation's.
fn next_generation(previous: Option<&LoadedActiveGeneration>) -> Result<u64, Box<Diagnostic>> {
    previous
        .map(|active| active.record.generation)
        .unwrap_or(0)
        .checked_add(1)
        .ok_or_else(|| {
            Box::new(Diagnostic::error(
                "BUNDLE_ACTIVATE_FAILED",
                "Could not allocate the next bundle generation",
                "The active generation number reached the u64 limit; the current active generation will not be overwritten.",
            ))
        })
}
