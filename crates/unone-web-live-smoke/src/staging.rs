//! Bytes the host hands over: the shared input buffer, data assets staged
//! for the next load, and bundle verification.

use super::*;
#[cfg(feature = "dev-tools")]
use unone_engine::{BundleSpec, BundleVerifier};

#[cfg(feature = "dev-tools")]
thread_local! {
    static BUNDLE_VERIFIER: RefCell<Option<BundleVerifier>> = const { RefCell::new(None) };
}

#[unsafe(no_mangle)]
pub extern "C" fn unone_web_alloc(length: usize) -> *mut u8 {
    INPUT_BUFFER.with(|buffer| {
        let mut buffer = buffer.borrow_mut();
        buffer.resize(length, 0);
        buffer.as_mut_ptr()
    })
}

/// Reserve `length` bytes for the data asset whose UTF-8 id the host just
/// wrote with unone_web_alloc (`id_length` bytes), and return where the host
/// copies the asset. The next unone_web_load_project consumes every staged
/// asset. Null when the id is not valid UTF-8; the error is the observation.
#[unsafe(no_mangle)]
pub extern "C" fn unone_web_stage_data(id_length: usize, length: usize) -> *mut u8 {
    let id = INPUT_BUFFER.with(|buffer| {
        let buffer = buffer.borrow();
        buffer.get(..id_length).and_then(|id| std::str::from_utf8(id).ok()).map(str::to_owned)
    });
    let Some(id) = id else {
        write_error("DATA_ASSET_ID_INVALID: staged data asset id is not UTF-8 in the input buffer");
        return std::ptr::null_mut();
    };
    STAGED_DATA.with(|staged| {
        let mut staged = staged.borrow_mut();
        let bytes = staged.entry(id).or_default();
        *bytes = vec![0; length];
        bytes.as_mut_ptr()
    })
}

#[unsafe(no_mangle)]
/// # Safety
///
/// `pointer` must reference `length` readable UTF-8 JSON bytes for the
/// duration of this call. The payload must contain `id`, `sha256` and
/// `size_bytes` fields describing the expected bundle content.
#[cfg(feature = "dev-tools")]
pub unsafe extern "C" fn unone_web_bundle_begin(pointer: *const u8, length: usize) -> i32 {
    if pointer.is_null() {
        write_error("bundle spec pointer is null");
        return -1;
    }
    let bytes = unsafe { std::slice::from_raw_parts(pointer, length) };
    let spec: BundleSpec = match serde_json::from_slice(bytes) {
        Ok(spec) => spec,
        Err(error) => {
            write_error(format!("bundle spec is invalid JSON: {error}"));
            return -1;
        }
    };
    let bundle_id = spec.id.clone();
    BUNDLE_VERIFIER.with(|verifier| *verifier.borrow_mut() = Some(BundleVerifier::new(&spec)));
    let value = serde_json::json!({
        "ok": true,
        "kind": "bundle_verification",
        "status": "started",
        "bundle_id": bundle_id,
    });
    OUTPUT.with(|output| *output.borrow_mut() = serde_json::to_vec(&value).unwrap_or_default());
    0
}

#[unsafe(no_mangle)]
/// # Safety
///
/// `pointer` must reference `length` readable bytes for the duration of this
/// call. A null pointer is only valid when `length` is zero.
#[cfg(feature = "dev-tools")]
pub unsafe extern "C" fn unone_web_bundle_write(pointer: *const u8, length: usize) -> i32 {
    if pointer.is_null() && length != 0 {
        write_error("bundle chunk pointer is null for non-empty chunk");
        return -1;
    }
    let bytes = if length == 0 {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(pointer, length) }
    };
    BUNDLE_VERIFIER.with(|verifier| {
        let mut binding = verifier.borrow_mut();
        let Some(verifier) = binding.as_mut() else {
            write_error("bundle verifier has not started");
            return -1;
        };
        verifier.update(bytes);
        0
    })
}

#[unsafe(no_mangle)]
#[cfg(feature = "dev-tools")]
pub extern "C" fn unone_web_bundle_finish() -> i32 {
    let verifier = BUNDLE_VERIFIER.with(|verifier| verifier.borrow_mut().take());
    let Some(verifier) = verifier else {
        write_error("bundle verifier has not started");
        return -1;
    };
    match verifier.finish() {
        Ok(result) => {
            let value = serde_json::json!({
                "ok": true,
                "kind": "bundle_verification",
                "status": "verified",
                "value": result,
            });
            OUTPUT.with(|output| {
                *output.borrow_mut() = serde_json::to_vec(&value).unwrap_or_default()
            });
            0
        }
        Err(diagnostic) => {
            write_diagnostic(&diagnostic);
            -1
        }
    }
}
