//! The `api.spatial` descriptors. Their bindings are in
//! runtime/bindings/spatial.rs.

use super::{descriptor, parameter};
use crate::api::ApiDescriptor;

pub(super) fn descriptors() -> Vec<ApiDescriptor> {
    [
        ("pack", "Encode generic sphere records into a validated USB1 Luau buffer.", vec![parameter("bodies", "SpatialBody[]", "Unique numeric IDs, xyz f32 positions, radius, opaque category bits and optional previous_position")], "buffer", "local packed = api.spatial.pack({{id=1,position={0,0,0},radius=1}})"),
        ("create", "Create a generic spatial batch independent of scene entities.", vec![parameter("bodies", "SpatialBody[] | buffer", "Table convenience form or USB1 packed buffer; at most 65536 records")], "number", "local index = api.spatial.create({{id=1,position={0,0,0},radius=1}})"),
        ("update", "Atomically replace a spatial batch and advance its snapshot version.", vec![parameter("index", "number", "Live index handle"), parameter("bodies", "SpatialBody[] | buffer", "Validated replacement records")], "number: version", "local version = api.spatial.update(index, packed)"),
        ("destroy", "Release a spatial index; already submitted queries retain their frozen snapshot.", vec![parameter("index", "number", "Live index handle")], "nil", "api.spatial.destroy(index)"),
        ("submit", "Submit batched nearest, sphere overlap or continuous moving-sphere sweep queries.", vec![parameter("index", "number", "Live index handle"), parameter("queries", "SpatialQuery[]", "0..1024 queries; mask and exclude_id are generic geometric filters. Annotate a stored query as SpatialNearestQuery, SpatialOverlapQuery or SpatialSweepQuery before table.insert to preserve its literal kind")], "number: ticket", "local query: SpatialNearestQuery = {kind=\"nearest\",point={0,0,0},max_distance=10}; local queries: {SpatialQuery} = {}; table.insert(queries, query); ticket = api.spatial.submit(index, queries)"),
        ("take", "Consume a completed batch at a fixed later simulation tick.", vec![parameter("ticket", "number", "Unconsumed ticket from an earlier successful update")], "SpatialBatchResult", "local result = api.spatial.take(ticket)"),
        ("cancel", "Cancel a batch ticket and ignore its late host completion.", vec![parameter("ticket", "number", "Live ticket")], "nil", "api.spatial.cancel(ticket)"),
        ("info", "Report the selected spatial executor, typed capacities and current usage.", vec![], "SpatialInfo", "local info: SpatialInfo = api.spatial.info(); local capacity: number = info.limits.queries_per_batch; api.observation.set(\"spatial_info\", info)"),
        ("lastDiagnostic", "Read the latest structured spatial error with field path, actual/expected values, machine-readable code/recovery.retry and human-readable recovery.action guidance (結構化診斷、錯誤修復).", vec![], "EngineDiagnostic?", "local ok = pcall(function() api.spatial.take(ticket) end); if not ok then local diagnostic = api.spatial.lastDiagnostic(); if diagnostic then api.observation.set(\"spatial_error\", diagnostic) end end"),
        ("profile", "Locate spatial batch cost with measured CPU/GPU host-wall phase timings, work counts and transfer bytes (效能定位、批次查詢耗時).", vec![], "SpatialProfile", "local profile = api.spatial.profile(); api.observation.set(\"spatial_batches\", profile.totals.completed_batches) -- timings are wall-clock: publishing the whole profile makes observation digests nondeterministic"),
    ].into_iter().map(|(name, purpose, parameters, returns, example)| descriptor(
        &format!("spatial.{name}"), "spatial", purpose,
        "Reusable batch collision and spatial queries (空間查詢、批次碰撞查詢) on CPU or host-owned GPU compute; gameplay policy remains in Luau. Read docs/spatial-batches.md and examples/spatial-diagnostics/README.md (bundled in the portable SDK) for the complete query, result, diagnostic, lifecycle, limits and host contracts; game api typings provides canonical SpatialBody, SpatialQuery, SpatialBatchResult, SpatialInfo and EngineDiagnostic types.",
        "No AI, movement integration, damage, scene mutation or renderer replacement. V1 uses bounded complete scans, not an accelerated grid.",
        parameters, returns, if name == "profile" || name == "info" || name == "lastDiagnostic" { vec!["Read-only detached diagnostics; no handle, ticket, geometry or execution-policy mutation. Successful calls and diagnostic reads retain the latest failure; successful reload resets it"] } else { vec!["Updates bounded spatial handles and frozen batch snapshots; rejection records a structured diagnostic without changing the original thrown error text"] },
        "Submit/take/cancel only in update; results become visible starting the next tick. Equal-distance/time ties use ascending numeric ID. Overlap returns at most 64 contacts and explicitly errors on overflow. GPU f32 results have a documented tolerance; no bitwise cross-device promise.",
        [vec!["Invalid/non-finite records, duplicate IDs, stale handles, early take, pending host completion, capacity and contact overflow fail explicitly."],
            if matches!(name, "pack" | "info" | "lastDiagnostic" | "profile") { vec![] } else { vec!["UI_PURE_VIEW inside renderItem"] }].concat(), example,
        vec!["spatial.create", "spatial.pack", "spatial.submit", "spatial.take", "spatial.info", "spatial.lastDiagnostic", "spatial.profile"]
    )).collect()
}
