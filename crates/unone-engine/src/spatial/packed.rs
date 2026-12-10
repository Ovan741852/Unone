//! USB1, the packed body encoding, and the body digest that hashes it.
use super::{validate::point_detailed, *};

/// Encode `USB1`, a little-endian u32 body count, then 40 bytes per body:
/// id:u32, category:u32, position:3xf32, radius:f32, previous:3xf32,
/// has_previous:u32 (0 or 1). Caller order is preserved.
pub fn pack_bodies(bodies: &[SpatialBody]) -> Result<Vec<u8>, String> {
    validate_bodies(bodies)?;
    let mut bytes = Vec::with_capacity(PACKED_HEADER_BYTES + bodies.len() * PACKED_BODY_BYTES);
    bytes.extend_from_slice(PACKED_MAGIC);
    bytes.extend_from_slice(&(bodies.len() as u32).to_le_bytes());
    for body in bodies {
        bytes.extend_from_slice(&body.id.to_le_bytes());
        bytes.extend_from_slice(&body.category.to_le_bytes());
        for value in body.position {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.extend_from_slice(&body.radius.to_le_bytes());
        for value in body.previous_position.unwrap_or(body.position) {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.extend_from_slice(&u32::from(body.previous_position.is_some()).to_le_bytes());
    }
    Ok(bytes)
}

/// SHA-256 of the canonical USB1 encoding produced by [`pack_bodies`], streamed
/// without building the packed buffer. World snapshots carry this instead of
/// every body so per-tick observation stays O(indices), not O(bodies).
pub(crate) fn bodies_digest(bodies: &[SpatialBody]) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(PACKED_MAGIC);
    hasher.update((bodies.len() as u32).to_le_bytes());
    for body in bodies {
        hasher.update(body.id.to_le_bytes());
        hasher.update(body.category.to_le_bytes());
        for value in body.position {
            hasher.update(value.to_le_bytes());
        }
        hasher.update(body.radius.to_le_bytes());
        for value in body.previous_position.unwrap_or(body.position) {
            hasher.update(value.to_le_bytes());
        }
        hasher.update(u32::from(body.previous_position.is_some()).to_le_bytes());
    }
    format!("{:x}", hasher.finalize())
}

pub fn unpack_bodies(bytes: &[u8]) -> Result<Vec<SpatialBody>, String> {
    unpack_bodies_detailed(bytes).map_err(|issue| issue.message)
}

pub(crate) fn unpack_bodies_detailed(bytes: &[u8]) -> Result<Vec<SpatialBody>, crate::diagnostics::InputDiagnostic> {
    let count = packed_body_count(bytes)?;
    let mut bodies = Vec::with_capacity(count);
    for (index, record) in bytes[PACKED_HEADER_BYTES..].chunks_exact(PACKED_BODY_BYTES).enumerate() {
        bodies.push(unpack_body(index + 1, record)?);
    }
    validate_bodies_detailed(&bodies)?;
    Ok(bodies)
}

/// The body count from a USB1 header, once the magic, the count limit and the
/// exact byte length check out.
fn packed_body_count(bytes: &[u8]) -> Result<usize, crate::diagnostics::InputDiagnostic> {
    use crate::diagnostics::InputDiagnostic;
    if bytes.len() < PACKED_HEADER_BYTES || &bytes[..4] != PACKED_MAGIC {
        return Err(InputDiagnostic::new(
            "packed spatial bodies require a USB1 header",
            "bodies.header",
            serde_json::json!({"byte_length":bytes.len(),"magic":bytes.iter().take(4).copied().collect::<Vec<_>>()}),
            serde_json::json!("USB1"),
        ));
    }
    let count = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
    if count > MAX_BODIES {
        return Err(InputDiagnostic::new(
            format!("packed body count exceeds {MAX_BODIES}"),
            "bodies.count",
            serde_json::json!(count),
            serde_json::json!({"max":MAX_BODIES}),
        ));
    }
    let expected = count.checked_mul(PACKED_BODY_BYTES).and_then(|length| length.checked_add(PACKED_HEADER_BYTES)).ok_or_else(|| {
        InputDiagnostic::new(
            "packed spatial body length overflow",
            "bodies.byte_length",
            serde_json::json!(bytes.len()),
            serde_json::json!("USB1 size within platform bounds"),
        )
    })?;
    if bytes.len() != expected {
        return Err(InputDiagnostic::new(
            format!("packed spatial bodies length must be {expected}, got {}", bytes.len()),
            "bodies.byte_length",
            serde_json::json!(bytes.len()),
            serde_json::json!(expected),
        ));
    }
    Ok(count)
}

/// Decode one 40-byte record; `n` is its one-based position. The previous
/// position is checked even when `has_previous` is 0.
fn unpack_body(n: usize, record: &[u8]) -> Result<SpatialBody, crate::diagnostics::InputDiagnostic> {
    let uint = |offset| u32::from_le_bytes(record[offset..offset + 4].try_into().unwrap());
    let float = |offset| f32::from_bits(uint(offset));
    let previous = [float(24), float(28), float(32)];
    point_detailed(previous, || (format!("packed bodies[{n}].previous_position"), format!("bodies[{n}].previous_position")))?;
    let previous_position = match uint(36) {
        0 => None,
        1 => Some(previous),
        other => {
            return Err(crate::diagnostics::InputDiagnostic::new(
                format!("packed bodies[{n}].has_previous must be 0 or 1"),
                format!("bodies[{n}].has_previous"),
                serde_json::json!(other),
                serde_json::json!([0, 1]),
            ));
        }
    };
    Ok(SpatialBody { id: uint(0), category: uint(4), position: [float(8), float(12), float(16)], radius: float(20), previous_position })
}
