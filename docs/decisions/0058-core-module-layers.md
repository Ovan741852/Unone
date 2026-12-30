# 0058: The core's modules form layers

Status: implemented. `crates/unone-engine/tests/module_layers.rs` keeps it so.

Thirty-eight of the core's top-level modules, 46,000 lines, needed each other in a circle: to
read one, a person had to know them all, and a change to one could break any other. Almost all
of it had one cause. `world` holds what every system simulates, and the values the systems
speak in (`Vec2`, `Transform3DData`, the camera, a sprite) and the scene file's format were in
it as well. So `physics3d` needed `world` for a vector, `world` needed `physics3d` to step it.

What several modules want lies below all of them:

- `values`: vectors, transforms, their checks and rounding, limits several parts share.
- `scene`: what a scene file says of an entity, a camera, the physics.
- `asset_manifest`: what a project declares of its assets. Under `bundle` and `import`, which
  read it; `asset` is above them and does things with assets.
- `project` is what a project's files say, `project_files` finds, checks and creates them.
- `lua`: a virtual machine and its values, for the runtime, jobs and import nodes alike.
- `world_edits`: typed edits of a world, for the runtime; `developer` is above both.

A system computes on what it is given, and `world` puts it in: every `impl World` is under
`world/`, one file per system (`world/geometry3d.rs`). Where a system needs to look an entity
up it takes a closure for it, as `physics3d::sweep_sphere` does.

Nothing a game, a host or a tool can see changed: the crate's root exports the same names.
