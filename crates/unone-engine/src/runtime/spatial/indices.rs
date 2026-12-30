//! The bodies the game keeps, by index: each a version of its own.
use std::{cell::OnceCell, collections::BTreeMap};

use serde_json::json;
use sha2::{Digest, Sha256};

use super::refusal::Refusal;
use crate::spatial::{SpatialBatch, SpatialBody, SpatialQuery};

pub(super) const MAX_INDICES: usize = 8;
pub(super) const MAX_BODIES: usize = 131_072;

#[derive(Clone)]
pub(super) struct Index {
    version: u32,
    bodies: Vec<SpatialBody>,
    /// Content digest for world snapshots, computed once per version.
    digest: OnceCell<String>,
}

impl Index {
    fn new(version: u32, bodies: Vec<SpatialBody>) -> Self {
        Self { version, bodies, digest: OnceCell::new() }
    }

    fn digest(&self) -> &str {
        self.digest.get_or_init(|| crate::spatial::bodies_digest(&self.bodies))
    }

    /// `queries` against the bodies as they are now; later versions do not change it.
    pub(super) fn freeze(&self, queries: Vec<SpatialQuery>) -> SpatialBatch {
        SpatialBatch { version: self.version, bodies: self.bodies.clone(), queries }
    }

    /// Digest of a batch frozen from this index: content digest, version, queries.
    pub(super) fn batch_digest(&self, batch: &SpatialBatch) -> String {
        let mut hasher = Sha256::new();
        hasher.update(self.digest().as_bytes());
        hasher.update(batch.version.to_le_bytes());
        hasher.update(serde_json::to_vec(&batch.queries).expect("queries serialize"));
        format!("{:x}", hasher.finalize())
    }
}

#[derive(Clone, Default)]
pub(super) struct Indices {
    live: BTreeMap<u64, Index>,
}

impl Indices {
    pub(super) fn get(&self, id: u64) -> Result<&Index, Refusal> {
        self.live.get(&id).ok_or(Refusal::IndexUnknown)
    }

    pub(super) fn len(&self) -> usize {
        self.live.len()
    }

    pub(super) fn body_count(&self) -> usize {
        self.live.values().map(|index| index.bodies.len()).sum()
    }

    /// Adds an index of `bodies` when it fits, under the id that `allocate` then gives.
    pub(super) fn add(&mut self, bodies: Vec<SpatialBody>, allocate: impl FnOnce() -> Result<u64, Refusal>) -> Result<u64, Refusal> {
        if self.live.len() >= MAX_INDICES || self.body_count() + bodies.len() > MAX_BODIES {
            return Err(Refusal::IndexLimit);
        }
        let id = allocate()?;
        self.live.insert(id, Index::new(1, bodies));
        Ok(id)
    }

    /// Gives `id` new bodies, and with them its next version.
    pub(super) fn replace(&mut self, id: u64, bodies: Vec<SpatialBody>) -> Result<u32, Refusal> {
        let index = self.get(id)?;
        if self.body_count() - index.bodies.len() + bodies.len() > MAX_BODIES {
            return Err(Refusal::IndexLimit);
        }
        let version = index.version.checked_add(1).ok_or(Refusal::VersionExhausted)?;
        self.live.insert(id, Index::new(version, bodies));
        Ok(version)
    }

    pub(super) fn remove(&mut self, id: u64) -> Result<(), Refusal> {
        self.live.remove(&id).map(drop).ok_or(Refusal::IndexUnknown)
    }

    /// Content digests keep deterministic coverage of every body without
    /// serializing up to 65,536 of them on each observe.
    pub(super) fn snapshot(&self) -> Vec<serde_json::Value> {
        let describe = |(id, index): (&u64, &Index)| {
            json!({
                "id": id, "version": index.version, "body_count": index.bodies.len(),
                "bodies_sha256": index.digest(),
            })
        };
        self.live.iter().map(describe).collect()
    }

    #[cfg(test)]
    pub(super) fn set_version(&mut self, id: u64, version: u32) {
        self.live.get_mut(&id).unwrap().version = version;
    }
}
