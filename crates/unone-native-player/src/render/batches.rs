//! Instance batches: each drawn mesh's instance records for the frame, in
//! triple-buffered GPU rings, and the level-of-detail split behind them.
use std::collections::BTreeMap;

use super::{Gpu, Stats, stats::Phase};

/// Bytes of one instance record: position, rotation quaternion and scale,
/// ten little-endian f32s.
pub(super) const RECORD_BYTES: usize = 40;

/// One mesh's instance records.
pub(super) struct Batch {
    buffers: [wgpu::Buffer; 3],
    slot: usize,
    last_zero: Vec<u8>,
    capacity: usize,
    pub(super) count: u32,
    pub(super) asset: String,
    revision: u64,
    pub(super) lod: usize,
    /// The scene material this batch's entities name, if any.
    pub(super) material: Option<String>,
}

impl Batch {
    /// The ring buffer holding this frame's records.
    pub(super) fn instances(&self) -> &wgpu::Buffer {
        &self.buffers[self.slot]
    }
}

/// Batches by key, drawn in key order: "batch:{instances}:lod:{level}",
/// "entities:{asset}[\u{1}{material}]" and "heightfield:{id}".
#[derive(Default)]
pub(super) struct Batches(BTreeMap<String, Batch>);

impl Batches {
    /// Write `bytes` as batch `key`'s records of mesh `asset`. Revision 0
    /// compares the bytes with the last upload; any other revision uploads
    /// only when it differs from the last.
    pub(super) fn upload(&mut self, gpu: &Gpu, key: &str, asset: &str, bytes: &[u8], revision: u64, stats: &mut Stats) -> &mut Batch {
        let started = std::time::Instant::now();
        let create = |capacity: usize| {
            std::array::from_fn(|_| {
                gpu.device().create_buffer(&wgpu::BufferDescriptor {
                    label: Some("native-instance-ring"),
                    size: capacity as u64,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                })
            })
        };
        let b = self.0.entry(key.into()).or_insert_with(|| Batch {
            buffers: create(bytes.len().max(RECORD_BYTES)),
            slot: 0,
            last_zero: Vec::new(),
            capacity: bytes.len().max(RECORD_BYTES),
            count: 0,
            asset: asset.into(),
            revision: 0,
            lod: 0,
            material: None,
        });
        if b.capacity < bytes.len() {
            b.capacity = bytes.len().next_power_of_two();
            b.buffers = create(b.capacity);
            b.revision = 0;
            b.last_zero.clear();
        }
        if (revision == 0 && b.last_zero != bytes) || (revision != 0 && b.revision != revision) {
            b.slot = (b.slot + 1) % 3;
            if !bytes.is_empty() {
                gpu.queue().write_buffer(&b.buffers[b.slot], 0, bytes);
                stats.upload(bytes.len() as u64);
            }
            if revision == 0 {
                b.last_zero.clear();
                b.last_zero.extend_from_slice(bytes);
            }
            b.revision = revision;
        }
        b.count = (bytes.len() / RECORD_BYTES) as u32;
        b.asset = asset.into();
        stats.ran_again(Phase::InstanceUpload, started);
        b
    }

    /// Draw nothing until this frame's records are uploaded.
    pub(super) fn zero_counts(&mut self) {
        for b in self.0.values_mut() {
            b.count = 0;
        }
    }

    /// Drop the batches this frame left empty.
    pub(super) fn drop_empty(&mut self) {
        self.0.retain(|_, b| b.count > 0);
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = &Batch> {
        self.0.values()
    }
}

/// An instance batch's frustum-visible records split by level of detail,
/// kept until its revision, its mesh or the view changes.
pub(super) struct LodCache {
    revision: u64,
    asset: String,
    view: Option<crate::lod::View>,
    /// Records by level, nearest first.
    parts: Vec<Vec<u8>>,
    /// Bumped by each split: the revision its batches upload with.
    generation: u64,
}

impl LodCache {
    pub(super) fn new() -> Self {
        Self { revision: 0, asset: String::new(), view: None, parts: Vec::new(), generation: 1 }
    }

    /// Records by level, nearest first.
    pub(super) fn levels(&self) -> impl Iterator<Item = &Vec<u8>> {
        self.parts.iter()
    }

    pub(super) fn generation(&self) -> u64 {
        self.generation
    }

    pub(super) fn stale(&self, revision: u64, asset: &str, view: crate::lod::View) -> bool {
        self.revision != revision || self.view != Some(view) || self.asset != asset
    }

    /// Split `records` of mesh `asset` (bounding `radius`) by the level each
    /// is at from the view, dropping those outside it. `distances` are where
    /// each lower level starts.
    pub(super) fn split(&mut self, revision: u64, asset: &str, records: &[u8], view: crate::lod::View, radius: f32, distances: &[f32]) {
        self.parts.resize_with(distances.len() + 1, Vec::new);
        for p in &mut self.parts {
            p.clear();
        }
        for record in records.chunks_exact(RECORD_BYTES) {
            let read =
                |n: usize| f32::from_le_bytes(record[n * 4..n * 4 + 4].try_into().unwrap());
            let position = std::array::from_fn(read);
            let scale = read(7).max(read(8)).max(read(9));
            if !view.intersects(position, radius * scale) {
                continue;
            }
            let level = crate::lod::select(position, view.position, distances);
            self.parts[level].extend_from_slice(record);
        }
        self.revision = revision;
        self.asset = asset.to_owned();
        self.view = Some(view);
        self.generation += 1;
    }
}

/// A mesh entity's instance record: position, the quaternion of its XYZ
/// Euler rotation, and scale.
pub(super) fn entity_instance(t: &unone_engine::Transform3DData) -> [f32; 10] {
    let (sx, cx) = (t.rotation.x * 0.5).sin_cos();
    let (sy, cy) = (t.rotation.y * 0.5).sin_cos();
    let (sz, cz) = (t.rotation.z * 0.5).sin_cos();
    [
        t.position.x,
        t.position.y,
        t.position.z,
        sx * cy * cz + cx * sy * sz,
        cx * sy * cz - sx * cy * sz,
        cx * cy * sz + sx * sy * cz,
        cx * cy * cz - sx * sy * sz,
        t.scale.x,
        t.scale.y,
        t.scale.z,
    ]
    .map(|x| x as f32)
}
