# Unone glTF

Imports glTF 2.0 binary models (`.glb`) as static meshes through the engine's
[import pipeline](../../docs/import-pipeline.md). The conversion is a Luau
importer (`importer/unone-gltf.luau`), so the engine re-imports the model
whenever the source changes, before a run, test, verify or export; this plugin
only inspects models and writes the wiring.

```powershell
game --project <game> plugin call --id org.unone.gltf --tool gltf.inspect --input request.json
game --project <game> plugin call --id org.unone.gltf --tool gltf.plan --input request.json
game --project <game> plugin call --id org.unone.gltf --tool gltf.apply --input request.json
```

with `request.json` such as `{"path": "art/crate.glb", "name": "crate"}`.
`gltf.apply`:

- copies the importer to `import/unone-gltf.luau` and registers it as
  `unone.gltf.mesh` in `project.unone.json`;
- adds an import root for the model's folder (machine-local in
  `.unone/import-roots.json`; on another machine set the same root name there
  or with `UNONE_IMPORT_ROOT_<NAME>`);
- declares `mesh://<name>` (`assets/imported/<name>.mesh.json`) and
  `texture://<name>` (the model's base colour image) in the asset manifest;
- adds a [material](../../docs/materials.md) `<name>` from the model's first
  material (base colour, metallic, roughness, emissive) to the main scene.

Then spawn it:

```luau
api.entity.spawn("crate", {mesh3d = {asset = "mesh://crate", material = "crate"},
    transform3d = {position = {x = 0, y = 0, z = 0}}})
```

## What is read

The default scene's meshes, flattened into one static mesh with node
transforms applied (a mirroring transform keeps faces outward); positions,
`TEXCOORD_0` (float or normalized integers) and indices; the first textured
material's base colour image (PNG or JPEG embedded in the GLB). A model
without a texture gets a white one.

Not read, with a clear `GLTF_IMPORT_FAILED`: `.gltf` text files (export GLB),
Draco, meshopt and KTX2/Basis compression, sparse accessors, external buffers
or images, and non-triangle primitives. Quantized vertices and WebP textures
are read. `gltf.apply` takes the bind pose of a model with skins, and only the
first textured material's image for the whole mesh. `gltf.inspect` lists all of
this before you import.

## Models that move

`gltf.apply_moving` keeps skins and animations, for one character or a crowd:

```luau
local Moving = require("./unone-moving")
local knights = Moving.new(api, {id = "knight", material = "knight", asset = "knight",
    textures = {"texture://knight-0", "texture://knight-1"}})
-- every frame
knights:begin()
for _, k in army do
    knights:add({x = k.x, y = 0, z = k.z, turn = k.turn, clip = k.clip, time = k.time,
        from = k.before, from_time = k.before_time, from_weight = k.fade})
end
knights:finish()
```

The importer samples every clip at `fps` (default 30) into a table of joint
matrices, a data texture; the graphics card reads it, blends between two poses
and between two clips, and moves the vertices. Luau writes 112 bytes per copy
and frame, and a model costs one draw per material however many copies there
are. What a joint holds without a skin, such as a weapon, moves with it.

A copy may also have `sizes = {x, y, z}` for a squash or a stretch, and `lean`
to tip it forward. `knights:also({id = "knight.shadow", material = "flat",
asset = "knight", textures = {}})` draws every copy once more with another
material that has the same vertex inputs and `poses` and `copies` samplers,
such as one that lays the model flat on the ground as its shadow.

Players skip the copies the camera does not see: the importer measures how far
the poses reach (`center` and `radius` in the info). A vertex stage of your own
that reaches farther says by how much with `reach`, in the model's units; the
copies of `also` are skipped only when they have one, such as
`reach = 2` for a shadow that falls 2 units away.

A part of 256 triangles or more also gets up to three simpler versions, each
with about half the triangles of the one before, over the same vertices.
Players draw a copy with the simplest one that is off by no more than an
800th of the picture's height at its size, so nothing has to be chosen. What
cannot be simplified is a texture cut into many small pieces: triangles keep to
their own piece, and a model of such pieces keeps about half of them. `levels
= false` in the import's `params` makes none. An `also` with a `reach` has them
too.

`gltf.apply_moving` adds a scene shader material named after the model. One per
model: its samplers read that model's poses. Its fragment stage is yours to
replace; it receives `world_facing`, `world_place` and `copy_extra`, the four
numbers a copy passes as `extra`. A clip repeats unless the copy says `once`.

Limits: 4096 poses and 1365 joints a model, 4 joints a vertex, two clips a
copy. Morph targets are not read.

Tests: `node --test plugins/org.unone.gltf/test/gltf.test.mjs`, and the engine
test `the_bundled_gltf_importer_flattens_nodes_flips_uvs_and_keeps_the_texture`
runs the importer on `test/fixtures/quad.glb`;
`the_bundled_gltf_importer_bakes_skins_held_meshes_and_clips` bakes `arm.glb`, and
`the_bundled_gltf_importer_makes_simpler_versions_that_keep_the_outline_and_the_textures_seams`
simplifies a sheet with a seam.
