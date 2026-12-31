# Shader materials

Use scene shader declarations and `api.shader.*` for custom sprite shading in
the official WebGL and native players. The game owns shader source and effect choices; the
engine owns material allocation, shader compilation, uniform upload, draw calls
and disposal. A request for custom shaders does not require `renderer_mode:
"custom"` or game-owned WebGL/OpenGL calls.

The interface targets 2D sprite materials and runtime `api.geometry3d` meshes in
the official WebGL renderer and the native player (see
[Native players](#native-players)); meshes may add a vertex stage and per-vertex inputs
(see [Mesh materials](#mesh-materials-and-the-vertex-stage)). It does not apply
to mesh assets, instance batches, particle materials or arbitrary full-screen
post-processing. The WebGPU renderer rejects active shader assignments rather
than silently drawing the ordinary material. Built-in declarative
particles remain the first choice for exhaust, sparks, smoke, trails and
explosions; Bloom remains a player presentation option.

Declare reusable materials in the scene and refer to them from sprite entities:

```json
{
  "shader_materials": {
    "shield_glow": {
      "fragment": "vec4 unoneShade(vec2 uv, vec4 color) { float pulse = 0.5 + 0.5 * sin(unone_time * 4.0); return vec4(color.rgb + tint * strength * pulse, color.a); }",
      "uniforms": { "strength": 0.5, "tint": [0.1, 0.6, 1.0] }
    }
  },
  "entities": [
    {
      "id": "ship",
      "transform": { "x": 0, "y": 0 },
      "sprite": { "asset": "ship_texture", "size": { "x": 2, "y": 2 } },
      "shader_material": "shield_glow"
    }
  ]
}
```

The example is a scene fragment; declare `ship_texture` and its image bytes using
the ordinary [asset workflow](asset-workflow.md). A shader changes the material
of existing art; it is not a substitute for requested image assets.

`fragment` is a bounded GLSL ES 1.00 source defining
`vec4 unoneShade(vec2 uv, vec4 color)`. `uv` is the sprite's
texture coordinate (on a [sheet sprite](sprite-animation.md), within the drawn
cell) and `color` is its input texture/tint color. Return the shaded
RGBA color. Uniform defaults are numbers or arrays of two to four numbers,
corresponding to GLSL `float`, `vec2`, `vec3` and `vec4`. The host supplies
`unone_frame` and `unone_time` (seconds) from the fixed simulation frame; visual animation
can follow replay time without a separate game-owned wall clock.

A scene supports at most 64 materials, each with up to 32 uniforms and 16,384
UTF-8 bytes of fragment source. Omit `#version`; the renderer supplies the shader
wrapper and uniform declarations. Uniform names are GLSL identifiers of at most
64 ASCII characters; `gl_`, `unone_`, double underscores and reserved GLSL names
are unavailable. Numeric values must be finite and fit a 32-bit float.

Discover the current API before writing Luau:

```powershell
game --project <game-root> --json api search "shader"
game --project <game-root> --json api describe shader.setMaterial
game --project <game-root> --json api describe shader.setUniform
game --project <game-root> --json api describe shader.clearMaterial
```

```luau
api.shader.setMaterial("ship", "shield_glow")
api.shader.setUniform("shield_glow", "strength", 0.8)
api.shader.setUniform("shield_glow", "tint", {0.2, 0.8, 1.0})
-- Restore the ordinary sprite material when the shield ends.
api.shader.clearMaterial("ship")
```

`setMaterial` requires an existing sprite entity and a declared material ID.
`setUniform` updates an existing declared uniform and must retain its original
scalar/vector width; it does not add arbitrary uniforms at runtime. Errors use
semantic codes such as `SHADER_MATERIAL_UNKNOWN`, `SHADER_TARGET_UNSUPPORTED`,
`SHADER_UNIFORM_UNKNOWN` and `SHADER_UNIFORM_TYPE` before mutation. The Web
renderer reports `SHADER_BACKEND_UNSUPPORTED` for non-WebGL bindings and
`SHADER_COMPILE_FAILED` for compilation failures; native export reports
`HOST_SHADER_UNSUPPORTED` with the material's name when it does not translate.

## How a material is drawn

A driver takes 50 to 300 ms to build a program, and builds one for a shader together with how its meshes meet the
picture and whether both sides show. Say it in the material, and the players build every program while the game begins,
before anything needs it:

```json
"shader_materials": {
  "poisoned":   {"fragment": "...", "blend": "cutout", "double_sided": true},
  "ocean_wave": {"fragment": "...", "vertex": "...", "blend": "transparent", "double_sided": true,
                 "also_drawn": [{"blend": "cutout"}]},
  "title_sky":  {"fragment": "...", "blend": "opaque", "prepare_first": true},
  "hit_flash":  {"fragment": "...", "on_sprites": true}
}
```

| Field | Meaning |
|---|---|
| `blend` | How meshes with it meet the picture: `opaque`, `cutout`, `transparent` or `additive`. |
| `double_sided` | Whether both sides of those meshes show. `false` when left out. |
| `also_drawn` | Every other way meshes are drawn with it, each as a script writes it: a field an entry leaves out is the material's own, so the entry above is `cutout` and two-sided. The order has no meaning. |
| `on_sprites` | `true`: entities' sprites are drawn with it. Not for a material with a vertex stage or samplers. The fields above are about meshes only. |
| `prepare_first` | `true`: its programs are built before those of the others. For what the first page shows. |

A script leaves out what the material says. `material = {shader = "poisoned", order = 11}` is `cutout` and two-sided;
`{shader = "ocean_wave", blend = "cutout"}` is `cutout` and two-sided. Each field counts by itself: to say only
`double_sided = false` changes no blend. With a material that has no `blend`, a field left out is `opaque` or one-sided,
as in a mesh without a shader.

A mesh or a sprite drawn in a way its material does not say is still drawn, and may hold a frame up. As soon as one
material of the scene has `blend` or `on_sprites`, the engine tells which line is missing, once for each way:
`SHADER_LOOK_UNDECLARED`, a warning of `game run` and `game test`, `shader_look_undeclared` in the trace, and
`undeclared_shader_looks` in a native `--report`. Only what a run draws can be told, so let a test show every effect.

Without these fields the players guess, see [shader programs](geometry3d.md#shader-programs). Design and alternatives:
[decision 0062](decisions/0062-a-shader-material-says-how-it-is-drawn.md).

## Native players

The same source runs in native players: `crates/unone-shader` translates the
GLSL stages with naga, for sprites, `api.geometry3d` meshes and `api.fx`
parts. Native export translates every declared material first, so a mistake or a
construct that naga does not read stops the export and names the material. A Web
export says the same as a `HOST_SHADER_UNSUPPORTED` warning, because an App may
play its content with the native player.
Uniform defaults, `setUniform`, a prepared sprite's own uniforms,
`unone_time` and `unone_frame` work alike.

A `float` sampler reads an image asset there too, with `texture`, `textureLod`,
`textureGrad`, `texelFetch` and `textureSize`. A function of your own may take a
sampler, `vec3 cell(sampler2D s, vec2 uv)`, and hand it on, as in GLSL ES; in a
`#define`, name the sampler itself.

`int` samplers and [data textures](data-textures.md) work alike too, in both
stages. A native player blends in linear light, as the Web player does with
`bloom`; without `bloom`, half-transparent edges look a little different on the
Web.

## Failed links and lost contexts

A link failure whose program and shader logs are all empty, on a context that
still reports itself alive, is first treated as a lost GPU context: a browser
whose GPU process died can fail the next link before it dispatches
`webglcontextlost`. The renderer skips frames and waits up to 5 seconds for the
loss (the event, or `isContextLost()` turning true), then recovers on restore as
for any context loss. If the wait ends with the context alive, the same program
fails with `SHADER_COMPILE_FAILED` and a note about the wait. A failure with a
log fails at once. `metrics().link_loss` counts these waits
(`web/renderer/link-loss.js`).

Uniform state belongs to the material definition, so updating one named material
affects entities that share it. Declare separate material IDs when entities need
independent parameter values. Headless tests can verify declarations, bindings
and parameter changes; they do not compile GLSL or prove a rendered frame.
Validate compilation and the visible result in the exported official WebGL
player, and report that target when handing off the game.

## Mesh materials and the vertex stage

A runtime mesh names a material with `material = {shader = "id"}` in
`api.geometry3d.set` (see [geometry3d](geometry3d.md)). The fragment stage is the
same `unoneShade(uv, color)`, with `color` the texture (white when the mesh has
none) times the vertex RGBA. A mesh material may also declare:

- `vertex`: GLSL ES 3.00 defining `vec4 unoneVertex(vec3 position, mat4 model)`,
  which returns the clip-space position. `model` includes the mesh's placement
  (and instance); `unone_view` and `unone_projection` are the camera's matrices,
  so `unone_projection * unone_view * model * vec4(position, 1.0)` is the default.
  `model` and `unone_view` use the game's coordinates, including a left-handed
  camera: the host's own mirroring never reaches the shader.
  The stage may also write `unone_uv` and `unone_color` before the fragment stage
  reads them. Returning `w = 1` gives screen-affine interpolation, as
  pre-transformed (TL) vertices of older renderers had. Integer types and
  operations are available (`highp int`, 32-bit wrapping arithmetic, shifts).
- `attributes`: an ordered list of `{name, size}` (size 1..4 floats; at most 8
  attributes and 16 floats). Each vertex of a mesh using the material carries
  them after its RGBA, in this order, and the vertex stage reads them by name.
- `varyings`: `{name, size, interpolation}` values the vertex stage writes and
  the fragment stage reads; `interpolation` is `smooth` (default) or `flat`
  (the triangle's last vertex).
- `samplers`: texture inputs of both stages, `{"<name>": {"type": "float" | "int",
  "source": {"asset": "texture://..."}}}`. A `float` sampler is a `sampler2D`
  (image assets, `rgba8` and float data textures); an `int` sampler is an
  `isampler2D` for `r32i`/`rgba32i` [data textures](data-textures.md), read
  exactly with `texelFetch`. Scenes may name an asset; runtime data textures
  are bound with `api.shader.setTexture(material, sampler, {data = id})`, and
  `nil` unbinds. An unbound sampler reads zero. Like uniforms, bindings belong
  to the shared material.
  A `float` sampler may also read what the mesh is drawn into: see
  [Reading the scene](#reading-the-scene).

The renderer supplies `unone_time`, `unone_frame` and `unone_viewport` (x, y,
width, height of the world's drawing area in drawing-buffer pixels, lower-left
origin) to both stages, and `unone_copy` to the vertex stage: an `int`, the
index from 0 of the copy being drawn (`setInstances`, `setTransforms`).
Together with a float data texture of one row per copy, read with
`texelFetch(places, ivec2(column, unone_copy), 0)`, each copy has as many
numbers of its own as the material needs: a pose, an age, a flash, a phase.
Attributes and varyings need a vertex stage. Names of
uniforms, attributes and varyings are distinct identifiers; a material with a
vertex stage also cannot reuse the renderer's inputs (`position`, `uv`,
`color`, `normal`, `modelMatrix`, `viewMatrix`, `projectionMatrix`, ...).
A material with a vertex stage or samplers shades only meshes; assigning it to
a sprite fails with `SHADER_TARGET_UNSUPPORTED`. The mesh's `blend` (`additive` for
glow), `alpha_cutoff`, `filter`, `address` and `double_sided` still apply; camera
curvature does not bend shader meshes (a vertex stage can apply its own).

### Reading the scene

Water that shows its ground, foam where a hull stands in it, a reflection, heat
above a fire: such a material needs the picture behind its mesh. A `float`
sampler gets it from the source `{"scene": "color"}` or `{"scene": "depth"}`, in
the scene file or with `api.shader.setTexture(material, sampler, {scene = "color"})`.

```glsl
vec2 at = (gl_FragCoord.xy - unone_viewport.xy) / unone_viewport.zw;
vec3 behind = texture(scene, at).rgb;     // linear light
float far = texture(sceneDepth, at).r;    // 0 at the near plane, 1 at the far one and where nothing is
```

- Meshes with such a material are drawn after every other solid mesh, so all of
  those are in the picture. Meshes that read the scene do not see each other, and
  nothing half-transparent is in it.
- The picture is copied once a frame, and only in frames that show such a mesh.
  That costs a copy of the whole picture: use it for one large surface, and keep
  a material without it for weak devices.
- It needs the 3D camera without a `rect`. An `int` sampler cannot read it.
- A browser without `EXT_color_buffer_float`
  keeps the colors in eight bits. A player older than this ability refuses the
  binding, so `pcall` around `setTexture` tells whether it is there.

```json
"shader_materials": {
  "exact_land": {
    "vertex": "vec4 unoneVertex(vec3 position, mat4 model) { shade = vec4(cell.z); return unone_projection * unone_view * model * vec4(position, 1.0); }",
    "fragment": "vec4 unoneShade(vec2 uv, vec4 color) { return color * shade; }",
    "attributes": [{"name": "cell", "size": 3}],
    "varyings": [{"name": "shade", "size": 4, "interpolation": "flat"}],
    "uniforms": {"zoom": 1.0}
  }
}
```

The player compiles these programs ahead of their first mesh where it can; see
[shader programs](geometry3d.md#shader-programs).

Shader source is an authored resource, not a security sandbox. Semantic
validation does not prove that arbitrary GLSL compiles or is inexpensive. The
engine surfaces GPU compilation failures; Luau never receives a GPU context.
