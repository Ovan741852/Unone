//! What a game projects itself: retained batches or one whole frame, never
//! both, and the viewport they are drawn to.

use std::collections::BTreeMap;

use crate::{
    ProjectedFrame,
    projected::{DesignView, MAX_PROJECTED_BATCHES, ProjectedBatch, ProjectedViewport, design_view, invalid},
};

#[derive(Debug, Clone, Default)]
pub(crate) struct Projection {
    batches: BTreeMap<String, ProjectedBatch>,
    frame: Option<ProjectedFrame>,
    /// Batches and frames count up together, for the runtime's life.
    revision: u64,
    viewport: ProjectedViewport,
    /// The design size when the project works in design pixels (display.pixels): what the game
    /// reads of the viewport and its scissors are converted (crate::projected::design_view).
    design: Option<[u32; 2]>,
    world_hidden: bool,
}

impl Projection {
    pub(crate) fn set_batch(&mut self, id: String, mut batch: ProjectedBatch) -> Result<(), String> {
        if self.frame.is_some() {
            return Err("PROJECTED_FRAME_MIXED: active Frame cannot mix legacy batches".into());
        }
        if id.is_empty() || id.len() > 128 {
            return Err(invalid("id1..128B required"));
        }
        if self.batches.get(&id).is_some_and(|old| old.same(&batch)) {
            return Ok(());
        }
        if !self.batches.contains_key(&id) && self.batches.len() >= MAX_PROJECTED_BATCHES {
            return Err("PROJECTED_LIMIT: at most256 batches".into());
        }
        let (mut vertices, mut indices) = (batch.vertices.len() / 40, batch.indices.len() / 4);
        for (key, b) in &self.batches {
            if key != &id {
                vertices += b.vertices.len() / 40;
                indices += b.indices.len() / 4;
            }
        }
        if vertices > 1_048_576 || indices > 6_291_456 {
            return Err("PROJECTED_LIMIT: world geometry budget exceeded".into());
        }
        batch.revision = self.revision.checked_add(1).ok_or("PROJECTED_REVISION_LIMIT")?;
        self.revision = batch.revision;
        self.batches.insert(id, batch);
        Ok(())
    }

    pub(crate) fn remove_batch(&mut self, id: &str) -> Result<(), String> {
        if self.frame.is_some() {
            return Err("PROJECTED_FRAME_MIXED: active Frame cannot mix legacy batches".into());
        }
        self.batches.remove(id).map(|_| ()).ok_or_else(|| format!("PROJECTED_MISSING: {id}"))
    }

    /// The viewport in the game's pixels (display.pixels).
    pub(crate) fn design_view(&self) -> DesignView {
        design_view(self.viewport.width, self.viewport.height, self.design)
    }

    pub(crate) fn set_viewport(&mut self, width: u32, height: u32) -> Result<(), String> {
        if width == 0 || height == 0 || width > 32768 || height > 32768 {
            return Err("PROJECTED_VIEWPORT_INVALID: pixel dimensions1..32768 required".into());
        }
        let old = &self.viewport;
        if old.width == width && old.height == height {
            return Ok(());
        }
        self.viewport = ProjectedViewport {
            width,
            height,
            aspect: width as f64 / height as f64,
            revision: old.revision.checked_add(1).ok_or("PROJECTED_REVISION_LIMIT")?,
        };
        Ok(())
    }

    pub(crate) fn set_frame(&mut self, mut frame: ProjectedFrame) -> Result<(), String> {
        if !self.batches.is_empty() {
            return Err("PROJECTED_FRAME_MIXED: remove legacy batches before setFrame".into());
        }
        if self.frame.as_ref().is_some_and(|old| old.same(&frame)) {
            return Ok(());
        }
        let revision = self.revision.checked_add(1).ok_or("PROJECTED_REVISION_LIMIT")?;
        frame.revision = revision;
        self.revision = revision;
        self.frame = Some(frame);
        Ok(())
    }

    pub(crate) fn set_design(&mut self, size: Option<[u32; 2]>) {
        self.design = size;
    }

    pub(crate) fn design(&self) -> Option<[u32; 2]> {
        self.design
    }

    pub(crate) fn viewport_revision(&self) -> u64 {
        self.viewport.revision
    }

    /// Whether the host draws the world behind what is projected.
    pub(crate) fn show_world(&mut self, visible: bool) {
        self.world_hidden = !visible;
    }

    /// A new scene: nothing projected, on the viewport there is.
    pub(super) fn clear(&mut self) {
        self.batches.clear();
        self.frame = None;
        self.world_hidden = false;
    }

    pub(super) fn batches(&self) -> &BTreeMap<String, ProjectedBatch> {
        &self.batches
    }

    pub(super) fn frame(&self) -> Option<&ProjectedFrame> {
        self.frame.as_ref()
    }

    pub(super) fn world_visible(&self) -> bool {
        !self.world_hidden
    }

    /// The viewport, while anything is drawn to it.
    pub(super) fn viewport_in_use(&self) -> Option<&ProjectedViewport> {
        (!self.batches.is_empty() || self.frame.is_some()).then_some(&self.viewport)
    }
}
