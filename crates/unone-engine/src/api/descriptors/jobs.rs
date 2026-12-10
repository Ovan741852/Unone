//! The `api.jobs` descriptors. Their bindings are in
//! runtime/bindings/jobs.rs.

use super::{descriptor, parameter};
use crate::api::ApiDescriptor;

pub(super) fn descriptors() -> Vec<ApiDescriptor> {
    let mut result = Vec::new();
    for (name, purpose, parameters, returns, example) in [
        (
            "jobs.register",
            "Register a game-owned isolated Luau function source during start/onReload.",
            vec![
                parameter(
                    "id",
                    "string",
                    "1..64 ASCII alphanumeric/underscore/hyphen bytes",
                ),
                parameter(
                    "source",
                    "string",
                    "1..16384 bytes; return function(input: buffer): buffer; fresh sandbox VM per execution",
                ),
            ],
            "nil",
            "api.jobs.register('copy', 'return function(input) return input end')",
        ),
        (
            "jobs.submit",
            "Copy one batch input and stage work for next-tick delivery.",
            vec![
                parameter("operation", "string", "Previously registered operation ID"),
                parameter(
                    "input",
                    "buffer",
                    "At most 262144 bytes; caller retains its buffer",
                ),
            ],
            "string job handle",
            "job = api.jobs.submit('copy', input)",
        ),
        (
            "jobs.schedule",
            "Schedule isolated computation with fresh-input and result callbacks in the gameplay VM.",
            vec![
                parameter(
                    "operation",
                    "string",
                    "Operation from project.job_scripts (recommended) or jobs.register",
                ),
                parameter(
                    "options",
                    "table",
                    "every_ticks: integer 1..1000000000; optional times: integer 1..1000000000",
                ),
                parameter(
                    "prepare",
                    "function",
                    "prepare(api, occurrence) returns fresh buffer before update",
                ),
                parameter(
                    "apply",
                    "function",
                    "apply(api, output, occurrence) runs no earlier than the next tick",
                ),
            ],
            "string schedule handle",
            "schedule = api.jobs.schedule('search', {every_ticks=6}, prepareInput, applyTargets)",
        ),
        (
            "jobs.take",
            "Consume one result during a later update, after the job barrier.",
            vec![parameter(
                "handle",
                "string",
                "One-shot handle from jobs.submit",
            )],
            "buffer",
            "local output = api.jobs.take(job) -- next update, never the submission update",
        ),
        (
            "jobs.cancel",
            "Invalidate a not-yet-consumed job and discard its eventual result.",
            vec![parameter(
                "handle",
                "string",
                "Live job handle; late background result is ignored",
            )],
            "nil",
            "api.jobs.cancel(job)",
        ),
        (
            "jobs.reset",
            "Invalidate all job handles for a gameplay reset; keep registered operations.",
            vec![],
            "nil",
            "api.jobs.reset() -- alongside the game's own round reset",
        ),
    ] {
        result.push(descriptor(name,"jobs",purpose,"Independent coarse buffer batches; game rules remain in Luau.",
            "Not shared mutable world or arbitrary WASM modules. Prepare/apply closures stay in the gameplay VM.",parameters,returns,
            vec!["Updates bounded job state; job source/input/delivered output hashes participate in replay snapshots."],
            "Enable systems.jobs. Submit only during update; dispatch after success; join before next update. Native chooses up to two threads; the Web player supports inline or a bounded Worker pool with identical next-tick visibility. Budget/cancellation is cooperative at VM safe points.",
            vec!["Disabled/missing capability, unknown operation, invalid or stale handle, early take, input/output/queue/memory/budget limits fail explicitly.", "UI_PURE_VIEW inside renderItem"],example,
            vec!["jobs.register","jobs.submit","jobs.schedule","jobs.take","jobs.cancel","jobs.reset"]));
    }
    result
}
