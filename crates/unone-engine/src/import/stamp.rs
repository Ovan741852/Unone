//! The import stamp: every file the last prepare read or wrote, so an
//! unchanged project is answered without reading a source.
use super::encode::{
    FLAC_ENCODING_VERSION, MP3_ENCODING_VERSION, PNG_ENCODING_VERSION, WEBP_ENCODING_VERSION, wants_flac, wants_mp3, wants_webp,
};
use super::{ImportReport, sha256};
use crate::{AssetSpec, ProjectConfig};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// A file's size and modification time; None when it does not exist.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct FileStamp {
    len: u64,
    modified_ns: u64,
}
pub(super) fn file_stamp(path: &Path) -> Option<FileStamp> {
    let meta = std::fs::metadata(path).ok()?;
    let modified = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some(FileStamp { len: meta.len(), modified_ns: u64::try_from(modified.as_nanos()).ok()? })
}

/// Every file the last successful prepare read or wrote, with where the roots
/// were, so an unchanged project is recognised by metadata alone (as make and
/// ninja do). A file whose time is not older than the stamp may have changed
/// within one clock tick of being recorded, so it never counts as unchanged.
/// The project file counts by what imports read of it (`config`), so adding a
/// test or a system to it leaves the imports up to date.
#[derive(Serialize, Deserialize)]
pub(super) struct ImportStamp {
    engine: String,
    #[serde(default)]
    png_encoding: u8,
    written_ns: u64,
    #[serde(default)]
    config: String,
    roots: BTreeMap<String, Option<PathBuf>>,
    files: BTreeMap<PathBuf, Option<FileStamp>>,
    imports: usize,
    unverified: Vec<String>,
}
pub(super) fn stamped_report(path: &Path, roots: &BTreeMap<String, Option<PathBuf>>, config: &str) -> Option<ImportReport> {
    let stamp: ImportStamp = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    if stamp.png_encoding != PNG_ENCODING_VERSION
        || stamp.engine != env!("CARGO_PKG_VERSION")
        || stamp.roots != *roots
        || stamp.config != config
    {
        return None;
    }
    for (file, recorded) in &stamp.files {
        if file_stamp(file) != *recorded || recorded.as_ref().is_some_and(|r| r.modified_ns >= stamp.written_ns) {
            return None;
        }
    }
    Some(ImportReport { imports: stamp.imports, up_to_date: true, unverified: stamp.unverified, ..ImportReport::default() })
}

impl ImportStamp {
    /// The stamp of a prepare that just finished, timed now.
    pub(super) fn new(
        config: String,
        roots: BTreeMap<String, Option<PathBuf>>,
        files: BTreeMap<PathBuf, Option<FileStamp>>,
        report: &ImportReport,
    ) -> Self {
        let written_ns = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .and_then(|now| u64::try_from(now.as_nanos()).ok())
            .unwrap_or(0);
        ImportStamp {
            engine: env!("CARGO_PKG_VERSION").to_string(),
            png_encoding: PNG_ENCODING_VERSION,
            written_ns,
            config,
            roots,
            files,
            imports: report.imports,
            unverified: report.unverified.clone(),
        }
    }

    /// Best effort: a stamp that cannot be written only costs the next prepare its shortcut.
    pub(super) fn write(&self, path: &Path) {
        if let Ok(text) = serde_json::to_vec(self) {
            let _ = std::fs::write(path, text);
        }
    }
}

/// What imports read of the project file, hashed for the stamp: its import
/// section, where the manifest is, and the encoders the imported assets use.
pub(super) fn stamp_config_digest(config: &ProjectConfig, imported: &[&AssetSpec]) -> String {
    let mut stamp_config = json!({"import": config.import, "asset_manifest": config.asset_manifest});
    if imported.iter().any(|a| a.kind == "texture2d" && wants_webp(a)) {
        // An older preparer could have written PNG bytes under a WebP declaration.
        stamp_config["webp_encoding"] = json!(WEBP_ENCODING_VERSION);
    }
    if imported.iter().any(|a| wants_flac(a)) {
        // An older preparer wrote the WAV bytes as they were.
        stamp_config["flac_encoding"] = json!(FLAC_ENCODING_VERSION);
    }
    if imported.iter().any(|a| wants_mp3(a)) {
        stamp_config["mp3_encoding"] = json!(MP3_ENCODING_VERSION);
    }
    sha256(&serde_json::to_vec(&stamp_config).unwrap_or_default())
}
