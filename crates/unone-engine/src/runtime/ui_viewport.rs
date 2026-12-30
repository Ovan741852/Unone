use super::EngineRuntime;
use crate::{Diagnostic, UiInsets, UiRect};

/// Stage coordinates span 0..100 on each axis. Insets are measured inward from
/// their named physical edge, independently of the requested UI rect origin.
#[derive(Debug, Clone, Copy)]
pub(super) struct UiViewportState {
    aspect: f64,
    revision: u64,
    insets: UiInsets,
}

impl UiViewportState {
    pub fn new(aspect: f64) -> Self {
        Self { aspect, revision: 0, insets: UiInsets::default() }
    }

    pub fn aspect(&self) -> f64 {
        self.aspect
    }

    /// Goes up with every change of the shape or the insets.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn insets(&self) -> UiInsets {
        self.insets
    }

    pub fn set_aspect(&mut self, aspect: f64) -> Result<(), Box<Diagnostic>> {
        if !aspect.is_finite() || aspect <= 0.0 {
            return Err(Box::new(Diagnostic::error(
                "VIEWPORT_ASPECT_INVALID",
                "viewport aspect must be a finite number greater than 0",
                format!("The host provided {aspect}; the engine will not infer UI layout from it."),
            )));
        }
        if self.aspect != aspect {
            self.aspect = aspect;
            self.revision += 1;
        }
        Ok(())
    }

    pub fn set_insets(&mut self, values: [f64; 4]) -> Result<(), Box<Diagnostic>> {
        let [left, top, right, bottom] = values;
        if values.iter().any(|n| !n.is_finite() || *n < 0.0) || left + right >= 100.0 || top + bottom >= 100.0 {
            return Err(Box::new(Diagnostic::error(
                "VIEWPORT_SAFE_AREA_INVALID",
                "Safe-area insets must be finite and nonnegative, and leave a positive usable width and height",
                format!("The host supplied {values:?} in percent of the stage axes."),
            )));
        }
        let insets = UiInsets { left, top, right, bottom };
        if self.insets != insets {
            self.insets = insets;
            self.revision += 1;
        }
        Ok(())
    }

    pub fn safe_rect(self) -> UiRect {
        let UiInsets { left, right, top, bottom } = self.insets;
        UiRect { x: left, y: bottom, width: 100.0 - (left + right), height: 100.0 - (top + bottom) }
    }

    pub fn fit(self, local: UiRect) -> UiRect {
        let safe = self.safe_rect();
        UiRect {
            x: safe.x + local.x * safe.width / 100.0,
            y: safe.y + local.y * safe.height / 100.0,
            width: local.width * safe.width / 100.0,
            height: local.height * safe.height / 100.0,
        }
    }
}

impl EngineRuntime {
    /// Tell the engine the shape of the viewport the host is drawing into.
    ///
    /// Anchored UI nodes resolve against this, so a host that never calls it
    /// gets the project's declared design shape (`display`), else the
    /// reference 16:9 layout; headless runs and tests use the same.
    pub fn set_viewport_aspect(&mut self, aspect: f64) -> Result<(), Box<Diagnostic>> {
        self.cells.ui_viewport.borrow_mut().set_aspect(aspect)
    }

    /// Update normalized stage insets. Left/right are percentages of the stage
    /// width, top/bottom of its height. Equal values leave the revision untouched.
    pub fn set_viewport_safe_area(&mut self, left: f64, top: f64, right: f64, bottom: f64) -> Result<(), Box<Diagnostic>> {
        self.cells.ui_viewport.borrow_mut().set_insets([left, top, right, bottom])
    }

    pub fn viewport_aspect(&self) -> f64 {
        self.cells.ui_viewport.borrow().aspect()
    }

    /// Physical render-target pixels. Hosts report this before each resized frame.
    pub fn set_viewport_size(&mut self, width: u32, height: u32) -> Result<(), Box<Diagnostic>> {
        self.cells
            .world
            .borrow_mut()
            .projection
            .set_viewport(width, height)
            .map_err(|e| Box::new(Diagnostic::error("PROJECTED_VIEWPORT_INVALID", "Invalid physical viewport", e)))?;
        self.set_viewport_aspect(width as f64 / height as f64)
    }
}
