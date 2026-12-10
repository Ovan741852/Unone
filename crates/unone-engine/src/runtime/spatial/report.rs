//! What the host and tools read: the profile, the snapshot and the info.
use super::*;

impl SpatialJobs {
    /// Detached, bounded diagnostics. Reading never consumes tickets or changes
    /// execution policy. Timings are intentionally excluded from `snapshot`.
    pub fn profile(&self) -> serde_json::Value {
        let backend = match &self.backend {
            Backend::Local(executor) => executor.borrow().name().to_string(),
            Backend::External(name) => name.clone(),
        };
        serde_json::json!({
            "api_version": 1, "backend": backend, "clock": "host_monotonic",
            "scope": "Successful submissions and completed batches since backend selection or successful reload; invalid API attempts excluded. Manager timings exclude Luau conversion. Executor phases are host wall time, may overlap, and are not GPU kernel time. Pair tests are an upper bound, not measured visits. input_body_bytes is equivalent USB1 payload size, not allocation traffic.",
            "limits": { "retained_completed_batches": 1, "counter_max": MAX_SAFE_INTEGER },
            "totals": self.profile.totals, "last": self.profile.last,
            "bindings": self.profile.bindings,
        })
    }

    pub(super) fn body_count(&self) -> usize {
        self.indices.values().map(|index| index.bodies.len()).sum()
    }

    /// Canonical inputs describe future observable work without exposing host
    /// scheduling, backend identity, or the timing of an early completion.
    pub fn snapshot(&self) -> Option<serde_json::Value> {
        if !self.used {
            return None;
        }
        Some(serde_json::json!({
            "sequence": self.sequence.get(),
            // Content digests keep deterministic coverage of every body and
            // query without serializing up to 65,536 bodies on each observe.
            "indices": self.indices.iter().map(|(id, index)| serde_json::json!({
                "id": id, "version": index.version, "body_count": index.bodies.len(),
                "bodies_sha256": index.digest(),
            })).collect::<Vec<_>>(),
            "tickets": self.tickets.iter().map(|(id, entry)| serde_json::json!({
                "id": id, "submit_tick": entry.submitted, "delivered": entry.delivered,
                "version": entry.batch.version, "body_count": entry.batch.bodies.len(),
                "query_count": entry.batch.queries.len(), "batch_sha256": entry.batch_digest,
            })).collect::<Vec<_>>(),
        }))
    }

    pub fn info(&self) -> serde_json::Value {
        let (backend, external) = match &self.backend {
            Backend::Local(executor) => (executor.borrow().name().to_string(), false),
            Backend::External(name) => (name.clone(), true),
        };
        serde_json::json!({
            "api_version": 1,
            "backend": backend,
            "external": external,
            "delivery": "next_tick",
            "packed_format": "USB1",
            "operations": ["nearest", "overlap_sphere", "sweep_sphere"],
            "indices": self.indices.len(),
            "bodies": self.body_count(),
            "tickets": self.tickets.len(),
            "pending": self.tickets.values().filter(|entry| entry.result.is_none()).count(),
            "fault": self.fault,
            "limits": {
                "indices": MAX_INDICES,
                "bodies": MAX_BODIES,
                "bodies_per_index": crate::spatial::MAX_BODIES,
                "queries_per_batch": crate::spatial::MAX_QUERIES,
                "hits_per_query": crate::spatial::MAX_HITS,
                "coordinate_abs": crate::spatial::MAX_COORDINATE,
                "submissions_per_tick": MAX_TICK_SUBMISSIONS,
                "tickets": MAX_TICKETS,
                "safe_integer": MAX_SAFE_INTEGER,
            },
        })
    }
}
