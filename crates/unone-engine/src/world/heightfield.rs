//! Heightfields in the world, and the budget of all.

use std::collections::BTreeMap;

use crate::heightfield::{
    Heightfield, HeightfieldDefinition, HeightfieldPatch, MAX_HEIGHTFIELDS, MAX_WORLD_HEIGHTFIELD_SAMPLES, validate_id,
};

#[derive(Debug, Clone, Default)]
pub(crate) struct Heightfields {
    fields: BTreeMap<String, Heightfield>,
    /// Rises for the runtime's life, through removals and scene changes.
    revision: u64,
}

impl Heightfields {
    pub(super) fn all(&self) -> &BTreeMap<String, Heightfield> {
        &self.fields
    }

    pub(super) fn clear(&mut self) {
        self.fields.clear();
    }

    pub(crate) fn set(&mut self, id: String, definition: HeightfieldDefinition) -> Result<(), String> {
        validate_id(&id)?;
        let mut next = Heightfield::new(definition)?;
        if let Some(previous) = self.fields.get(&id) {
            if previous.definition == next.definition {
                return Ok(());
            }
        } else if self.fields.len() >= MAX_HEIGHTFIELDS {
            return Err("HEIGHTFIELD_LIMIT: at most 16 fields per world".into());
        }
        let other_samples: usize =
            self.fields.iter().filter(|(key, _)| **key != id).map(|(_, field)| field.definition.sample_count()).sum();
        if other_samples + next.definition.sample_count() > MAX_WORLD_HEIGHTFIELD_SAMPLES {
            return Err("HEIGHTFIELD_LIMIT: at most 1048576 samples per world".into());
        }
        next.revision = self.revision.checked_add(1).ok_or("HEIGHTFIELD_REVISION_LIMIT")?;
        self.revision = next.revision;
        self.fields.insert(id, next);
        Ok(())
    }

    pub(crate) fn update(&mut self, id: &str, patch: HeightfieldPatch) -> Result<(), String> {
        let mut next = self.fields.get(id).ok_or_else(|| format!("HEIGHTFIELD_MISSING: {id}"))?.clone();
        let previous_revision = next.revision;
        next.update(patch)?;
        if next.revision == previous_revision {
            return Ok(());
        }
        next.revision = self.revision.checked_add(1).ok_or("HEIGHTFIELD_REVISION_LIMIT")?;
        self.revision = next.revision;
        self.fields.insert(id.to_owned(), next);
        Ok(())
    }

    pub(crate) fn remove(&mut self, id: &str) -> Result<(), String> {
        self.fields.remove(id).map(|_| ()).ok_or_else(|| format!("HEIGHTFIELD_MISSING: {id}"))
    }
}
