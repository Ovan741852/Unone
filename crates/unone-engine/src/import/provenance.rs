//! The provenance file: what each imported asset's file was made from, and the
//! two fields a later prepare reads back to reuse an encoded file.
use super::stamp::{FileStamp, file_stamp};
use super::{error, sha256};
use crate::Diagnostic;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;

// Only read these two fields of each previous output, and only after a project stamp miss.
#[derive(Deserialize)]
pub(super) struct PreviousOutput {
    encoded_image_key: Option<String>,
    sha256: String,
}

#[derive(Deserialize)]
struct PreviousProvenance {
    version: u32,
    assets: BTreeMap<String, PreviousOutput>,
}

/// The last prepare's record of each asset; empty when the file is missing, unreadable or of another version.
pub(super) fn read_previous_provenance(path: &Path) -> BTreeMap<String, PreviousOutput> {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<PreviousProvenance>(&bytes).ok())
        .filter(|report| report.version == 1)
        .map(|report| report.assets)
        .unwrap_or_default()
}

pub(super) fn verified_image_digest(previous: Option<&PreviousOutput>, image_key: &str, artifact: &Path) -> Option<(String, FileStamp)> {
    let previous = previous.filter(|row| row.encoded_image_key.as_deref() == Some(image_key))?;
    let stamp = file_stamp(artifact)?;
    let digest = sha256(&std::fs::read(artifact).ok()?);
    (digest == previous.sha256).then_some((digest, stamp))
}

/// Writes the provenance file when its text changed.
pub(super) fn write_provenance_file(path: &Path, provenance: &BTreeMap<String, Value>) -> Result<(), Box<Diagnostic>> {
    let text = serde_json::to_string_pretty(&json!({"version": 1, "engine": env!("CARGO_PKG_VERSION"), "assets": provenance}))
        .map_err(|e| error("IMPORT_WRITE_FAILED", e.to_string()))?
        + "\n";
    if std::fs::read_to_string(path).ok().as_deref() != Some(text.as_str()) {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        std::fs::write(path, text).map_err(|e| error("IMPORT_WRITE_FAILED", e.to_string()))?;
    }
    Ok(())
}
