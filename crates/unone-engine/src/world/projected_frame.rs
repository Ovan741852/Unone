//! The projected frame a game publishes whole.

use super::World;
use crate::ProjectedFrame;

impl World {
    pub(crate) fn set_projected_frame(&mut self, mut frame: ProjectedFrame) -> Result<(), String> {
        if !self.projected_geometry.is_empty() {
            return Err("PROJECTED_FRAME_MIXED: remove legacy batches before setFrame".into());
        }
        if self.projected_frame.as_ref().is_some_and(|old| old.same(&frame)) {
            return Ok(());
        }
        let revision = self.projected_revision.checked_add(1).ok_or("PROJECTED_REVISION_LIMIT")?;
        frame.revision = revision;
        self.projected_revision = revision;
        self.projected_frame = Some(frame);
        Ok(())
    }
}
