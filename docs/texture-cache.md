# Which images the GPU keeps

There is no limit on what a scene shows. An image on screen stays in GPU memory, whatever it
costs: the frame needs it, and only a smaller file makes it cost less. The
renderer chooses only what to keep of the images that are *not* on screen, so that
they need no second upload (2 to 12 ms each) when they come back. One optional setting in
`player.presentation.json` says how much memory that may take:

```json
"texture_cache": {"max_idle_bytes": 67108864}
```

Left out, it is 64 MiB. It is 0 to 1 GiB; 0 keeps only what is on screen. When the
images off screen take more, the ones unused longest go, until they fit. Nothing goes
by age or by count, and a scene that shows 100 MB at once still keeps the full 64 MiB
beside it.

**Most games leave it out.** Raise it when the development player warns
`IMAGES_LOADED_AGAIN`: images were dropped and needed again within seconds. Lower it
for devices with little memory. It cannot lower what a scene shows at once; only
smaller or fewer images do that
([which images are larger than they are drawn](#which-images-are-larger-than-they-are-drawn)).

The official Web renderer only: custom renderers and native wgpu refuse the setting
instead of ignoring it. Until 2026-12 it was `max_bytes`, `max_entries`, `idle_frames`
and `idle_overrides`, and images on screen counted; those names are refused with a message
that says so. Delete them.

## Three limits with different jobs

| Setting | What it limits | Too low | Too high |
| --- | --- | --- | --- |
| `texture_cache.max_idle_bytes` in `player.presentation.json` | GPU copies of images that are not on screen | They are uploaded again when they return | Memory |
| `budget` in [`player.image-assets.json`](web-image-assets.md) | Decoded images that held image groups keep ready, and GPU images that [sprite resources](sprite-resources.md) hold at once | A group or a prepared sprite is refused, with an error | Memory |
| `ui_text_atlas_size` in `player.presentation.json` | One page of drawn text | More pages | Memory: 2048 is 16 MB a page |

The same picture can count in the first two, since a decoded copy and a GPU copy are
separate memory.

## What counts as on screen

- A sprite, mesh, terrain or interface image of the current frame.
- A sprite resource a game holds (`prepare`) and has not released. Released, it goes
  at once, unless an ordinary sprite also drew it.
- An image used by a mesh, heightfield or projected geometry, until that geometry goes.

Everything else that has been drawn is idle. An interface image and a sprite of one
file are two GPU images, sampled differently, and each is idle or not by itself.
Shader variants of one image share its GPU copy. The compiled programs of sprites that
are not drawn are kept too, at most 256 of them: they cost time to make, not memory.

Dropping an image also ends the renderer's hold on its decoded pixels; the image broker
may keep those under its own limit. An image that failed to load is tried again once it
has not been used for 600 frames. Context loss drops everything idle and uploads what is
on screen again. A load that finishes after its image was dropped, or after a reset,
is thrown away.

## Reading it

`renderer.metrics().texture_cache`, also in the player's performance record:

| Field | Meaning |
| --- | --- |
| `entries`, `decoded_texture_bytes_estimate` | Everything held |
| `pinned_bytes_estimate` | On screen or held by the game |
| `idle_bytes_estimate` | The rest, which `max_idle_bytes` limits |
| `evicted`, `released_bytes_estimate` | Dropped since the start |
| `reloaded`, `reloaded_bytes_estimate` | Dropped and needed again within 600 frames: what a larger limit would have saved |
| `policy`, `policy_source` | The limit in force, and whether the project set it |

Bytes are estimates, width x height x 4 and mipmaps, without driver overhead, encoded
files, the browser's decoded copies, text atlases, data textures and render targets.

## Which images are larger than they are drawn

An image far larger than it is ever drawn costs memory for pixels nobody sees. A
development player measures this by itself and names the images to fix: see
[images that waste memory](development-player.md#images-that-waste-memory). On any
official Web page `window.unonePlayerImageFit` measures it on request; nothing
runs until `start()`:

```js
unonePlayerImageFit.start();        // then play the scene for several seconds
const fit = unonePlayerImageFit.report();
unonePlayerImageFit.stop();
```

It looks at one frame in ten (`start({every})` for another rate) and, for every image on screen, compares its pixels
with the physical pixels it covers. `report()` returns

- `cache`: `max_idle_bytes`, what is on screen (`in_use_bytes_estimate`) and off it
  (`idle_bytes_estimate`), `entries`, `evicted`, `reloaded` and
  `reloaded_bytes_estimate` as above.
- `held_bytes_estimate` and `fitted_bytes_estimate`: the measured images as they
  are, and as they would be if none were larger than drawn.
- `images`, most memory first: `id`, `bytes`, `copies`, `width`, `height`,
  the largest size it was drawn at (`drawn_width`, `drawn_height`), `larger_by`
  (per side; 4 means sixteen times the pixels needed), `seen_frames` (measured
  frames it was on screen) and `drawn_in`.

Three findings and what each asks for:

- **`larger_by` well above 2**: resize the file. Read the size over every scene
  that uses the image, including its closest camera, before choosing the new one.
- **`copies` above 1**: one image has a GPU texture per way it is sampled. A UI
  image is linear and premultiplied, a sprite is nearest, a mesh follows its
  material's filter, so the same image as a sprite and on a mesh is stored twice.
  Draw it one way, and release a sprite resource that was only held to learn
  that the image had loaded.
- **Neither, and `in_use_bytes_estimate` is still high**: the scene really shows that
  much. A 3200x1664 map picture is 20 MB and a full-screen 1920x1080 layer 8 MB, so
  show fewer layers, or smaller ones that repeat. No setting changes it.

A player draws at up to twice the page's size on a high-density screen, so
`larger_by: 2` on an ordinary one is no waste.

`through_shader: true` marks an image sampled by custom shader code that may
scale or repeat it; its `larger_by` is a hint to look, not a measurement.
`larger_by: null` is an image the cache holds that was not seen on screen while
measuring. All byte counts are the estimates described above.

Share atlases and retire entities that are no longer used: both lower what a frame holds.
