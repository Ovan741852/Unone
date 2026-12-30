# Native particle effects

Native particles are deterministic, fixed-60-Hz visual effects authored as scene data. The engine owns reusable emission and rendering primitives; Luau owns gameplay decisions such as when to cast, which target is hit, whether a buff is active, and when a trail should follow or finish.

This is the default path for AI-authored exhaust, sparks, explosions, smoke,
trails and auras. "Native" means built into Unone: both official Web and native
wgpu players render these effects. A game does not need an external Effekseer
asset, a custom renderer or direct GPU calls to use them. Keep `systems.particle`
enabled; disabling it removes this capability rather than selecting another
visual-effects backend.

Discover the current API contract before writing Luau:

```powershell
game --project <game-root> --json api search "explosion"
game --project <game-root> --json api search "particle"
game --project <game-root> --json api describe particle.play
game --project <game-root> --json api describe particle.play_batch
```

`scene.json` declares `particle_effects: {name: definition}`. The generated [particle schema](particle.schema.json) documents every accepted field. Unknown fields and invalid values fail before the definition is installed. The seeded [spark fixture](../tests/fixtures/spark.particle.json) shows the compatible v1 baseline.

```luau
local handle = api.particle.play("phoenix_fan", origin, 42)
api.particle.move(handle, troop.position) -- future births follow; old particles stay behind (unless "space": "local")
api.particle.finish(handle)              -- taper the trail; existing particles fade out
api.particle.stop(handle)                -- cancel the instance immediately
```

Definitions support per-emitter start delays for staged effects; point, box, sphere, ring (3D ground), circle and circle-edge (2D screen plane) birth shapes, squashed per axis by `emission_scale`; vector, cone, and radial velocity; gravity; eased size and RGBA interpolation or multi-key size and colour curves; drag; orbit around the emitter; per-particle size, rotation, spin and lifetime randomness; rotation aligned to velocity; start/end rotation plus angular velocity; noise turbulence; erosion (dissolve) over life; looping emitters for persistent effects; a uniform scale, a turn and a colour per play; local-space emitters whose live particles follow the moving origin; effects drawn over the UI; and soft-circle, diamond, ring, or streak sprites, or a painted image per emitter (`texture`), optionally a flipbook whose cells can cross-fade. This covers the reusable visual building blocks for cast cues, projectile fans, impacts, fire/poison clouds, trails, persistent auras, and death bursts. A game composes cast/channel/release timing, buff rules, collisions, elemental reactions, damage, and target selection in Luau.

The native WGPU renderer uses a 96-byte instance record (the extra 32 bytes carry erosion, frame blending and the next flipbook cell), depth-sorts alpha particles and draws them in that order, joining only adjacent particles with the same image into one draw; additive particles group by image. The web Three renderer pools instanced quads by sprite or image/blend/alpha and never creates an individual Sprite or material per particle; particles that erode or cross-fade cells draw from the whole image with per-instance cell and effect attributes, so every cell of one image shares a draw. Both renderers draw the same four procedural silhouettes, image particles with flipbook cells, and particle rotation (the silhouette turns with the particle). Emission stays deterministic and seekable. Bloom remains a presentation-layer post-process option; AO is still part of the renderer configuration rather than particle data.

## Image particles

Set an emitter's `texture` to a `texture2d` asset id from the project's asset manifest to draw that image for every particle: hearts, confetti, sweat drops, leaves, coins, painted smoke. The particle colour multiplies the image, so `[1,1,1,a]` keeps the painted colours and the alpha fades it; `size` is the image height and the width follows its aspect ratio; rotation and every motion field work as for shapes. Use non-additive blending for painted images (additive washes light colours toward white) and keep additive for glows.

```json
{"id": "hearts", "count": 6, "interval_frames": 1, "lifetime_frames": 50, "emission_shape": "point",
 "velocity_mode": "cone", "direction": {"x": 0, "y": 1, "z": 0}, "cone_angle_degrees": 40, "speed_min": 50, "speed_max": 90,
 "size_start": 20, "size_end": 30, "size_easing": "ease_out", "color_start": [1, 1, 1, 1], "color_end": [1, 1, 1, 0],
 "sprite_shape": "diamond", "texture": "asset://game/fx-heart"}
```

Image particles are scene asset references: `game assets inspect` reports a missing id as `ASSET_REFERENCE_MISSING`, packaging keeps the image, and the official web player loads it in the background right after READY (a `startup` group in the image plan makes it ready before READY). Both official players draw them (web Three and native wgpu) and leave the particles out until their image is there; the frame says `world_assets_pending` meanwhile.

## Motion, curves and variety

All of these are optional emitter fields, off by default and omitted from JSON when off, and every one is closed-form, so sampling stays seeded and seekable.

- `drag` (per second, 0..1000): velocity decays by e^(-drag·t) under gravity, so fast launches settle: confetti, dust, sparks.
- `orbit_velocity` (radians per second) and `orbit_axis` (default +Z, the screen plane of a 2D scene): each particle's whole path turns around the emitter origin: dizzy stars, swirling motes.
- `size_keys` / `color_keys`: 2-8 keys `{ "t": 0..1, "size": n }` or `{ "t": 0..1, "color": [r,g,b,a] }` with increasing `t`, linear between keys and held beyond the ends. They replace the start/end pair and its easing, so an effect can fade in, hold and fade out, or pop up and shrink.
- `size_random` (0..1, a fraction), `rotation_random` (radians), `angular_velocity_random` (radians per second) and `lifetime_random_frames` (below `lifetime_frames`): each particle varies by up to that amount, from its own seeded random value.
- `align_to_velocity`: the rotation follows the direction of travel in the XY plane (drag, gravity and orbit included); the rotation fields add to it. Use it for streaks, sparks and falling drops.
- `texture_frames` (image particles): `{ "columns": c, "rows": r, "first": k?, "count": n?, "fps": f, "random_start": bool, "hold": bool? }` reads equal cells left to right, top to bottom. `first` (default 0, the top left cell) is the first one used and `count` counts from there, to the last cell when left out, so one sheet holds the pictures of every effect; `first` + `count` must fit the sheet (`PARTICLE_FRAMES_INVALID`). `fps` 0 plays the frames once over each particle's life; otherwise they loop at that rate. `random_start` alone still plays them, from a random one on. `"hold": true` shows one cell for the whole life: `first`, or with `random_start` a random one of the frames. It cannot be combined with `fps` or `blend`. Snapshots carry the cell as `uv` (u, v, width, height from the top left) and the cell's aspect ratio sizes the particle.

```json
{"id": "confetti", "count": 20, "interval_frames": 1, "lifetime_frames": 90, "lifetime_random_frames": 30,
 "velocity_mode": "vector", "velocity_min": {"x": -180, "y": 240, "z": 0}, "velocity_max": {"x": 180, "y": 380, "z": 0},
 "gravity": {"x": 0, "y": -420, "z": 0}, "drag": 1.6, "size_start": 12, "size_end": 12, "size_random": 0.3,
 "rotation_random": 3.14, "angular_velocity": 6, "angular_velocity_random": 4,
 "color_keys": [{"t": 0, "color": [1, 1, 1, 1]}, {"t": 0.7, "color": [1, 1, 1, 1]}, {"t": 1, "color": [1, 1, 1, 0]}],
 "sprite_shape": "diamond", "texture": "asset://game/confetti"}
```

## Persistent, sized and 2D effects

Auras, smoke and fields that stay on for a whole fight are common enough that the engine covers them directly:

- `"loop": true` on the definition keeps every emitter going until `particle.finish` (the existing particles fade) or `particle.stop`. `duration_frames` is then unused, and the budget is what can be alive at once: count x lifetime / interval per emitter, at most 1,024. The sampler only walks births that can still be alive, so a loop costs the same after an hour as after a second.
- `api.particle.play(effect, origin, seed, {scale = n})` (and `play_batch`) sizes one play uniformly, 0.001..1000: birth offsets, velocities, gravity, turbulence and particle sizes scale together about the origin. One definition then serves an aura whose radius comes from a stat.
- `api.particle.play(effect, origin, seed, {rotation = r})` (and `play_batch`) turns one play about +Z by `r` radians, anticlockwise in the screen plane: birth offsets (after `emission_scale`), launch velocities, the orbit axis, turbulence's sample point and particle rotation turn together, while gravity stays in world space so a turned spray still falls. A particle with `align_to_velocity` follows its turned flight. One cone or line definition then serves every direction: blood thrown away from a cut, a wave of blade qi along any aim, a trail behind it.
- `api.particle.play(effect, origin, seed, {tint = {r = r, g = g, b = b}})` (and `play_batch`) multiplies the colour of every particle of one play, 0..1 per channel, alpha unchanged. Author the effect in white and light greys, and one definition serves fire, ice and poison.
- `"space": "local"` on an emitter carries its live particles with the origin `particle.move` sets (a local simulation space), so a heal glow, a buff aura or a burst on a running character stays on the character instead of smearing behind it. The default `"world"` leaves each particle where it was born, which is what trails and dust want. Call `particle.move` every frame the owner moves.
- `emission_shape: "circle"` fills a disc of `emission_radius` in the XY plane, evenly over its area; `"circle_edge"` is its rim. `"ring"` stays the 3D ground circle (XZ). `emission_scale` multiplies every birth offset per axis after the shape, so `{"x": 1, "y": 0.82, "z": 1}` flattens a circle into the ellipse of a top-down 2D ground and a sphere into a lens.
- Without a 3D camera a particle stands among the sprites, runtime meshes and effects by its height: `z` is a layer over 1,000, as a sprite's depth is, and the particle is painted after everything of the highest layer that `z` reaches, additive ones last. `z = 0.4` lies over layers up to 400, `z = 0` over layer 0 only; a fading particle keeps its place. The height is that of the play (`play`, `move`): what an emitter adds in `z`, such as a sphere's depth or an orbit about a tilted axis, moves nothing there, so an orbit tilted by `orbit_axis` is an ellipse in front of what it circles. Both official players follow this rule.

```json
{"version": 1, "duration_frames": 60, "loop": true, "emitters": [
 {"id": "smoke", "count": 3, "interval_frames": 5, "lifetime_frames": 160, "emission_shape": "circle", "emission_radius": 1,
  "emission_scale": {"x": 1, "y": 0.82, "z": 1}, "velocity_min": {"x": -0.2, "y": 0, "z": 0}, "velocity_max": {"x": 0.2, "y": 0.25, "z": 0},
  "noise_strength": {"x": 0.4, "y": 0.3, "z": 0}, "noise_frequency": 0.8, "noise_speed": 0.6,
  "size_start": 0.8, "size_end": 1.8, "color_start": [0.3, 0.06, 0.62, 0.5], "color_end": [0.3, 0.06, 0.62, 0],
  "texture": "texture://game/smoke-puff", "erosion_keys": [{"t": 0, "threshold": 0}, {"t": 1, "threshold": 0.85}], "erosion_softness": 0.3}]}
```

## Particles over the UI

`"layer": "overlay"` on a definition draws the effect above the whole UI: bursts on the cards, tiles and buttons of a game whose board is UI. The default, `"world"`, is left out of the JSON.

```json
"element_burst": {"version": 1, "duration_frames": 1, "layer": "overlay", "emitters": [
 {"id": "glow", "count": 1, "interval_frames": 1, "lifetime_frames": 14, "emission_shape": "point", "size_start": 6, "size_end": 22,
  "size_easing": "ease_out", "color_start": [1, 1, 1, 0.9], "color_end": [1, 1, 1, 0], "additive": true,
  "texture": "texture://game/fx", "texture_frames": {"columns": 4, "rows": 4, "first": 0, "count": 1, "hold": true}},
 {"id": "shards", "count": 14, "interval_frames": 1, "lifetime_frames": 34, "emission_shape": "circle", "emission_radius": 2,
  "velocity_mode": "radial", "speed_min": 18, "speed_max": 46, "gravity": {"x": 0, "y": -70, "z": 0}, "rotation_random": 3.14,
  "size_start": 3.4, "size_end": 1.2, "color_start": [1, 1, 1, 1], "color_end": [1, 1, 1, 0],
  "texture": "texture://game/fx", "texture_frames": {"columns": 4, "rows": 4, "first": 4, "count": 4, "random_start": true, "hold": true}}]}
```

```luau
-- The middle of a UI rect in stage units: y is the same percentage, x is one of the height as well.
local aspect = api.ui.getViewport().aspect
local at = {x = (rect.x + rect.width / 2) * aspect, y = rect.y + rect.height / 2, z = 0}
api.particle.play("element_burst", at, seed, {tint = {r = 1, g = 0.45, b = 0.15}})
```

- **Units are stage units**: 1 is 1 % of the stage's height on both axes, so shapes stay round on every screen. The origin is the stage's bottom left corner, x runs right to 100 x aspect and y runs up to 100. The stage is the rectangle UI rects are percentages of: the whole surface, notches and rounded corners included (`safeBounds` of `api.ui.getViewport()` leaves them out). Every field and option works in them: sizes, velocities, gravity, birth shapes, noise, `scale`, `rotation`, `particle.move` and `"space": "local"`. z is ignored.
- Cameras, post-processing, bloom, `world_visible` and the render pipeline's passes do not touch it. It covers popups and transition curtains too: stop or finish what should not show there.
- On the Web the first picture does not wait for these effects: they join about a quarter of a second after it, once the browser has linked their program. Do not let a first page depend on one.
- **Order**: plays in the order they were made, in each its emitters in authored order (a `play_batch` is one play: emitter 1 at every origin, then emitter 2), in each its particles by birth. A later one covers an earlier one, additive or not. In `world.particles` they stand after the world's particles, in that order, with `"layer": "overlay"`.
- **Colours are display values**, as a UI tint is: a white particle shows the colours an `image` node shows of the same picture, and `[1, 0.5, 0, 1]` is the CSS colour. The world's particle colours are linear light, so the same numbers look lighter there.
- Images are sampled smoothly, without mipmaps: author cells near the size they are drawn at. A cell never shows its neighbour's rim, so a sheet needs no gutters.
- The images of a scene's overlay effects go to the GPU with the scene, one a frame, and stay there while the scene declares the effects. With `load_all_first` they are there before READY; else a burst in the first moments may draw `sprite_shape`.

On the web the overlay is one instanced draw, filled straight from the engine's rows: a new draw starts only when a ninth image is needed. The native player draws neighbours with one image and one blend together; it blends in linear light, as it does its UI, so half-transparent, additive and tinted particles differ slightly there from the web. A custom renderer finds the overlay in `world.particles` and draws it itself. The WebGPU backend refuses it (`PARTICLE_OVERLAY_BACKEND_UNSUPPORTED`).

## Turbulence, erosion and blended flipbooks

- `noise_strength` (per axis, world units), `noise_frequency` (noise cells per world unit, default 1) and `noise_speed` (how fast the field changes, default 1): each particle drifts through a smooth 3D value-noise field sampled where it was born, starting from zero at birth and staying within about the strength. Neighbours move together, so smoke and dust swirl instead of scattering. Leave an axis at 0 to keep it still (z in a 2D scene). It is closed form like every other field, so sampling stays seeded and seekable.
- `erosion_keys` (2-8 `{ "t": 0..1, "threshold": 0..1 }`) and `erosion_softness` (0.001..1, default 0.15): dissolve. The alpha of the image (or shape) below the threshold is eaten away, `alpha * smoothstep(threshold, threshold + softness, alpha)`, so smoke tears apart from its thin parts instead of fading evenly. Paint the structure you want to tear into the image's alpha. Snapshots carry `erosion: [threshold, softness]`.
- `texture_frames.blend`: cross-fade each flipbook cell into the next instead of stepping, so a sheet of a few cells plays smoothly. Snapshots carry `uv_next` and `frame_blend` (0..1). A sheet played once over life holds its last cell; one played at `fps` loops.

Both official renderers draw these: the native shader samples the cell and the next one and erodes in the fragment stage; the web renderer moves such particles onto its per-instance effect path.

## Budgets

Each definition is limited to 1,024 births per play (or alive at once, for a loop). How much the world holds at once is the project's choice, declared in `project.unone.json` and read when the game loads, so a change needs a restart:

```json
"particles": { "max_handles": 256, "max_particles": 6144 }
```

- `max_handles`: plays alive together. A play, or a batch, has one handle until its `duration_frames` and longest particle lifetime have passed, or it is stopped. 64 when left out.
- `max_particles`: births reserved together. A play reserves every birth it can make for as long as it has its handle, so 200 plays of a 24-birth effect need 4,800 here as well as 200 handles. 4,096 when left out.

Cost follows the particles alive, and `max_particles` is the most there can be: to make a slow frame faster, author fewer births or lower it; handles alone cost little. A play that does not fit is a Luau error, `PARTICLE_CAPACITY`, naming the limit that is full: `pcall` it, or read `api.particle.stats()` first, which has both limits and their use.

Coordinates, colors, speed and size are validated. `finish` releases reservations after already-born particles reach their authored lifetime. `stop` releases immediately. `play_batch` remains intended for many static origins under one handle.

Run `game particle --file tests/fixtures/spark.particle.json --frame 15 --seed 42 --json` for deterministic sampling. `/web/particle-lab/` provides exact-frame preview and visual presets for common effect shapes. Scene definitions work in the official browser and native wgpu players, including the NativeActivity Android path. The older Canvas/JNI Android smoke host does not render these particles; it is a separate adapter.

Particle Lab presets are starting points for declarations, not separate gameplay
implementations. Copy the selected definition into the game's `particle_effects`,
then control effect timing and lifecycle through `api.particle.*`. Use a fixed
seed/frame to compare edits, and finally validate the result in the exported
official player. Bloom and custom shader resources belong to the engine's
presentation interface; they do not require replacing its renderer.
