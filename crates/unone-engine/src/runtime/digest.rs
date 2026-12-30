//! Digests: the canonical one of an observation, by which two runs are the same.
use sha2::{Digest, Sha256};

use crate::world::WorldSnapshot;

pub(super) const DIGEST_CHUNK_BYTES: usize = 64 * 1024;

/// Compute the canonical digest for an already generated observation snapshot.
///
/// Packed instance pose bytes are presentation-only and are not hashed. The
/// digest still includes batch identity (`asset`, `count`, `format`) plus the
/// rest of `WorldSnapshot`. Encoding is read-only relative to runtime state.
pub fn observation_digest(snapshot: &WorldSnapshot) -> Result<String, serde_json::Error> {
    // The canonical bytes reach the hash in chunks as they are written: the
    // same digest, without first growing a world-sized buffer to hold them.
    let mut writer = std::io::BufWriter::with_capacity(DIGEST_CHUNK_BYTES, HashWriter(Sha256::new()));
    serde_json::to_writer(&mut writer, snapshot)?;
    let HashWriter(hash) = writer.into_inner().map_err(|error| <serde_json::Error as serde::ser::Error>::custom(error.into_error()))?;
    Ok(format!("sha256:{}", hex(&hash.finalize())))
}

/// Serialize the canonical world (no instance pose payloads) and its digest.
pub fn encode_observation(snapshot: &WorldSnapshot) -> Result<(Box<serde_json::value::RawValue>, String), serde_json::Error> {
    let raw = serde_json::value::to_raw_value(snapshot)?;
    let digest = format!("sha256:{}", hex_digest(raw.get().as_bytes()));
    Ok((raw, digest))
}

pub(super) fn hex_digest(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn hex(digest: &[u8]) -> String {
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Feeds every byte written to a SHA-256 hash.
struct HashWriter(Sha256);

impl std::io::Write for HashWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.update(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
