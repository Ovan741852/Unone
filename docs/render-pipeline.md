# Render pipeline

A game can declare the passes the official renderer runs, in order, and tune
them while it plays. Without a declaration nothing changes: each host keeps its
built-in passes and presentation `bloom` still works.

```json
"render_pipeline": {
  "version": 1,
  "passes": [
    {"id": "world", "kind": "scene"},
    {"id": "ao",    "kind": "ao"},
    {"id": "haze",  "kind": "fog",     "params": {"mode": "exp2", "color": "#9aa8b8", "density": 0.03}},
    {"id": "glow",  "kind": "bloom",   "params": {"threshold": 0.6, "strength": 1.2}},
    {"id": "tone",  "kind": "tonemap", "params": {"mode": "aces", "exposure": 1.0}},
    {"id": "look",  "kind": "grade",   "params": {"saturation": 1.1, "contrast": 1.05}},
    {"id": "hurt",  "kind": "vignette", "enabled": false, "params": {"color": "#600000"}},
    {"id": "aa",    "kind": "fxaa"},
    {"id": "tint",  "kind": "studio.tint", "params": {"amount": 0}},
    {"id": "hud",   "kind": "ui"}
  ]
}
```

```luau
api.render.setPass("glow", {enabled = false})
api.render.setPass("hurt", {enabled = true, params = {strength = 0.8}})
api.render.setPass("tint", {params = {amount = 0.6}})
local tone = api.render.getPass("tone")
```

The declaration lives in `project.unone.json`, so the engine validates it
when the project loads and every host and replay sees the same pipeline. The
current state, including every `setPass`, is published in the snapshot as
`render_pipeline`.

## Passes

| Kind | Params (default) | What it does |
|---|---|---|
| `scene` | `scale` [0.25,1] (1), `min_scale` [0.25,`scale`] (`scale`) | The world: sprites, meshes, instances, heightfields, particles. Required and first; disabled clears instead. The params: [A smaller world](#a-smaller-world). |
| `ao` | `strength` [0,4] (1.7) | Depth-based ambient occlusion. |
| `fog` | `mode` `"exp2"`/`"linear"` ("exp2"), `color` `"#rrggbb"` ("#c8d0dc"), `density` [0,10] (0.02), `start` [0,1e6] (0), `end` > start (100) | Fog by view depth. exp2: `1 - exp(-(density * max(depth - start, 0))^2)`; linear: 0 at `start` to 1 at `end`. Pixels with no geometry (the background) stay clear. |
| `bloom` | `threshold` [0,16] (0.55), `strength` [0,4] (0.75) | Quarter-resolution bloom. |
| `tonemap` | `mode` `"aces"`/`"none"` ("none"), `exposure` (0,8] (1) | Exposure and tone curve before sRGB output. |
| `grade` | `saturation`, `contrast`, `brightness` [0,4] (1), `tint` `"#rrggbb"` ("#ffffff") | After the tone curve, in linear colour: multiply by tint and brightness, mix with Rec. 709 luma by saturation, then scale around 0.18 by contrast. |
| `vignette` | `strength` [0,1] (0.5), `radius` [0,2] (0.6), `softness` (0,2] (0.6), `color` `"#rrggbb"` ("#000000") | Mixes the screen edge towards `color`; 0 at `radius` and full at `radius + softness`, with 1 at the corners. |
| `fxaa` | none | Fast approximate anti-aliasing of the final image, before extensions. |
| *namespaced*, e.g. `studio.tint` | up to 16 scalar params | A host extension pass (below). |
| `projected` | none | Projected geometry. Disabled skips it. |
| `ui` | none | The UI. Disabled draws none; input still routes. Particles over the UI follow it, whether it is on or off. |

Order is fixed by stage: `scene`, then `ao`, `fog`, `bloom`, `tonemap`,
`grade`, `vignette`, `fxaa`, then extensions, then `projected`, then `ui`. A built-in kind appears at most once;
any pass may be omitted except `scene`. `setPass` changes `enabled` and merges
`params`; it cannot add, remove or reorder passes. An invalid change fails
(`RENDER_PIPELINE_INVALID`, `RENDER_PASS_UNKNOWN`) and leaves the pass as it was.

## A smaller world

A 3D world costs a GPU as much as it has pixels, and a phone that draws many of
them grows hot. The `scene` pass can draw it smaller and have it enlarged to the
screen; the UI, projected geometry and particles over the UI keep every pixel:

```json
{"id": "world", "kind": "scene", "params": {"scale": 0.875, "min_scale": 0.625}}
```

`scale` is the share of its full width and height it is drawn at: 0.75 is a
little over half the pixels. It never leaves a point less than a pixel, so the
same value makes a phone's world smaller and leaves it as it is on a monitor
with one pixel to a point. `min_scale` lets a player go down to that while its
GPU cannot keep up 60 frames a second, on any screen, and back up once there is room
([how it knows](decisions/0067-how-fast-the-gpu-runs-is-measured.md)). It becomes smaller within a few frames when a fight begins, larger only after seconds with room, and never touches the simulation.
A player does so where its GPU can time its frames: the App on most devices, a
browser where it has `EXT_disjoint_timer_query_webgl2` (Chrome and Edge on a
computer; not Safari). Any other stays at `scale`.

A game that gives neither, or has no pipeline at all, leaves it to the player,
the App's as much as the browser's: a 3D world becomes smaller only while the GPU
cannot keep up, and never under 0.625. Set `min_scale` to allow another size;
`"min_scale": 1` keeps every pixel. Recorded runs and captures, which are
compared, keep it too.

The other passes work at the world's size too, extensions included; the finished
picture is enlarged once. A world without a pass is blended just as on the
canvas, so it looks the same at every size, but loses the canvas's antialiasing
while it is smaller. The native player keeps its own antialiasing, and builds what
brings a smaller world to the screen beside the frames, before it needs it.

Both can change while the game plays (`api.render.setPass("world", {params =
{scale = 0.75}})`), for instance from a graphics setting; every new size makes
the targets anew, so it is not for an animation. They do nothing in a 2D scene,
nor, in a native player, while projected geometry is shown. Full size is at most
two pixels to a point: what a screen of three has more is not seen.

Which size does: compare pictures at the player's own size. What suffers first
are lines a pixel or two wide. `world_last_frame.size` in a native player's
report and `scene_target_size` in the Web renderer's metrics say how large the
world was drawn.

## Extension passes (Web)

An extension kind is a JavaScript module the official Web renderer loads,
declared in `player.presentation.json`:

```json
"render_extensions": [{"kind": "studio.tint", "module": "render/tint.js", "files": []}]
```

The module exports `createPass`, called once per declared pass id. `draw`
runs every frame the pass is enabled, after the built-in post passes:

```js
export function createPass({THREE, renderer, id, params}) {
  const material = new THREE.ShaderMaterial({/* ... #include <colorspace_fragment> */});
  return {
    draw({input, output, scene, depth, inverseProjection, view, params, width, height, fullscreen}) {
      material.uniforms.image.value = input;          // previous result (linear)
      fullscreen(material, output);                    // output is null for the last pass
    },
    dispose() { material.dispose(); },
  };
}
```

`depth` is the depth texture of the world as the `scene` pass drew it, as large
as `scene` and as the picture the passes work on, `width` by `height`, and `inverseProjection` the matrix from clip space back to
the camera's: with them a pass can draw outlines or blur by distance. What does
not write depth (particles, transparent sprites) is not in it.

```glsl
float depthHere = texture2D(depth, vUv).x;                  // 1.0 where nothing was drawn
vec4 place = inverseProjection * vec4(vec3(vUv, depthHere) * 2.0 - 1.0, 1.0);
float distance = -place.z / place.w;                        // world units before the camera
```

`scene` is the picture as the `scene` pass drew it, before any other pass. Its
alpha is how much of the opaque world still shows: 1 for the world, sprites
and cutout meshes (a cutout mesh's shader may write less, down to its
`alpha_cutoff`), less where transparent and additive meshes, timed effects and
particles lie over it, by the opacity of each. With it a pass can treat the
world and what is painted over it differently, for example outline only the
world. The canvas itself is solid when a frame is done, so a page may film or copy
it (`captureStream`, `drawImage`, `toDataURL`): Safari turns see-through places
black.

```glsl
float over = 1.0 - texture2D(scene, vUv).a;                 // 0.0 the world itself, 1.0 an effect that hides it
```

`view(look, target)` draws the world once more, through another camera, into a
`WebGLRenderTarget` of the pass's own (give it a depth buffer): a picture in the
picture, a mirror, a map. `look` is `{position: [x, y, z], target: [x, y, z], up:
[x, y, z], fov, aspect}` in the game's coordinates, `fov` the vertical angle in
degrees. It returns that camera's inverse projection. No other pass runs on it,
so it is linear light without bloom or tone; its alpha is that of `scene`. It
costs a second submission of everything in the world, whatever its size, so draw
one a frame and keep the others' last pictures. It is `null` while the scene has
no `camera3d`.

`input` is the previous result as a texture and `output` the next target, or
`null` (the screen) for the last pass, so end the shader with
`#include <colorspace_fragment>`. Write the module in TypeScript if you like and
compile it with your own build; export copies `module` and `files` into the
player. Kinds must be namespaced and not built in. A custom renderer
(`renderer_mode: custom`) cannot use extensions, since it owns its passes.

A native player has no extension passes and refuses a game that declares one.
When the game looks right without the pass, say so, and a native player leaves
it out:

```json
{"id": "tint", "kind": "studio.tint", "optional": true}
```

`optional` is for extensions only; every host has the built-in passes.

## Hosts

- **Official Web player:** runs every kind above on WebGL.
- **Native wgpu player:** runs every built-in kind with the same parameters,
  defaults and formulas: the same bloom threshold window, the tone curves
  ported from three.js (ACES with `exposure / 0.6`, and linear), Web's
  12-sample depth AO and depth fog rebuilt from the native projection, and the
  same grade, vignette and FXAA. Like Web it keeps the scene in half-float
  targets until the post passes ran, so bloom and tone see light brighter than
  white (8-bit targets on a GPU that cannot blend into half-float ones). An
  extension pass is left out when it is `optional`; any other stops the export
  (`HOST_RENDER_EXTENSIONS_UNSUPPORTED`) and the player
  (`NATIVE_RENDER_PASS_UNSUPPORTED`).
  A 3D world is drawn with at most two pixels to a point, and the composite pass
  brings it to the screen's size ([profiling](profiling.md#gpu-time-of-the-native-player)).
- **Known differences:** the native 2D path draws no depth, so `ao` and `fog`
  have no effect there.

Until 2026-11-14 the native post chain drew the image upside down and the
native clear colour was written as linear, which made backgrounds lighter than
Web's `#111827`. Both are fixed; native captures taken before then differ.

The hosts already shade some content differently, primitive meshes for
example, so their pixels are not identical. A pipeline change moves both the
same way. On `tests/render-pipeline-native` (2026-10-31, native still in 8-bit
targets), turning bloom off
scaled average brightness by 0.82 on Web (Chromium) and 0.75 on native
(RTX 5080). Exposure 0.4 with stronger bloom scaled it by 0.85 and 0.76.

Design and alternatives: ADR 0048, `docs/decisions/0048-declared-render-pipeline.md` in the source repository.

Checked by:

- `crates/unone-engine/tests/render_pipeline.rs`: declaration, `setPass` and the
  snapshot;
- `web/renderer/render-pipeline.test.mjs`: post chain parameters and the
  extension chain;
- the `tests/render-pipeline-project` fixture, whose exported Web player
  measurably changed bloom, an extension's tint and tone exposure at runtime in
  Chromium.
- the native player's pass gate test, plus `tests/render-pipeline-native`,
  captured in the native player and in Chromium (numbers above).
- `declared_post_passes_map_to_the_look_uniform_with_web_defaults` and the
  WGSL validation test in the native player; on 2026-11-14 AO, fog, grade,
  vignette and FXAA were captured on the same scene in the native player
  (RTX 5080, Vulkan) and the Web renderer (Chromium) and matched by eye.
