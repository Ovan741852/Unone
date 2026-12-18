# AI workshop: what to strengthen next

This is a design assessment. Optional [Luau jobs](jobs.md) are now callable with a native thread pool and a Web inline backend; Web Worker/ECS APIs remain unimplemented.
The workshop should let AI discover capabilities, run controlled experiments,
inspect evidence and choose changes. Human tools should consume the same APIs.

For the Rust host/Luau VM boundary, execution modes, replay comparison rules
and metric availability semantics, use the [runtime execution contract](runtime-execution-contract.md).

Independent review did not approve a direct production implementation. See the
[findings and narrowed scope](reviews/2026-09-08-worker-ecs-blind-review.md) and
[executable contract model](../experiments/compute-contract/README.md). The model
is isolated from engine/runtime/API discovery and does not establish a speedup.

## Existing playtesting is useful

The developer API already supports input, pause/step, snapshots, screenshots,
journal and registered Luau test controls. Exported-payload parity and alternating
profile comparison runners already exist. These are sufficient for targeted
reproduction and regression, provided the game supplies meaningful scenarios
and assertions. They do not prove arbitrary gameplay is bug-free. Improve
reproducible scenario coverage and evidence correlation before inventing another
automatic tester. Current profiling additions correlate wake/tick/render spans
with actual VM allocation and incremental-GC measurements.

## Shipping reliability is broader than compressed scripts

A production Web or native export ships the entry script as Luau bytecode
(`content/script.luaubc`), compiled with the target player's exact settings
(optimization 2, type information only for native codegen). The payload declares
it as `script_bytecode` with that compiler identity and its length; the player
stages it beside the JSON and rejects a mismatched compiler or truncated file.
The entry's modules ship the same way in `content/script-modules.luaubc`,
declared as `script_module_bytecode` (see [script modules](script-modules.md#hosts)).
Development exports keep source for hot reload and script digests. Bytecode keeps
line information, so runtime errors name the same chunk and line as source.
Measured on Populous R18 (84 MB source, 62 MB bytecode): compiling took 1.5 s
natively at every load, and the JSON payload parse alone peaked at +206 MB.
Both files are stored zlib-compressed and core inflates them, so they download
compressed from any host (a host sends `.luaubc` as an unknown type, without
compression). Compression reduces transfer size, not script computation cost.

The important release guarantees are the selected production feature set,
absence of developer ABI/UI, hash-verified files, actual exported-host replay
parity, asset completeness, and measured cold download/startup on target devices.
Cache/version upgrades and interrupted loads deserve failure tests. Compression
does not substitute for any of these.

## Worker/job contract before parallel world mutation

Candidate work: one worker owning the whole simulation VM; independent asset
decode/preparation; batched path/neighbor computation; procedural geometry.
Moving simulation can free the main thread but does not eliminate simulation
cost. It adds scheduling/transport and may compete for limited mobile CPU time.
DOM input/UI and current audio/render integration need an explicit host boundary.
Do not promise an OffscreenCanvas backend without implementing and testing it.

A useful optional job abstraction should have operation/schema discovery,
bounded packed inputs/results, ownership rules, job ID, input revision, seed,
submit/apply tick, cancellation/invalidation, errors and capability discovery.
Gameplay results apply in a fixed order at a defined tick/barrier, never according
to completion speed. Reset invalidates outstanding work. Transfers, queue wait,
compute, validation, result application and deadline failures must be separately
measurable. Native may use a thread pool under the same contract. Unsupported
targets fail explicitly or use a declared equivalent synchronous backend.

Keep this aligned with the existing [WASM compute proposal](proposals/wasm-compute-v1.md),
which is still a proposal. Avoid two unrelated worker and WASM job APIs. Start
with one measured batch kernel and prove end-to-end gain against Luau.

## Optional ECS: useful only where data access dominates

The 10,000-unit example already stores game data in Luau arrays and publishes
packed instance batches. The renderer's instance count is not the core entity
count. Adding an ECS label does not automatically accelerate targeting, hashing,
GPU work or Lua arithmetic.

A reusable optional component store/query/batch-update primitive could help
games with many individually managed entities and repeated component iteration.
First measure lookup/iteration/bridge allocation cost. If justified, specify
component schemas, stable handles/generations, spawn/despawn, query ordering,
mutation barriers, save/replay and AI inspection together. Gameplay systems stay
in Luau. Compare the same workload and outputs against current arrays before
committing to migration. Do not require ECS for games that benefit from simpler
data ownership.
