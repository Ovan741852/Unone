# Retained world meshes and the curved camera

`api.geometry3d` keeps game-built meshes in world space. The game submits a
mesh once; the engine validates it, keeps it until its content changes, and the
host's camera places it on the GPU every frame. Moving the camera, or moving a
mesh with `setTransform`, costs no vertex work in Luau and resends no vertices.

Use it for generated terrain, buildings, decals and any geometry the game builds
itself. Use mesh assets (`mesh3d`, `instances3d`) for authored models, and
`api.projected` only when a game must emit exact preprojected reference output.
A game that projects every vertex in Luau each tick pays for the projection,
its allocations and their garbage collection again on every camera move.

```luau
-- 36 bytes per vertex: position.xyz, uv (v0 at the bottom), linear RGBA 0..1.
-- u32 triangle indices.
api.geometry3d.set("terrain", {
    vertices = vertices, indices = indices,
    texture = "texture://ground",          -- optional; vertex color alone otherwise
    material = {filter = "nearest", address = "repeat", double_sided = true},
    transform = {position = {x = 0, y = 0, z = 0}}, -- optional placement
})
api.geometry3d.setTransform("terrain", {position = {x = 4, y = 0, z = 0}})
api.geometry3d.setVisible("terrain", false)
-- api.geometry3d.remove("terrain")
```

A mesh whose size changes every tick, such as an effect whose particles come
and go, keeps one buffer as large as it ever needs and says how much of it is
the mesh:

```luau
api.geometry3d.set("sparks", {vertices = vertices, indices = indices,
    vertex_count = live * 4, index_count = live * 6})
```

Only the first `vertex_count` vertices and `index_count` indices are read,
checked and sent; the rest of each buffer is not looked at. Without them the
whole buffer is the mesh, and the game has to make a new buffer of exactly the
right size each time the count changes, which is garbage the Luau collector then
has to clear. Identical content keeps its revision either way.

`api.geometry3d.setTransforms(id, transforms, colors)` draws one mesh at up to
4096 transforms as GPU instances, for wrapping terrain tiles or identical props,
without duplicating its vertices. `setTransform` is the one-transform case.

`colors` is optional: one entry per transform, `{tint = {r, g, b}, opacity = a}`,
each value in 0..1 and each key optional (white, 1). It multiplies the vertex
colours of that instance, so a swarm of identical blades, shards or props can
fade, flash or change colour one by one while a tick sends only their
placements and colours, never their vertices. Leaving `colors` out makes every
instance white and opaque again; placements of a mesh whose instances are all
white and opaque publish no colours. A shader material receives the product as
the `color` it hands `unoneShade`.

```luau
-- Three blades of one mesh: the second half faded, the third gilded.
api.geometry3d.setTransforms("blades", {a, b, c}, {{}, {opacity = .5}, {tint = {1, .8, .3}}})
```

`api.geometry3d.setInstances(id, instances, count)` draws one mesh once per
64-byte record of a buffer, for the first `count` records (0..4096; 0 draws
nothing). Each record is 16 little-endian f32 (format `f32le-axes3-p3-rgba4-v1`):

| floats | meaning |
| --- | --- |
| 0..2 | x axis: where the mesh's local x = 1 lands, relative to the position |
| 3..5 | y axis |
| 6..8 | z axis |
| 9..11 | position |
| 12..15 | tint r, g, b and opacity, each 0..1, multiplying the vertex colours |

A shader material receives the product as the `color` it hands `unoneShade`, as
with `setTransforms`; so a shader that reads a seed or an age from a colour
channel gets each copy its own when the mesh holds 1 there. An opacity under 1
shows through a `transparent` or `additive` material; a `cutout` one drops what
falls under its `alpha_cutoff`, and an `opaque` one ignores it.

A vertex `(x, y, z)` of the mesh draws at `position + x*xAxis + y*yAxis + z*zAxis`.
The axes may have any length and need not be square to each other, so a piece
that the game used to rebuild every tick as "point plus along times this plus
across times that" converts exactly: build its vertices once in local
coordinates, then write those vectors as the axes. Shear, non-uniform scale and
mirroring all work; a mirrored copy of a single-sided mesh shows its back, so
give mirrored copies a `double_sided` material. Keep one buffer large enough
for the most copies and pass the count: only that part is read, and identical
bytes keep their revision. The records replace the placements of
`setTransform`/`setTransforms`, and either of those replaces them.

```luau
-- One copy: x axis twice as long, y axis leaning along x (a shear), at (3,0,0), half faded.
local b = buffer.create(64)
for i, v in {2,0,0, .5,1,0, 0,0,1, 3,0,0, 1,1,1,.5} do buffer.writef32(b, (i - 1) * 4, v) end
api.geometry3d.setInstances("blade", b, 1)
```

A copy that needs more than a place and a tint reads its row of a data texture
by `unone_copy` ([shader materials](shader-materials.md#mesh-materials-and-the-vertex-stage)).

Use it when the whole piece only moves as one. A piece whose vertices move
relative to each other (a bending trail, a part pressed flat onto the ground)
is still rebuilt, and a piece whose picture follows only its age belongs to
`api.fx`.

A `billboard = "screen"` material switches the vertex layout to 44 bytes:
anchor position.xyz, pixel offset.xy (+x right, +y down), uv, RGBA. Each corner
lands at its anchor's projected point plus its offset in drawing-buffer pixels,
so sprites, labels and markers keep their pixel size and face the screen at any
distance and through any camera motion, curvature included. `depth_bias` moves
only the depth test toward the camera (world units), so a standing sprite is not
cut by the ground behind its anchor. Billboards are never culled by facing.

The material is unlit: texture (when declared) times vertex RGBA. `blend` is
`opaque` (default), `cutout` (discard below `alpha_cutoff`, default 0.5),
`transparent` (alpha-blended in `order`, no depth writes) or `additive` (color times
alpha added to the picture, in `order`, no depth writes: for glow and light; it
shows little over a bright background). What is drawn first is one list for
every player (`crates/unone-engine/src/picture.rs`): opaque and cutout meshes,
then blended ones, effects and layers of sprites by `order`, a sprite's being its
`layer`; of one `order` the farther from the camera, a layer of sprites being at
z = layer / 1000 for the 2D camera; then what was there first. With `camera3d`
the scene's particles come before the blended meshes of `order` 0 and up.
`filter` is
`linear` (default) or `nearest`; `address` is `clamp` (default) or `repeat`.
Unknown fields fail.

A `shader` names a `scene.shader_materials` material that shades the mesh
instead (see [shader materials](shader-materials.md#mesh-materials-and-the-vertex-stage)).
Its optional vertex stage replaces the camera placement, so a game can apply
its own projection on the GPU, and its declared `attributes` extend each
vertex: the 36 bytes above, then each attribute's floats in declared order
(`f32le-p3-uv2-rgba4-attr-u32-v1`). Uniform values set with
`api.shader.setUniform` reach every mesh using the material on the next frame.
Billboards keep the built-in material. A shader material may have a `blend` and
sides of its own; a mesh with it that leaves `blend` or `double_sided` out gets
those ([how a material is drawn](shader-materials.md#how-a-material-is-drawn)).

Limits: 3..262144 vertices and 3..1572864 indices (a multiple of 3) per mesh,
1024 meshes and 2097152 vertices per world. Positions stay within +/-1000000,
UVs within +/-65536 and colors in 0..1; every index references a vertex. Invalid
content fails before replacing the current mesh, and the error names the
mesh, and its first vertex, fields and values that broke the rule:
`GEOMETRY3D_INVALID: mesh "ring": vertex 7 color.r is 1.35, color.g is 1.08; each
must be within 0..1`. An error that escapes `Game.update` stops a
development player.

## Copies out of sight

With the 3D camera, players leave out the copies it does not see (frustum culling), one by one: a street four screens
long costs what the visible part does. Nothing has to be said for a mesh whose material has no vertex stage. A shader's
own `vertex` stage may put vertices anywhere, so its meshes are always drawn until the game says where they stay:

```luau
api.geometry3d.setBounds("house", "vertices")   -- the stage places them as the engine would and only passes values on
api.geometry3d.setBounds("flag", {radius = 2.5, center = {x = 0, y = 1, z = 0}}) -- a ball in the mesh's own coordinates
api.geometry3d.setBounds("flag", nil)           -- always drawn again, as after `set`
```

Make the ball large enough for every pose and add what a shadow or a sway reaches, or copies vanish at the edge of the
picture. `unone_copy` stays the number the game gave the copy. A mesh without a ball of its own whose vertices change
every tick is drawn without being measured on the Web. Not culled: the 2D camera, screen billboards, a curved world, and
Web hosts with a presentation hook of their own. The simulation never sees the difference.

## Simpler copies far away

A copy that is ten pixels high does not need its thousands of triangles (level of detail). Give the mesh simpler versions
of itself and say how small a copy has to be for each:

```luau
api.geometry3d.setLevels("tree", {
    {indices = half, size = .25},    -- a copy whose ball covers at most a quarter of the picture's height
    {indices = quarter, size = .1},  -- and one that covers at most a tenth
})
api.geometry3d.setLevels("tree", nil) -- every copy in full again, as after `set` with other content
```

A level is another list of triangles over the mesh's own vertices, so it costs its indices and no vertex; a mesh takes
three, each with fewer triangles and for smaller copies than the one before. `size` is measured with the ball that
decides whether a copy is in sight, so a mesh with a vertex stage of its own needs `setBounds` too. It goes by how far
away a copy is, not by where in the picture: turning the camera changes no copy. Copies of a `transparent` mesh blend in
the order they are given and stay in full detail. Each level with copies in it is one more draw, which a mesh of a few
hundred triangles does not win back.

The [glTF plugin](../plugins/org.unone.gltf/README.md) makes the levels and the bounds of its moving models and sets them
by itself. For a mesh made elsewhere any tool that reduces an index list will do: divide the mesh's radius by 400 times
the farthest its surface moved, and the copy is off by a pixel at 800.

Which copies are in sight, and which level each gets, is worked out in one place, `crates/unone-engine/src/sight.rs`. The
native player asks it as it draws; the web runtime asks it for the page and publishes the answer beside the world
(`geometry3d_shown`), so both draw the same copies of the same triangles. Both report it: `geometry3d_copies`,
`geometry3d_copies_drawn` and `geometry3d_copies_simpler` in the Web renderer's metrics, `lod_instances_last_frame` and
the submitted instances in the native report. A thousand villagers of 4,968 triangles each, in forty rows, came to 4.6
million triangles in full and 1.2 million with the plugin's levels, on both, in three draws instead of one.

## Authored meshes and images

A mesh made in a tool is data, not script: declare it as a
[data asset](data-assets.md) and pass the buffers `api.assets.load` returns. `check`
refuses long encoded strings in scripts (`SCRIPT_EMBEDDED_DATA`).

A textured mesh appears when its image has loaded, so the first use of a short
effect can be over before it shows. Set the mesh early with `visible = false`: the
renderer loads a hidden mesh's texture and shader images too, and
`setVisible(id, true)` then draws it at once.

## Batches

Every mesh is a draw of its own, and a few hundred draws cost a page or a phone more than the triangles in them. Meshes
that look the same (one texture, one material) can be drawn together: name a batch for each.

```luau
for _, id in {"house", "well", "fence"} do api.geometry3d.setBatch(id, "market") end
api.geometry3d.setBatch("well", nil) -- drawn by itself again, as after `set`
```

Nothing is batched unless a game asks. Everything else stays as it was: `setTransform`, `setTransforms`, `setInstances`,
`setVisible` and `remove` work on the members, and an observation shows each mesh. Leaving the call out gives the
same picture with more draws. One name may cover meshes of several looks; each look is a draw.

- **Members that stand still** (a static batch) are joined once and then cost nothing more.
- **Members that move** (a dynamic batch) have their vertices written again on the processor, and the joined mesh is sent
  whole. So keep what moves apart from what stands: one walker in the batch of a town sends the town every tick.

A batch is in the picture or out of it as a whole, and always in full detail. Name one for each area the camera sees at
once (`"market"`, `"harbour"`) instead of one for the world. Members of a `transparent` or `additive` batch are painted in
the order of their ids, all at the batch's place. A batch larger than one mesh may be is split. Screen billboards and
materials whose vertex stage reads `unone_copy` are refused; a vertex stage gets the position in the world and an
identity `model`, so one that works in the mesh's own coordinates does not suit a batch, and needs `setBounds` on every
member to be left out when out of sight.

Which of the three to take, by what the game draws:

| | |
| --- | --- |
| Many copies of **one** mesh | `setInstances` or `setTransforms`: also one draw, and only placements are sent |
| **Different** small meshes that stand still | a batch for each area |
| **Different** small meshes that all move | a batch, when there are hundreds of them and each is small |
| Large meshes, or fewer than some fifty draws | nothing: there is little to win |

Milliseconds a frame, for houses of about 50 triangles and moving boxes of 12, half of them in the picture. The page is
Chrome on a desktop slowed four times, all its work; the native player is an M4 at full clock, `prepare` and
`encode_submit`:

| | draws | page | native |
| --- | --- | --- | --- |
| 800 different houses, each by itself | 405 | 32.1 | 0.60 |
| in one batch | 2 | 8.5 | 0.16 |
| in 16 batches by area | 15 | 9.8 | 0.19 |
| one of the 800 moves, each by itself | 406 | 25.7 | 0.85 |
| in one batch | 2 | 12.4 (3 MB sent) | 0.80 |
| in 16 batches by area | 16 | 10.6 | 0.28 |
| 400 different boxes, all moving, each by itself | 203 | 39.0 | 1.18 |
| in one batch | 2 | 13.5 | 0.20 |
| 400 copies of one box, all moving, `setInstances` | 2 | 9.0 | 0.13 |
| in one batch | 2 | 13.4 | 0.28 |

Measure your own scene both ways: `geometry3d_meshes` in the Web renderer's metrics and `draw_calls_last_frame` in the
native report count the draws, and the frame's time decides. Where they are joined is one place,
`crates/unone-engine/src/batch.rs`, for both players. A Web host that takes complete JSON instead of memory views draws
each member by itself.

## Revisions and transport

Identical content (vertices, indices, texture and material) keeps the mesh's
revision even when its placement changes. Content changes allocate a
deterministic world-monotonic revision; a removed and recreated ID gets a fresh
one. Applying a new scene clears runtime meshes.

The canonical observation identifies each mesh by its format, counts, texture,
material and revision, as instance batches are identified; the bytes never
enter observations or their digest, so a large mesh costs no encoding or hashing
per tick. Hosts receive the bytes on their wire: the official Web player gets
memory views of the engine's immutable bytes, other hosts base64 encoded once
per mesh generation. The worker backend transfers bytes on a new revision.

The Web renderer initially allocates the submitted vertex and index counts.
While layout and material stay compatible, the mesh can grow or shrink in
place within its buffer capacity. The draw range follows the active index
count. When a buffer needs more space, the renderer replaces the geometry,
reserves extra capacity for the growing buffer and keeps the mesh and material.
A vertex or index buffer can shrink after 30 seconds below one quarter of its
capacity if shrinking releases at least 256 KiB. The renderer reclaims at most
one mesh per second while drawing. Player metrics report mesh builds in
`geometry3d_rebuilds`, capacity growth in `geometry3d_buffer_growths`, and
bytes reclaimed by shrinking in `geometry3d_trimmed_bytes`.

## Camera curvature, rect, handedness and up

The perspective camera has these optional settings, set through
`api.camera.setTransform` (omitted values keep their current setting):

```luau
api.camera.setTransform({projection = "perspective",
    position = {x = 0, y = 40, z = 60}, target = {x = 0, y = 0, z = 0},
    curvature = 0.004,                              -- bend around the target
    rect = {x = 0.18, y = 0, width = 0.82, height = 1}, -- lower-left origin
    up = {x = 0, y = 1, z = 0},                     -- toward the top of the picture
})
```

`curvature` bends all world geometry around the camera target: in view space
relative to the target, `y -= curvature * (x^2 + z^2)`. This is the planet-like
horizon of god games and endless runners. Populous: The Beginning's projection
uses the same quadratic term in camera space; its fixed-point coefficient `c`
corresponds to `curvature = c / 2^30` in its own units. The bend runs in the
vertex shader, so it costs nothing per camera move.

`rect` renders the world into a normalized part of the surface, such as the
area beside a side panel, with the projection centered in that rect. The
default is the whole surface.

`handedness = "left"` reads world coordinates as Direct3D and Unity do: at
identity x points right, y up and z away from the viewer. A game ported from
such an engine keeps its coordinates, camera and mesh assets unchanged; the
host mirrors the world and camera together, so nothing renders mirrored and
face culling stays correct.

`up` is the world direction toward the top of the picture. The default is y. A
game that lays its ground in the xy plane and looks at it at a slant has z
pointing off the ground: with `up = {x = 0, y = 0, z = 1}` the camera can
circle its target and the horizon stays level, where y as up would tilt the
picture as soon as the camera leaves due south. A slanted direction rolls the
picture. A camera that looks straight along `up` has no level of its own;
keep it a little off. All these settings are perspective-only.

## Hosts

The official Web player draws meshes, curvature and rect. It patches the
standard projection chunk of world materials (meshes, terrain, mesh entities,
instances), so custom shaders that do not use it are not bent. A rect cannot
yet combine with bloom or a declared render pipeline (`CAMERA_RECT_UNSUPPORTED`).
Shader meshes compile their stages in the official WebGL2 player. The native
player draws meshes, with their shaders, with the 2D camera and with
`camera3d`. It rejects screen billboards
(`HOST_GEOMETRY3D_UNSUPPORTED`), and a curved,
rect or left-handed camera (`HOST_CAMERA_PROJECTION_UNSUPPORTED`) instead of
drawing them differently.

Meshes using the same image, filter and address mode share one sampler texture.
It stays when its last mesh leaves, so an effect that returns uploads nothing, and
goes when the [texture cache](texture-cache.md) retires the image. Each sampler keeps a reference
to the decoded image and tracks GPU uploads independently. Renderer diagnostics
expose the live count as `geometry3d_sampler_variants` and the cumulative counts
as `geometry3d_sampler_builds` and `geometry3d_sampler_disposes`.

## Shader programs

Compiling one effect's shader can take the driver 50 to 300 ms, and a mesh
that needs the program before it exists waits for it inside that frame. Say in
each shader material [how it is drawn](shader-materials.md#how-a-material-is-drawn),
and every player builds the programs before they are needed. Without that they
guess. The official WebGL2 player keeps the wait out of play so:

- From the first picture on it compiles, in the background and a few at a time,
  the materials that say how they are drawn, those with `prepare_first` first.
- Once the game has its first shader mesh, visible or not, it compiles the
  scene's other `shader_materials` for meshes too, for the culling modes
  (`double_sided`) the game's meshes have.
- A sprite with a `shader_material` appears once its program is linked, a few
  frames later the first time; the game goes on meanwhile. Draw each once in the
  menu, a hundredth of a unit wide, when it must show on its first frame.
- A project with a `render_pipeline` gets every program for both outputs, the
  canvas and the post-processing target, so a pass switched on later costs no
  compile.
- Lighting, camera curvature and the blend mode are not part of the program.
  Opaque, cutout and transparent meshes of one shader share it.
- When a mesh leaves, its material stays for the next mesh of the same shader
  and culling mode, until the scene drops the shader. A mesh without a shader
  does the same: its material stays for the next mesh of the same blend,
  culling, billboard and texturing, so a mesh that comes and goes keeps its
  program linked (a link makes a browser frame wait, up to about 8 ms).

Pictures reach the GPU ahead of the draw that needs them too, as many a frame
as fit 4 ms and one at least: a 1024×1024 picture takes 6 to 8 ms, and a scene
that opens with a dozen would hold one frame for 100 ms. A mesh whose picture
waits its turn is not drawn yet, as while the picture loads.

The native player builds programs on threads beside the frames as well, two at a
time and in the same order, from the first picture on; there the blend is part
of the program. Once a game runs, an additive or transparent mesh is left out
until its program is ready, some frames later the first time; ground, people and
sprites, whose place would be a hole, are waited for. So a material that does not
say how it is drawn is tried as `opaque` first, for both sides and for one, and
then as `transparent` and two-sided; `cutout` and `additive` are never guessed.
One with a vertex stage or samplers is tried at once, the others when the game
has its first shader mesh. Tool runs wait for every program and guess none.

Safari on a phone does the last of that work only when something is first drawn with a program, and the page
stands still for it, 0.05 to 0.4 s each. A game that has a quiet moment (its title, a loading page) can have it done
there: put up a mesh without any extent, its three corners in one place, with the shader, the `blend` and the extra
attributes the real one has, and remove it some seconds later. Nothing of it can be seen, and it is never waited for:
it is drawn once its pictures and its program are there.

In the Web player a mesh drawn before its shader is ready still waits, as does everything on a
browser without `KHR_parallel_shader_compile`. A shader that fails to compile
is reported when a mesh draws it, not while it is prepared. Renderer
diagnostics count the programs ready for the current scene and output in
`geometry3d_programs_prepared`, those not yet compiled in
`geometry3d_programs_waiting` (a page can wait for 0 before it starts play
that needs them), and the kept materials in
`geometry3d_idle_materials` (shader meshes) and `geometry3d_idle_plain_materials`
(meshes without a shader).
