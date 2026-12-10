//! Input from the host: whole input frames, pointers and actions.

use crate::{UnoneMobileSession, bytes_from_ptr, str_from_ptr};
use unone_engine::{Vec2, parse_input_frame};

/// # Safety
///
/// `session` must be a live pointer returned by `unone_mobile_init`.
/// `pointer` must reference `length` readable UTF-8 JSON bytes containing an
/// engine `InputFrame`. The frame is consumed by the next tick.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn unone_mobile_set_input_frame(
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
    let frame = match parse_input_frame(&bytes) {
        Ok(frame) => frame,
        Err(diagnostic) => return session.write_diagnostic(*diagnostic),
    };
    if frame.physical.is_some() {return session.write_error("INPUT_PHYSICAL_UNSUPPORTED: mobile live ordered ingress is not implemented");}
    if let Err(error)=session.pending_input.queue_frame(frame){return session.write_error(error);}
    session.write_observation("input_frame_set", None);
    0
}

/// Set a pointer without JSON parsing for the high-frequency touch path.
#[unsafe(no_mangle)]
///
/// # Safety
///
/// `session` must be a live pointer returned by `unone_mobile_init`.
pub unsafe extern "C" fn unone_mobile_set_pointer(
    session: *mut UnoneMobileSession,
    x: f64,
    y: f64,
    down: i32,
) -> i32 {
    let Some(session) = (unsafe { session.as_mut() }) else {
        return -1;
    };
    if !x.is_finite() || !y.is_finite() {
        return session.write_error("pointer coordinates must be finite");
    }
    match session.pending_input.set_pointer(Vec2 { x, y }, down != 0) {
        Ok(()) => 0, Err(diagnostic) => session.write_diagnostic(*diagnostic),
    }
}

/// Set the host-normalized logical UI pointer position while preserving the
/// current world pointer and button state.
///
/// Hosts should call `unone_mobile_set_pointer` first when they need to set a
/// complete pointer frame, then use this function for a distinct UI-space
/// coordinate.
///
/// # Safety
///
/// `session` must be a live pointer returned by `unone_mobile_init`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn unone_mobile_set_screen_pointer(
    session: *mut UnoneMobileSession,
    x: f64,
    y: f64,
) -> i32 {
    let Some(session) = (unsafe { session.as_mut() }) else {
        return -1;
    };
    if !x.is_finite() || !y.is_finite() {
        return session.write_error("screen pointer coordinates must be finite");
    }
    match session.pending_input.set_screen_pointer(Vec2 { x, y }) {
        Ok(()) => 0, Err(diagnostic) => session.write_diagnostic(*diagnostic),
    }
}

/// Set one semantic action without JSON parsing. The action is consumed by
/// the next tick, so hosts should send both press and release state changes.
///
/// # Safety
///
/// `session` must be live. `pointer` must reference `length` readable UTF-8
/// bytes for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn unone_mobile_set_action(
    session: *mut UnoneMobileSession,
    pointer: *const u8,
    length: usize,
    is_down: i32,
) -> i32 {
    let Some(session) = (unsafe { session.as_mut() }) else {
        return -1;
    };
    let action = match unsafe { str_from_ptr(pointer, length) } {
        Ok(action) if !action.is_empty() => action,
        Ok(_) => return session.write_error("action name must not be empty"),
        Err(error) => return session.write_error(error),
    };
    session.pending_input.set_action(action, is_down != 0);
    0
}
