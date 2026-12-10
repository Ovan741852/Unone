//! Installing bundles: verified streaming into the cache, dependencies
//! first.
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
};

use sha2::{Digest, Sha256};

use crate::diagnostics::Diagnostic;

use super::*;

pub(super) struct FileVerification {
    pub(super) size: u64,
    pub(super) sha256: String,
}

impl BundleManager {
    pub(super) fn install_recursive(
        &self,
        manifest: &BundleManifest,
        spec: &BundleSpec,
        visiting: &mut BTreeSet<String>,
        installed: &mut BTreeMap<String, String>,
        fetcher: &mut dyn BundleFetcher,
    ) -> Result<(), Box<Diagnostic>> {
        if installed.contains_key(&spec.id) {
            return Ok(());
        }
        if !visiting.insert(spec.id.clone()) {
            return Err(Box::new(Diagnostic::error(
                "BUNDLE_DEPENDENCY_CYCLE",
                "Bundle dependency cycle detected",
                format!(
                    "A dependency cycle was found while installing '{}'.",
                    spec.id
                ),
            )));
        }
        for dependency in &spec.dependencies {
            let Some(dependency_spec) = manifest
                .bundles
                .iter()
                .find(|candidate| candidate.id == *dependency)
            else {
                return Err(Box::new(Diagnostic::error(
                    "BUNDLE_DEPENDENCY_NOT_FOUND",
                    "Bundle dependency not found",
                    format!(
                        "Bundle '{}' depends on '{}', but the manifest does not contain that entry.",
                        spec.id, dependency
                    ),
                )));
            };
            self.install_recursive(manifest, dependency_spec, visiting, installed, fetcher)?;
        }
        self.cache_bundle(spec, fetcher)?;
        installed.insert(spec.id.clone(), spec.sha256.clone());
        visiting.remove(&spec.id);
        Ok(())
    }

    /// Puts `spec`'s verified bytes in the cache unless a good copy is there,
    /// replacing a corrupt one.
    fn cache_bundle(&self, spec: &BundleSpec, fetcher: &mut dyn BundleFetcher) -> Result<(), Box<Diagnostic>> {
        let staging_dir = self.checked_project_path(
            &self.staging_dir,
            "bundle staging",
            "BUNDLE_STORAGE_PATH_UNSAFE",
        )?;
        fs::create_dir_all(&staging_dir).map_err(|err| {
            Box::new(Diagnostic::error(
                "BUNDLE_STORAGE_FAILED",
                "Could not create bundle staging",
                err.to_string(),
            ))
        })?;
        let cache_dir = self.checked_project_path(
            &self.cache_dir,
            "bundle cache",
            "BUNDLE_STORAGE_PATH_UNSAFE",
        )?;
        fs::create_dir_all(&cache_dir).map_err(|err| {
            Box::new(Diagnostic::error(
                "BUNDLE_STORAGE_FAILED",
                "Could not create the bundle cache",
                err.to_string(),
            ))
        })?;
        let cache_path = self.cache_path(spec)?;
        if cache_path.exists() && !self.verify_cache(spec) {
            fs::remove_file(&cache_path).map_err(|err| {
                Box::new(Diagnostic::error(
                    "BUNDLE_CACHE_CORRUPT",
                    "Could not remove the corrupt bundle cache",
                    err.to_string(),
                ))
            })?;
        }
        if !cache_path.exists() {
            let staged_path = self.checked_project_path(
                &self.staging_dir.join(format!("{}.part", spec.sha256)),
                "bundle staging",
                "BUNDLE_STORAGE_PATH_UNSAFE",
            )?;
            let mut reader = fetcher.open(spec)?;
            if let Err(diagnostic) = self.write_verified_stream(spec, &staged_path, &mut *reader) {
                let _ = fs::remove_file(&staged_path);
                return Err(diagnostic);
            }
            replace_staged_file(&staged_path, &cache_path).map_err(|err| {
                Box::new(Diagnostic::error(
                    "BUNDLE_CACHE_COMMIT_FAILED",
                    "Could not commit the bundle cache",
                    err.to_string(),
                ))
            })?;
        }
        Ok(())
    }

    pub(super) fn write_verified_stream(
        &self,
        spec: &BundleSpec,
        staged_path: &Path,
        reader: &mut dyn Read,
    ) -> Result<(), Box<Diagnostic>> {
        let mut file = File::create(staged_path).map_err(|err| {
            Box::new(Diagnostic::error(
                "BUNDLE_STAGING_FAILED",
                "Could not create the bundle staging file",
                format!("{}: {}", staged_path.display(), err),
            ))
        })?;
        let mut verifier = BundleVerifier::new(spec);
        let mut buffer = [0_u8; 64 * 1024];
        loop {
            let read = reader.read(&mut buffer).map_err(|err| {
                Box::new(Diagnostic::error(
                    "BUNDLE_FETCH_FAILED",
                    "Failed to read the bundle source",
                    format!("bundle '{}': {}", spec.id, err),
                ))
            })?;
            if read == 0 {
                break;
            }
            file.write_all(&buffer[..read]).map_err(|err| {
                Box::new(Diagnostic::error(
                    "BUNDLE_STAGING_FAILED",
                    "Failed to write bundle staging",
                    format!("bundle '{}': {}", spec.id, err),
                ))
            })?;
            verifier.update(&buffer[..read]);
        }
        file.flush().map_err(|err| {
            Box::new(Diagnostic::error(
                "BUNDLE_STAGING_FAILED",
                "Failed to flush bundle staging",
                format!("bundle '{}': {}", spec.id, err),
            ))
        })?;
        file.sync_all().map_err(|err| {
            Box::new(Diagnostic::error(
                "BUNDLE_STAGING_FAILED",
                "Failed to sync bundle staging",
                format!("bundle '{}': {}", spec.id, err),
            ))
        })?;
        verifier.finish().map(|_| ())
    }

    pub(in crate::bundle) fn cache_path(&self, spec: &BundleSpec) -> Result<PathBuf, Box<Diagnostic>> {
        self.checked_project_path(
            &self.cache_dir.join(format!("{}.bundle", spec.sha256)),
            "bundle cache",
            "BUNDLE_STORAGE_PATH_UNSAFE",
        )
    }

    pub(super) fn verify_source(&self, spec: &BundleSpec) -> Result<FileVerification, String> {
        self.verify_path(&self.source_path(spec)?)
    }

    pub(super) fn verify_cache(&self, spec: &BundleSpec) -> bool {
        self.cache_path(spec)
            .and_then(|path| {
                self.verify_path(&path).map_err(|error| {
                    Box::new(Diagnostic::error(
                        "BUNDLE_CACHE_CORRUPT",
                        "Bundle cache verification failed",
                        error,
                    ))
                })
            })
            .map(|result| result.size == spec.size_bytes && result.sha256 == spec.sha256)
            .unwrap_or(false)
    }

    pub(super) fn verify_path(&self, path: &Path) -> Result<FileVerification, String> {
        let mut file = File::open(path).map_err(|err| err.to_string())?;
        let mut hasher = Sha256::new();
        let mut buffer = [0_u8; 64 * 1024];
        let mut size = 0_u64;
        loop {
            let read = file.read(&mut buffer).map_err(|err| err.to_string())?;
            if read == 0 {
                break;
            }
            size += read as u64;
            hasher.update(&buffer[..read]);
        }
        Ok(FileVerification {
            size,
            sha256: hex_digest(&hasher.finalize()),
        })
    }
}
