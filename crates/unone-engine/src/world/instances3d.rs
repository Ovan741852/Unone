//! Batches of packed instances, and the budget of all.

use std::collections::BTreeMap;

use crate::instances3d::InstanceBatch3D;

const MAX_WORLD_INSTANCES: usize = 262_144;
const MAX_BATCHES: usize = 256;

#[derive(Debug, Clone, Default)]
pub(crate) struct InstanceBatches(BTreeMap<String, InstanceBatch3D>);

impl InstanceBatches {
    /// Adds or replaces a batch; the same asset and bytes keep its revision.
    pub(crate) fn set(&mut self, id: String, asset: String, bytes: Vec<u8>) -> Result<(), String> {
        if self.0.get(&id).is_some_and(|batch| batch.same_payload(&asset, &bytes)) {
            return Ok(());
        }
        let batch = InstanceBatch3D::from_vec(asset, bytes)?;
        let others: usize = self.0.iter().filter(|(key, _)| **key != id).map(|(_, other)| other.count).sum();
        if others + batch.count > MAX_WORLD_INSTANCES || (!self.0.contains_key(&id) && self.0.len() >= MAX_BATCHES) {
            return Err("INSTANCE_LIMIT: 262144 instances / 256 batches per world".into());
        }
        self.0.insert(id, batch);
        Ok(())
    }

    pub(crate) fn remove(&mut self, id: &str) -> Result<(), String> {
        self.0.remove(id).map(|_| ()).ok_or_else(|| format!("INSTANCE_MISSING: {id}"))
    }

    pub(super) fn clear(&mut self) {
        self.0.clear();
    }

    pub(super) fn all(&self) -> &BTreeMap<String, InstanceBatch3D> {
        &self.0
    }
}
