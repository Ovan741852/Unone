//! Portable, bounded batches of sphere geometry and spatial queries.
//!
//! This module owns geometry only: callers supply positions and optional previous
//! positions. It never integrates motion or interprets category bits. The CPU
//! executor is the deterministic reference implementation and deliberately scans
//! all bodies per query in this first version (O(bodies * queries)). Hosts can
//! implement [`SpatialExecutor`] without changing the batch or result format.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

mod cpu;
mod packed;
mod validate;

pub use cpu::execute_cpu;
pub(crate) use packed::{bodies_digest, unpack_bodies_detailed};
pub use packed::{pack_bodies, unpack_bodies};
pub use validate::{validate_batch, validate_bodies, validate_result};
pub(crate) use validate::{validate_batch_detailed, validate_bodies_detailed, validate_result_detailed};

pub const MAX_BODIES: usize = 65_536;
pub const MAX_QUERIES: usize = 1_024;
pub const MAX_HITS: usize = 64;
pub const MAX_COORDINATE: f32 = 1_000_000.0;
pub const PACKED_BODY_BYTES: usize = 40;
const PACKED_HEADER_BYTES: usize = 8;
const PACKED_MAGIC: &[u8; 4] = b"USB1";
const PROFILE_INVALID: &str = "SPATIAL_PROFILE_INVALID: expected bounded finite host measurements and explicit GPU timing availability";

const fn default_category() -> u32 {
    1
}

const fn default_mask() -> u32 {
    u32::MAX
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SpatialBody {
    pub id: u32,
    pub position: [f32; 3],
    pub radius: f32,
    #[serde(default = "default_category")]
    pub category: u32,
    /// The start position of this batch's motion interval. If absent, the body
    /// is stationary for sweep queries. Other queries use `position` only.
    #[serde(default)]
    pub previous_position: Option<[f32; 3]>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SpatialQuery {
    /// Center distance, inclusive of max_distance. Returns at most one body;
    /// equal distances choose the smaller numeric ID. Body radius is ignored.
    Nearest {
        point: [f32; 3],
        max_distance: f32,
        #[serde(default = "default_mask")]
        mask: u32,
        #[serde(default)]
        exclude_id: Option<u32>,
    },
    /// Touching spheres overlap. Results are sorted by ID; exceeding MAX_HITS
    /// is an error for the entire batch, never a truncated result.
    OverlapSphere {
        center: [f32; 3],
        radius: f32,
        #[serde(default = "default_mask")]
        mask: u32,
        #[serde(default)]
        exclude_id: Option<u32>,
    },
    /// Linear relative motion over one normalized interval. Returns only the
    /// earliest contact, with smaller ID breaking equal-fraction ties.
    SweepSphere {
        from: [f32; 3],
        to: [f32; 3],
        radius: f32,
        #[serde(default = "default_mask")]
        mask: u32,
        #[serde(default)]
        exclude_id: Option<u32>,
    },
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SpatialHit {
    pub id: u32,
    /// Center distance for nearest/overlap; query travel distance for sweep.
    pub distance: f32,
    /// Zero for nearest/overlap; normalized time in [0, 1] for sweep.
    pub fraction: f32,
    /// Point on the body's surface toward the query sphere/point.
    pub point: [f32; 3],
    /// From the body toward the query. Coincident centers and initially
    /// overlapping sweeps use the stable normal [0, 0, 1].
    pub normal: [f32; 3],
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SpatialQueryResult {
    pub hits: Vec<SpatialHit>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SpatialBatch {
    /// Opaque caller version, echoed unchanged in the result.
    pub version: u32,
    pub bodies: Vec<SpatialBody>,
    pub queries: Vec<SpatialQuery>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SpatialBatchResult {
    pub version: u32,
    pub results: Vec<SpatialQueryResult>,
}

/// Optional diagnostics from one executor invocation. These host wall-clock
/// measurements are never part of the geometry result or canonical state.
/// `encode_submit` measures command encoding/submission, not GPU execution.
/// Durations may overlap and must not be added to infer a GPU kernel duration.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SpatialExecutionProfile {
    pub clock: String,
    pub total_ms: f64,
    pub phases_ms: SpatialExecutionPhases,
    pub gpu_kernel_unavailable_reason: Option<String>,
    pub upload_bytes: u64,
    pub readback_bytes: u64,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SpatialExecutionPhases {
    pub preparation: Option<f64>,
    pub queue_wait: Option<f64>,
    pub validation: Option<f64>,
    pub packing: Option<f64>,
    pub upload: Option<f64>,
    pub encode_submit: Option<f64>,
    pub readback_wait: Option<f64>,
    pub decode: Option<f64>,
    pub cpu_execute: Option<f64>,
    pub gpu_kernel: Option<f64>,
}

impl SpatialExecutionProfile {
    pub fn validate(&self) -> Result<(), String> {
        self.validate_detailed().map_err(|issue| issue.message)
    }

    pub(crate) fn validate_detailed(&self) -> Result<(), crate::diagnostics::InputDiagnostic> {
        use crate::diagnostics::InputDiagnostic;
        if self.clock != "host_monotonic" {
            return Err(InputDiagnostic::new(
                PROFILE_INVALID,
                "profile.clock",
                serde_json::json!(self.clock),
                serde_json::json!("host_monotonic"),
            ));
        }
        self.validate_durations()?;
        let p = &self.phases_ms;
        for (name, value) in [("upload_bytes", self.upload_bytes), ("readback_bytes", self.readback_bytes)] {
            if value > 1_073_741_824 {
                return Err(InputDiagnostic::new(
                    PROFILE_INVALID,
                    format!("profile.{name}"),
                    serde_json::json!(value),
                    serde_json::json!({"max":1_073_741_824u64}),
                ));
            }
        }
        if let Some(reason) = &self.gpu_kernel_unavailable_reason
            && (reason.is_empty() || reason.len() > 256)
        {
            return Err(InputDiagnostic::new(
                PROFILE_INVALID,
                "profile.gpu_kernel_unavailable_reason",
                serde_json::json!({"byte_length":reason.len()}),
                serde_json::json!({"min_bytes":1,"max_bytes":256}),
            ));
        }
        if p.gpu_kernel.is_some() == self.gpu_kernel_unavailable_reason.is_some() {
            return Err(InputDiagnostic::new(
                PROFILE_INVALID,
                "profile.gpu_kernel_unavailable_reason",
                serde_json::json!({"has_gpu_kernel":p.gpu_kernel.is_some(),"has_reason":self.gpu_kernel_unavailable_reason.is_some()}),
                serde_json::json!("exactly one of gpu_kernel measurement or unavailable reason"),
            ));
        }
        Ok(())
    }

    /// The total and every measured phase: finite and within 0..=3_600_000 ms.
    fn validate_durations(&self) -> Result<(), crate::diagnostics::InputDiagnostic> {
        use crate::diagnostics::InputDiagnostic;
        let duration = |value: f64| value.is_finite() && (0.0..=3_600_000.0).contains(&value);
        let fact = |value: f64| if value.is_finite() { serde_json::json!(value) } else { serde_json::json!(value.to_string()) };
        if !duration(self.total_ms) {
            return Err(InputDiagnostic::new(
                PROFILE_INVALID,
                "profile.total_ms",
                fact(self.total_ms),
                serde_json::json!({"finite":true,"min":0,"max":3_600_000}),
            ));
        }
        let p = &self.phases_ms;
        for (name, value) in [
            ("preparation", p.preparation),
            ("queue_wait", p.queue_wait),
            ("validation", p.validation),
            ("packing", p.packing),
            ("upload", p.upload),
            ("encode_submit", p.encode_submit),
            ("readback_wait", p.readback_wait),
            ("decode", p.decode),
            ("cpu_execute", p.cpu_execute),
            ("gpu_kernel", p.gpu_kernel),
        ] {
            if let Some(value) = value
                && !duration(value)
            {
                return Err(InputDiagnostic::new(
                    PROFILE_INVALID,
                    format!("profile.phases_ms.{name}"),
                    fact(value),
                    serde_json::json!({"finite":true,"min":0,"max":3_600_000}),
                ));
            }
        }
        Ok(())
    }
}

pub trait SpatialExecutor {
    fn name(&self) -> &str;
    fn execute(&mut self, batch: &SpatialBatch) -> Result<SpatialBatchResult, String>;
    /// Consume only optional diagnostics for the last invocation. Existing
    /// embedders need not implement profiling to retain the geometry contract.
    fn take_profile(&mut self) -> Option<SpatialExecutionProfile> {
        None
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct CpuSpatialExecutor;

impl SpatialExecutor for CpuSpatialExecutor {
    fn name(&self) -> &str {
        "cpu"
    }

    fn execute(&mut self, batch: &SpatialBatch) -> Result<SpatialBatchResult, String> {
        execute_cpu(batch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_digest_matches_the_packed_usb1_encoding() {
        use sha2::{Digest, Sha256};
        let bodies = vec![
            SpatialBody { id: 3, category: 2, position: [1.0, -2.0, 0.5], radius: 0.25, previous_position: None },
            SpatialBody { id: 9, category: 1, position: [4.0, 0.0, 0.0], radius: 1.0, previous_position: Some([3.0, 0.0, 0.0]) },
        ];
        let packed = pack_bodies(&bodies).unwrap();
        assert_eq!(bodies_digest(&bodies), format!("{:x}", Sha256::digest(&packed)));
        let mut moved = bodies.clone();
        moved[1].position[0] = 4.5;
        assert_ne!(bodies_digest(&bodies), bodies_digest(&moved));
    }
}
