//! Streaming integrity checks: the host's bundle source, the incremental
//! verifier, and the local-file fetcher.
use std::{fs::File, io::Read, path::Path};

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::diagnostics::Diagnostic;

use super::*;

/// Host-owned source for a bundle.
///
/// Native callers can open a local file; Web/mobile callers can fetch or
/// decrypt bytes outside the engine and return a reader here. The engine only
/// owns streaming verification, staging and activation.
pub trait BundleFetcher {
    fn open(&mut self, spec: &BundleSpec) -> Result<Box<dyn Read + '_>, Box<Diagnostic>>;
}

/// Incremental integrity verifier shared by native storage and Web hosts.
///
/// Fetching, retry policy and persistence stay outside the engine. The engine
/// owns the one integrity rule so a host can feed a response in bounded chunks
/// without reimplementing the manifest contract in JavaScript or mobile code.
pub struct BundleVerifier {
    bundle_id: String,
    expected_sha256: String,
    expected_size_bytes: u64,
    hasher: Sha256,
    size_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct BundleVerification {
    pub bundle_id: String,
    pub size_bytes: u64,
    pub sha256: String,
}

impl BundleVerifier {
    pub fn new(spec: &BundleSpec) -> Self {
        Self {
            bundle_id: spec.id.clone(),
            expected_sha256: spec.sha256.clone(),
            expected_size_bytes: spec.size_bytes,
            hasher: Sha256::new(),
            size_bytes: 0,
        }
    }

    pub fn update(&mut self, bytes: &[u8]) {
        self.size_bytes += bytes.len() as u64;
        self.hasher.update(bytes);
    }

    pub fn finish(self) -> Result<BundleVerification, Box<Diagnostic>> {
        let actual_sha256 = hex_digest(&self.hasher.finalize());
        if self.size_bytes != self.expected_size_bytes || actual_sha256 != self.expected_sha256 {
            let mut diagnostic = Diagnostic::error(
                "BUNDLE_VERIFY_FAILED",
                "Bundle verification failed",
                format!(
                    "Bundle '{}' size or SHA-256 does not match the manifest.",
                    self.bundle_id
                ),
            );
            diagnostic.facts = serde_json::json!({
                "bundle_id": self.bundle_id,
                "actual_sha256": actual_sha256,
                "expected_sha256": self.expected_sha256,
                "actual_size_bytes": self.size_bytes,
                "expected_size_bytes": self.expected_size_bytes,
            });
            return Err(Box::new(diagnostic));
        }
        Ok(BundleVerification {
            bundle_id: self.bundle_id,
            size_bytes: self.size_bytes,
            sha256: actual_sha256,
        })
    }
}

pub(super) struct LocalBundleFetcher<'a> {
    pub(super) root: &'a Path,
}

impl BundleFetcher for LocalBundleFetcher<'_> {
    fn open(&mut self, spec: &BundleSpec) -> Result<Box<dyn Read + '_>, Box<Diagnostic>> {
        let path = resolve_bundle_source(self.root, "local bundle source", &spec.source)?;
        File::open(&path)
            .map(|file| Box::new(file) as Box<dyn Read>)
            .map_err(|err| {
                Box::new(Diagnostic::error(
                    "BUNDLE_FETCH_FAILED",
                    "Could not open the local bundle source",
                    format!("{}: {}", path.display(), err),
                ))
            })
    }
}
