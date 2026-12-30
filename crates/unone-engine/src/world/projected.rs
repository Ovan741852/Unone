//! Projected batches and the viewport they are drawn to.

use super::World;
use crate::projected::{DesignView, MAX_PROJECTED_BATCHES, ProjectedBatch, ProjectedViewport, design_view, invalid};

impl World {
    pub(crate) fn set_projected(&mut self, id: String, mut batch: ProjectedBatch) -> Result<(), String> {
        if self.projected_frame.is_some() {
            return Err("PROJECTED_FRAME_MIXED: active Frame cannot mix legacy batches".into());
        }
        if id.is_empty() || id.len() > 128 {
            return Err(invalid("id1..128B required"));
        }
        if self.projected_geometry.get(&id).is_some_and(|old| old.same(&batch)) {
            return Ok(());
        }
        if !self.projected_geometry.contains_key(&id) && self.projected_geometry.len() >= MAX_PROJECTED_BATCHES {
            return Err("PROJECTED_LIMIT: at most256 batches".into());
        }
        let (mut vertices, mut indices) = (batch.vertices.len() / 40, batch.indices.len() / 4);
        for (key, b) in &self.projected_geometry {
            if key != &id {
                vertices += b.vertices.len() / 40;
                indices += b.indices.len() / 4;
            }
        }
        if vertices > 1_048_576 || indices > 6_291_456 {
            return Err("PROJECTED_LIMIT: world geometry budget exceeded".into());
        }
        batch.revision = self.projected_revision.checked_add(1).ok_or("PROJECTED_REVISION_LIMIT")?;
        self.projected_revision = batch.revision;
        self.projected_geometry.insert(id, batch);
        Ok(())
    }
    pub(crate) fn remove_projected(&mut self, id: &str) -> Result<(), String> {
        if self.projected_frame.is_some() {
            return Err("PROJECTED_FRAME_MIXED: active Frame cannot mix legacy batches".into());
        }
        self.projected_geometry.remove(id).map(|_| ()).ok_or_else(|| format!("PROJECTED_MISSING: {id}"))
    }
    /// The viewport in the game's pixels (display.pixels).
    pub(crate) fn projected_design_view(&self) -> DesignView {
        design_view(self.projected_viewport.width, self.projected_viewport.height, self.projected_design)
    }
    pub(crate) fn set_projected_viewport(&mut self, width: u32, height: u32) -> Result<(), String> {
        if width == 0 || height == 0 || width > 32768 || height > 32768 {
            return Err("PROJECTED_VIEWPORT_INVALID: pixel dimensions1..32768 required".into());
        }
        let old = &self.projected_viewport;
        if old.width == width && old.height == height {
            return Ok(());
        }
        self.projected_viewport = ProjectedViewport {
            width,
            height,
            aspect: width as f64 / height as f64,
            revision: old.revision.checked_add(1).ok_or("PROJECTED_REVISION_LIMIT")?,
        };
        Ok(())
    }
}
