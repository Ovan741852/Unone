//! The host surface and the app lifecycle: the surface descriptor, resize,
//! surface loss, pause and resume.

use crate::UnoneMobileSession;
use serde::Serialize;
use unone_engine::{Diagnostic, HostProject};

#[derive(Debug, Clone, Serialize)]
struct SafeArea {
    left_px: f64,
    top_px: f64,
    right_px: f64,
    bottom_px: f64,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct SurfaceState {
    width_px: u32,
    height_px: u32,
    scale_factor: f64,
    safe_area: SafeArea,
}

impl SurfaceState {
    /// A project loaded onto an existing surface takes its aspect, unless the
    /// project names one, and its safe-area insets.
    pub(crate) fn apply_to(&self, project: &mut HostProject) {
        if project.viewport_aspect.is_none() {
            project.viewport_aspect = Some(self.aspect());
        }
        project.viewport_safe_area = Some(self.normalized_insets());
    }

    /// Width over height.
    fn aspect(&self) -> f64 {
        f64::from(self.width_px) / f64::from(self.height_px)
    }

    /// The safe-area insets in percent of the surface, left, top, right, bottom.
    fn normalized_insets(&self) -> [f64; 4] {
        let w = f64::from(self.width_px);
        let h = f64::from(self.height_px);
        let safe = &self.safe_area;
        [safe.left_px * 100.0 / w, safe.top_px * 100.0 / h,
         safe.right_px * 100.0 / w, safe.bottom_px * 100.0 / h]
    }
}

fn validate_surface(
    width_px: u32,
    height_px: u32,
    scale_factor: f64,
    safe_left_px: f64,
    safe_top_px: f64,
    safe_right_px: f64,
    safe_bottom_px: f64,
) -> Result<SurfaceState, Box<Diagnostic>> {
    let safe_values = [safe_left_px, safe_top_px, safe_right_px, safe_bottom_px];
    let safe_values_valid = safe_values
        .iter()
        .all(|value| value.is_finite() && *value >= 0.0);
    let dimensions_valid = width_px > 0 && height_px > 0;
    let scale_valid = scale_factor.is_finite() && scale_factor > 0.0;
    let surface = SurfaceState {
        width_px,
        height_px,
        scale_factor,
        safe_area: SafeArea {
            left_px: safe_left_px,
            top_px: safe_top_px,
            right_px: safe_right_px,
            bottom_px: safe_bottom_px,
        },
    };
    // Validate in the same units the runtime uses, before accepting the host resize.
    let insets_fit = dimensions_valid && {
        let [left, top, right, bottom] = surface.normalized_insets();
        left + right < 100.0 && top + bottom < 100.0
    };
    if !dimensions_valid || !scale_valid || !safe_values_valid || !insets_fit {
        let mut diagnostic = Diagnostic::error(
            "MOBILE_SURFACE_INVALID",
            "mobile surface descriptor is invalid",
            "width and height must be positive, scale_factor must be finite and positive, and safe-area insets must be finite, non-negative, and leave a positive content area.",
        );
        diagnostic.facts = serde_json::json!({
            "width_px": width_px,
            "height_px": height_px,
            "scale_factor": scale_factor,
            "safe_area": {
                "left_px": safe_left_px,
                "top_px": safe_top_px,
                "right_px": safe_right_px,
                "bottom_px": safe_bottom_px,
            },
        });
        return Err(Box::new(diagnostic));
    }
    Ok(surface)
}

/// Update the host-owned surface descriptor. This does not recreate the
/// engine runtime or alter simulation state.
///
/// # Safety
///
/// `session` must be a live pointer returned by `unone_mobile_init`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn unone_mobile_resize(
    session: *mut UnoneMobileSession,
    width_px: u32,
    height_px: u32,
    scale_factor: f64,
    safe_left_px: f64,
    safe_top_px: f64,
    safe_right_px: f64,
    safe_bottom_px: f64,
) -> i32 {
    let Some(session) = (unsafe { session.as_mut() }) else {
        return -1;
    };
    let surface = match validate_surface(
        width_px,
        height_px,
        scale_factor,
        safe_left_px,
        safe_top_px,
        safe_right_px,
        safe_bottom_px,
    ) {
        Ok(surface) => surface,
        Err(diagnostic) => return session.write_diagnostic(*diagnostic),
    };
    if let Some(runtime) = session.runtime.as_mut() {
        let [left, top, right, bottom] = surface.normalized_insets();
        let updated = runtime.set_viewport_aspect(f64::from(width_px) / f64::from(height_px))
            .and_then(|()| runtime.set_viewport_safe_area(left, top, right, bottom));
        if let Err(diagnostic) = updated {
            return session.write_diagnostic(*diagnostic);
        }
    }
    session.surface = Some(surface);
    session.write_observation("surface_resized", None);
    0
}

/// Notify the adapter that the platform surface is gone. The runtime session
/// stays alive and can be paired with a later resize call.
///
/// # Safety
///
/// `session` must be a live pointer returned by `unone_mobile_init`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn unone_mobile_surface_lost(session: *mut UnoneMobileSession) -> i32 {
    let Some(session) = (unsafe { session.as_mut() }) else {
        return -1;
    };
    if let Some(runtime) = session.runtime.as_mut()
        && let Err(diagnostic) = runtime.set_viewport_safe_area(0.0, 0.0, 0.0, 0.0) {
        return session.write_diagnostic(*diagnostic);
    }
    session.surface = None;
    session.write_observation("surface_lost", Some("renderer_surface_recreated_by_host"));
    0
}

/// # Safety
///
/// `session` must be a live pointer returned by `unone_mobile_init`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn unone_mobile_pause(session: *mut UnoneMobileSession) -> i32 {
    let Some(session) = (unsafe { session.as_mut() }) else {
        return -1;
    };
    if session.runtime.is_none() {
        return session.write_error("cannot pause before a project is loaded");
    }
    session.paused = true;
    session.pending_input.release_all();
    session.write_observation("paused", Some("host_lifecycle_pause"));
    0
}

/// # Safety
///
/// `session` must be a live pointer returned by `unone_mobile_init`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn unone_mobile_resume(session: *mut UnoneMobileSession) -> i32 {
    let Some(session) = (unsafe { session.as_mut() }) else {
        return -1;
    };
    if session.runtime.is_none() {
        return session.write_error("cannot resume before a project is loaded");
    }
    session.paused = false;
    session.write_observation(
        "resumed",
        Some("host_lifecycle_resume_no_wall_clock_catch_up"),
    );
    0
}
