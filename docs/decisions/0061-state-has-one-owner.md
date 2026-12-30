# 0061: Each piece of state has one owner, and a test keeps it so

Status: implemented. The rules are in [code-structure.md](../code-structure.md); `scripts/code-structure.test.mjs`
keeps what can be measured.

Modules had been put in layers (0058) and the Web player and renderer into parts (0059, 0060), but inside the
core, the native player and the tools the old shape was still there. `World` had 1,481 lines and thirty-four open
fields: every kind of thing in it was a map, a revision and a budget side by side, and whoever changed one had to
remember the others. `EngineRuntime` had 1,982 lines, and what a reload, a failed reload and a rollback do with each
piece of state was spread over three files. Forty-two types changed themselves and still let other files write their
fields. Nothing stopped the next change from adding to it.

## What changed

- **`World` is a root.** Meshes, instances, heightfields, data textures, materials, projection, physics, effects,
  tweens, UI images, camera and clock are parts with private fields under `world/`. `World` has a method only where a
  rule spans parts.
- **`EngineRuntime` is a root.** The state shared with the API is in `runtime/cells.rs`, the virtual machine and every
  call into it in `script.rs`, one frame as a transaction in `frame.rs`, what is measured in `measurements.rs`. Hosts
  ask through a handle for their purpose (`runtime.spatial()`, `jobs()`, `data_assets()`, `host_time()`,
  `replay_adapter()`), which borrows the runtime for one call. Checking, testing and running a project are functions.
- **Spatial batches** are tickets, indices, a turn, a profile and diagnostics, with one table of refusals.
- **The native player's `App`** holds the game, the controls, the pace, telemetry and captures; the renderer's GPU
  objects and counters, and the UI's fonts, pictures and rasterizer, are closed types.
- **Effects** are compiled in steps (clock, parameters, life, parts, branches), and the rows a host draws from have an
  owner of their own.
- Long functions and files in the tools and on the Web side were cut by what they own.

Nothing a game, a host or a player can see changed. In Rust these host calls have new names:

| Before | Now |
| --- | --- |
| `runtime.drain_spatial_tasks()`, `complete_spatial_task(..)`, `spatial_report()`, … | `runtime.spatial().drain_tasks()`, `.complete(..)`, `.report()`, … |
| `runtime.jobs_host_request(..)`, `jobs_binary_request(..)`, `jobs_report()` | `runtime.jobs().request(..)`, `.binary_request(..)`, `.report()` |
| `EngineRuntime::execute_job_host(..)`, `execute_job_binary(..)` | `JobsHost::execute(..)`, `JobsHost::execute_binary(..)` |
| `runtime.set_data_asset_reader(..)`, `data_asset_request_plan()`, … | `runtime.data_assets().set_reader(..)`, `.request_plan()`, … |
| `runtime.host_time_report()`, `host_time_tape()`, … | `runtime.host_time().report()`, `.tape()`, … |
| `runtime.replay_adapter_call(..)` | `runtime.replay_adapter().call(..)` |
| `EngineRuntime::load_ui_preview(..)` | `load_ui_preview(..)` |
| `EngineRuntime::load_source_with_systems(..)`, `load_source_with_options(..)` | `EngineRuntime::load_source_project(..)`, which they called, with the systems in its `config`; nothing used them |

## What was decided on the way

- **A frame stays one transaction.** Its stages share an undo point, so they are one function that names them in order,
  not objects that call each other.
- **Reload and rollback answer for every piece of state by name.** Both take `ApiState` apart field by field, so a new
  field does not compile until both say what they do with it. Their answers differ, so they are not one function.
- **No general store.** Meshes, textures and heightfields look alike, a map with a revision, but differ in budget,
  errors and what a removal must ask. A shared `Store<T>` would have had a flag for each.
- **No wrapper for what is only read.** Observations, scene definitions and what is lent for a call keep open fields.
- **Limits have a list of exceptions, not exceptions in the code.** Sizes in the list only fall.
