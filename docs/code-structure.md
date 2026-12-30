# How the engine's code is cut

For whoever changes the engine itself: Rust in `crates/`, JavaScript in `web/`, `scripts/`, `tools/`,
`packages/` and `plugins/`. Games are not bound by it. `node --test scripts/code-structure.test.mjs` keeps
what can be measured, and CI runs it. Why it was set up is in
[decision 0061](decisions/0061-state-has-one-owner.md).

## The rules

1. **State has one owner.** An owner is a Rust type whose fields are private, or a JavaScript function that
   makes a part and returns what others may do with it. Whoever wants the state changed calls a method that
   says what happens (`world.meshes.set_visible(id, false)`); nobody reaches in.
2. **What must change together is changed by one method of the owner.** A map and its revision, a list and
   its budget, a recording and the frame it started at. If two callers have to remember to do both, the
   method is missing.
3. **A root holds parts and nothing else.** `World`, `EngineRuntime`, the native `App`, `web/player/main.js`
   and `web/renderer/three.js` put parts together. They have a method only where a rule needs two parts or
   more. A part does not know its root; what else it needs is an argument, or given when it is made.
4. **Modules point down.** No circle among the files of a folder, and a value two of them want lies below both.
   A file and what is in the folder of its name are one, so those may name each other.
5. **A type, a function that makes a part, or a file has at most 600 lines, a function at most 60.** Tests do
   not count. Over that there is an abstraction missing, and mostly one or two levels up from where it
   shows: split by who owns what, not by length. Cutting a long function into `step1`, `step2` that pass
   ten variables along makes it worse.
6. **A type's methods live in its file or in its child modules** (`fx/world.rs`, `fx/world/rows.rs`), so its
   private fields have few readers.

A value that is only read needs none of this. What a file says, what an observation carries and what is lent
for one call (`Frame<'a>`) may have open fields. Do not wrap them.

## Where a change goes

| You want to | Do this |
| --- | --- |
| let a game change a new kind of thing in the world | A part in `crates/unone-engine/src/world/<thing>.rs` and a field of `World`. Its methods keep its budget and revision. No `impl World` unless the rule needs another part. A scene that is applied clears it or says why not (`World::apply_scene`). What hosts see of it is a field of `WorldSnapshot`. |
| keep something between ticks that is not in the world | A field of `ApiState` in `runtime/cells.rs`. The compiler then asks what a reload, a failed reload, a rollback and a failed frame do with it; answer there. |
| add an `api.*` function | A binding in `runtime/bindings/`, a descriptor in `api/descriptors/`. The binding reads arguments and calls the owner; it decides nothing itself. |
| give hosts something new to ask of a running game | A method of the handle for that audience (`runtime.spatial()`, `runtime.jobs()`, `runtime.data_assets()` for those fetched on demand, `runtime.host_time()`, `runtime.replay_adapter()`), or a new handle. `EngineRuntime` answers a few questions about one part itself, such as `luau_heap_bytes`; do not add to them. |
| do something in every frame | A step of the frame's transaction in `runtime/frame.rs`, in its place in the order. |
| draw a new kind of thing on the Web | A part in `web/renderer/`, held by `world-scene.js`, whose first lines say what it joins there ([0060](decisions/0060-renderer-parts.md)). The renderer sees only the fields of the world that `web/player/render-world.mjs` lists. |
| draw it in the native player | A type in `crates/unone-native-player/src/render/`, held by `World3d` if it stands in the 3D world and by `Renderer` if not. |
| add to the Web player | The part that owns the state, or a new one ([0059](decisions/0059-player-parts.md)). A new file goes on the list `WEB_FILES` in `crates/unone-cli/src/export/templates.rs`, or no export has it. |
| add to a command | A function that takes what it needs and returns what it found; the command prints. |

## What the test measures

`node scripts/code-structure.mjs` prints what is over a limit; it takes two seconds.

| Kind | Limit | Counted |
| --- | --- | --- |
| `file` | 600 | lines without `#[cfg(test)]` code; test files are not measured |
| `function` | 60 | its own lines; a named function inside it counts by itself. A function that only lists data (nothing decided, repeated or changed) is a table and has no limit |
| `owner` | 600 | all `impl` blocks of a Rust type (not of its traits), or a whole JavaScript function with functions in it |
| `open` | 0 | open fields of a Rust type that has a `&mut self` method, a document that changes itself included; `export let` in JavaScript |
| `scattered` | 0 | files with an `impl` of a type outside its own file and child modules |

`crates/unone-engine/tests/module_layers.rs` keeps rule 4 in every folder of the core, and
`web/shared/module-graph.test.mjs` on the Web; the other crates have no such test. On the Web, pages
(`player/`, `runner/`, `live/`, `developer/`, …) need `renderer/` and `shared/`, the renderer needs `shared/`, and
`shared/` needs neither, but for settings and formats that themselves need nothing of the renderer.

Two more tests ask about lists that are easy to forget. `module-graph.test.mjs` finds a file that the player needs
and no export has. `web/player/render-world.test.mjs` finds a field that the renderer reads, or an entity has,
and that is not passed on.

The tests cannot see everything. A field changed through `&self` (`Cell`, `RefCell`), a method that hands out
`&mut` to a field, a JavaScript object returned with its state in it, and code that a macro writes all pass.
They are against the rules all the same.

## When the test fails

Look for the missing owner first. The usual finds: two or three fields that always change together, a group of
functions that take the same four arguments, a `match` that decides the same thing in several places.

`scripts/code-structure.json` lists what may break a rule, and the reason. Today that is one root and seven documents
with open fields; no file, type or function is over its limit. An exception to a limit carries its present size, and
one without a size may grow, for a root that gains parts or a document that gains fields. The sizes only fall:
`node scripts/code-structure.mjs --lower` writes the present ones, drops what is no longer over and never raises
one. A new line there is a decision for whoever reviews the change, so say in the reason why there is nothing to
own, not that the split would be work.
