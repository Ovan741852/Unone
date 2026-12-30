//! Heightfields in the world, and the budget of all.

use super::World;
use crate::heightfield::{
    Heightfield, HeightfieldDefinition, HeightfieldPatch, MAX_HEIGHTFIELDS, MAX_WORLD_HEIGHTFIELD_SAMPLES, validate_id,
};

impl World {
    pub(crate) fn set_heightfield(&mut self, id: String, definition: HeightfieldDefinition) -> Result<(), String> {
        validate_id(&id)?;
        let mut next = Heightfield::new(definition)?;
        if let Some(previous) = self.heightfields.get(&id) {
            if previous.definition == next.definition {
                return Ok(());
            }
        } else if self.heightfields.len() >= MAX_HEIGHTFIELDS {
            return Err("HEIGHTFIELD_LIMIT: at most 16 fields per world".into());
        }
        let other_samples: usize =
            self.heightfields.iter().filter(|(key, _)| **key != id).map(|(_, field)| field.definition.sample_count()).sum();
        if other_samples + next.definition.sample_count() > MAX_WORLD_HEIGHTFIELD_SAMPLES {
            return Err("HEIGHTFIELD_LIMIT: at most 1048576 samples per world".into());
        }
        next.revision = self.heightfield_revision.checked_add(1).ok_or("HEIGHTFIELD_REVISION_LIMIT")?;
        self.heightfield_revision = next.revision;
        self.heightfields.insert(id, next);
        Ok(())
    }

    pub(crate) fn update_heightfield(&mut self, id: &str, patch: HeightfieldPatch) -> Result<(), String> {
        let mut next = self.heightfields.get(id).ok_or_else(|| format!("HEIGHTFIELD_MISSING: {id}"))?.clone();
        let previous_revision = next.revision;
        next.update(patch)?;
        if next.revision == previous_revision {
            return Ok(());
        }
        next.revision = self.heightfield_revision.checked_add(1).ok_or("HEIGHTFIELD_REVISION_LIMIT")?;
        self.heightfield_revision = next.revision;
        self.heightfields.insert(id.to_owned(), next);
        Ok(())
    }

    pub(crate) fn remove_heightfield(&mut self, id: &str) -> Result<(), String> {
        self.heightfields.remove(id).map(|_| ()).ok_or_else(|| format!("HEIGHTFIELD_MISSING: {id}"))
    }
}
