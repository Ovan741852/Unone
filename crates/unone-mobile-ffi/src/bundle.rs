//! Bundle staging: the host streams a bundle in, the session verifies it.

use crate::{UnoneMobileSession, bytes_from_ptr};
use unone_engine::{BundleSpec, BundleVerifier};

/// Begin verifying one host-fetched bundle. The host owns downloading and
/// staging; this adapter owns the shared size and SHA-256 rule.
///
/// # Safety
///
/// `session` must be live. `pointer` must reference `length` readable UTF-8
/// JSON bytes describing an engine `BundleSpec`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn unone_mobile_bundle_begin(
    session: *mut UnoneMobileSession,
    pointer: *const u8,
    length: usize,
) -> i32 {
    let Some(session) = (unsafe { session.as_mut() }) else {
        return -1;
    };
    let bytes = match unsafe { bytes_from_ptr(pointer, length) } {
        Ok(bytes) => bytes,
        Err(error) => return session.write_error(error),
    };
    let spec: BundleSpec = match serde_json::from_slice(&bytes) {
        Ok(spec) => spec,
        Err(error) => {
            return session.write_error(format!("bundle spec is invalid JSON: {error}"));
        }
    };
    let bundle_id = spec.id.clone();
    session.bundle_verifier = Some(BundleVerifier::new(&spec));
    session.output = serde_json::to_vec(&serde_json::json!({
        "ok": true,
        "kind": "bundle_verification",
        "status": "started",
        "bundle_id": bundle_id,
    }))
    .unwrap_or_default();
    0
}

/// Feed one bounded bundle chunk to the shared verifier.
///
/// # Safety
///
/// `session` must be live. `pointer` must reference `length` readable bytes;
/// a null pointer is valid only when `length` is zero.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn unone_mobile_bundle_write(
    session: *mut UnoneMobileSession,
    pointer: *const u8,
    length: usize,
) -> i32 {
    let Some(session) = (unsafe { session.as_mut() }) else {
        return -1;
    };
    let bytes = match unsafe { bytes_from_ptr(pointer, length) } {
        Ok(bytes) => bytes,
        Err(error) => return session.write_error(error),
    };
    let Some(verifier) = session.bundle_verifier.as_mut() else {
        return session.write_error("bundle verifier has not started");
    };
    verifier.update(&bytes);
    0
}

/// Finish bundle verification. The host must commit the staged bytes only
/// after this returns success; a failure does not alter any active generation.
///
/// # Safety
///
/// `session` must be live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn unone_mobile_bundle_finish(session: *mut UnoneMobileSession) -> i32 {
    let Some(session) = (unsafe { session.as_mut() }) else {
        return -1;
    };
    let Some(verifier) = session.bundle_verifier.take() else {
        return session.write_error("bundle verifier has not started");
    };
    match verifier.finish() {
        Ok(result) => {
            session.output = serde_json::to_vec(&serde_json::json!({
                "ok": true,
                "kind": "bundle_verification",
                "status": "verified",
                "value": result,
            }))
            .unwrap_or_default();
            0
        }
        Err(diagnostic) => session.write_diagnostic(*diagnostic),
    }
}
