//! The asset archive format: build an archive from entries, and read one
//! declared asset back out of it.

use serde::{Deserialize, Serialize};

use crate::asset::AssetSpec;
use crate::diagnostics::Diagnostic;

use super::*;

pub(super) const BUNDLE_ARCHIVE_MAGIC: &[u8] = b"UNONE-BUNDLE-1\n";

/// Only version 1 of the deterministic, uncompressed asset archive exists.
///
/// The engine writes and reads this format; each host owns decoding, caching
/// and GPU/resource lifetime.
pub const ASSET_ARCHIVE_VERSION: u32 = 1;

#[derive(Debug, Serialize, Deserialize)]
struct BundleArchiveHeader {
    version: u32,
    files: Vec<AssetArchiveEntry>,
}

/// One file inside an engine-produced asset archive.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssetArchiveEntry {
    pub path: String,
    pub offset: u64,
    pub size_bytes: u64,
    pub sha256: String,
}

/// Build the deterministic, indexed archive used by asset packs and exported players.
pub fn build_bundle_archive(mut entries: Vec<(String, Vec<u8>)>) -> Result<Vec<u8>, String> {
    entries.sort_by(|left, right| left.0.cmp(&right.0));
    let mut unique: Vec<(String, Vec<u8>)> = Vec::with_capacity(entries.len());
    for (path, bytes) in entries {
        if let Some((previous_path, previous_bytes)) = unique.last()
            && previous_path == &path
        {
            if previous_bytes != &bytes {
                return Err(format!(
                    "The asset bundle source path '{path}' resolved to conflicting contents"
                ));
            }
            continue;
        }
        unique.push((path, bytes));
    }
    let mut payload = Vec::new();
    let mut files = Vec::with_capacity(unique.len());
    for (path, bytes) in unique {
        let offset = payload.len() as u64;
        let size_bytes = bytes.len() as u64;
        files.push(AssetArchiveEntry {
            path,
            offset,
            size_bytes,
            sha256: digest_bytes(&bytes),
        });
        payload.extend_from_slice(&bytes);
    }
    let header = serde_json::to_vec(&BundleArchiveHeader { version: 1, files })
        .map_err(|error| format!("Failed to serialize the asset bundle archive header: {error}"))?;
    let header_len = u32::try_from(header.len())
        .map_err(|_| "The asset bundle archive header exceeds 4 GiB".to_string())?;
    let mut archive =
        Vec::with_capacity(BUNDLE_ARCHIVE_MAGIC.len() + 4 + header.len() + payload.len());
    archive.extend_from_slice(BUNDLE_ARCHIVE_MAGIC);
    archive.extend_from_slice(&header_len.to_le_bytes());
    archive.extend_from_slice(&header);
    archive.extend_from_slice(&payload);
    Ok(archive)
}

/// Read one declared asset out of a deterministic engine asset archive.
///
/// This is the Rust half of the same host contract the Web host implements in
/// `web/live/bundle-store.js`: the caller supplies already hash-verified bundle
/// bytes, the engine resolves the manifest source to an archive entry and
/// verifies that entry's own digest. The engine still does not decode, cache,
/// download or manage GPU resources for the asset.
pub fn read_asset_from_archive(
    archive: &[u8],
    asset: &AssetSpec,
) -> Result<Vec<u8>, Box<Diagnostic>> {
    let (header, payload_offset) = read_archive_header(archive, asset)?;
    let source = normalize_source_path(&asset.source);
    let Some(entry) = header.files.iter().find(|entry| entry.path == source) else {
        let mut diagnostic = Diagnostic::error(
            "ASSET_NOT_IN_BUNDLE",
            "Asset is not in the specified bundle",
            format!(
                "Asset '{}' source '{}' is not in bundle '{}' archive.",
                asset.id, source, asset.bundle
            ),
        );
        diagnostic.facts = serde_json::json!({
            "asset_id": asset.id,
            "source": source,
            "bundle": asset.bundle,
            "archive_files": header
                .files
                .iter()
                .map(|entry| entry.path.clone())
                .collect::<Vec<_>>(),
        });
        return Err(Box::new(diagnostic));
    };
    let range = entry_range(archive, payload_offset, entry, asset)?;
    let bytes = archive[range].to_vec();
    let digest = digest_bytes(&bytes);
    if digest != entry.sha256 {
        let mut diagnostic = Diagnostic::error(
            "ASSET_CONTENT_CORRUPT",
            "Asset content digest does not match the archive declaration",
            format!(
                "Asset '{}' content in bundle '{}' has a mismatched digest; the host must not use it.",
                asset.id, asset.bundle
            ),
        );
        diagnostic.facts = serde_json::json!({
            "asset_id": asset.id,
            "bundle": asset.bundle,
            "expected_sha256": entry.sha256,
            "actual_sha256": digest,
        });
        return Err(Box::new(diagnostic));
    }
    Ok(bytes)
}

/// The archive's header and where its payload starts; the magic, length,
/// JSON and version must all be right.
fn read_archive_header(archive: &[u8], asset: &AssetSpec) -> Result<(BundleArchiveHeader, usize), Box<Diagnostic>> {
    let header_len_offset = BUNDLE_ARCHIVE_MAGIC.len();
    let header_offset = header_len_offset + 4;
    if archive.len() < header_offset || !archive.starts_with(BUNDLE_ARCHIVE_MAGIC) {
        return Err(Box::new(Diagnostic::error(
            "ASSET_ARCHIVE_INVALID",
            "Asset bundle is not an engine archive",
            format!(
                "Bundle '{}' content has no engine asset archive header.",
                asset.bundle
            ),
        )));
    }
    let header_len = u32::from_le_bytes(
        archive[header_len_offset..header_offset]
            .try_into()
            .expect("archive header length slice is 4 bytes"),
    ) as usize;
    let payload_offset = match header_offset.checked_add(header_len) {
        Some(offset) if offset <= archive.len() => offset,
        _ => {
            return Err(Box::new(Diagnostic::error(
                "ASSET_ARCHIVE_INVALID",
                "Asset bundle header length exceeds the content",
                format!(
                    "Bundle '{}' declares a header longer than the verified bytes.",
                    asset.bundle
                ),
            )));
        }
    };
    let header: BundleArchiveHeader =
        serde_json::from_slice(&archive[header_offset..payload_offset]).map_err(|error| {
            Box::new(Diagnostic::error(
                "ASSET_ARCHIVE_INVALID",
                "Asset bundle header is not valid JSON",
                format!("bundle '{}': {error}", asset.bundle),
            ))
        })?;
    if header.version != ASSET_ARCHIVE_VERSION {
        return Err(Box::new(Diagnostic::error(
            "ASSET_ARCHIVE_INVALID",
            "Asset archive version is unsupported",
            format!(
                "Only asset archive version {ASSET_ARCHIVE_VERSION} is supported; an unsupported version is not silently treated as the current format."
            ),
        )));
    }
    Ok((header, payload_offset))
}

/// The bytes of `entry` in the archive, which must lie inside it.
fn entry_range(
    archive: &[u8],
    payload_offset: usize,
    entry: &AssetArchiveEntry,
    asset: &AssetSpec,
) -> Result<std::ops::Range<usize>, Box<Diagnostic>> {
    let start = usize::try_from(entry.offset).ok();
    let size = usize::try_from(entry.size_bytes).ok();
    start
        .zip(size)
        .and_then(|(start, size)| {
            let start = payload_offset.checked_add(start)?;
            let end = start.checked_add(size)?;
            (end <= archive.len()).then_some(start..end)
        })
        .ok_or_else(|| {
            Box::new(Diagnostic::error(
                "ASSET_ARCHIVE_INVALID",
                "Asset archive entry is outside the content",
                format!(
                    "Asset '{}' in bundle '{}' has offset/size outside the verified bytes.",
                    asset.id, asset.bundle
                ),
            ))
        })
}
