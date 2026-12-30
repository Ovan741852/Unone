# Scenes and bundles

Use a loading screen between the menu and a level when each needs different pictures, sounds or data.
A scene here is a screen or place the game opens. The project's `main_scene` still describes its
entities, materials and particles in one file.

Also searched as: loading screen between menu and level, scene bundles, player.scenes.json, level transitions, preload the next scene.

## Choose what travels together

| Where you list it | How it travels on Web | When it enters memory |
| --- | --- | --- |
| `loose` | One request per file | Pass chosen IDs in `assets` during play. |
| A scene's `fetch` | One background pack per bundle, split for large sets | Pass chosen IDs in `assets` during play. Downloading alone holds nothing. |
| A scene's `bundles` | Start or scene packs | The scene loads and holds the whole bundle. |

Put [`player.scenes.json`](scenes.schema.json) beside `project.unone.json`. Keep only one loading plan. Remove
`player.image-assets.json` when switching to scenes. This example assumes the IDs are in the asset manifest.

```json
{
  "version": 1,
  "bundles": {
    "shared": ["texture://ui/atlas", "data://words/*"],
    "beach": ["texture://mesh/palm", "data://mesh/palm", "audio://wild"],
    "cars": ["texture://cars/*", "data://cars/*"]
  },
  "scenes": {
    "menu": {"bundles": ["shared"], "next": ["race"], "fetch": ["cars"]},
    "race": {"bundles": ["shared", "beach"], "next": ["menu"]}
  },
  "start": "menu",
  "budget": {"max_bytes": 134217728, "max_entries": 256}
}
```

- Put things that arrive and leave together in a bundle. Share a small bundle across screens.
  Avoid one bundle with everything. The first scene would pay for every level and keep it in memory.
- Name declared `texture2d`, `audio` and `data` assets. A single final `*` expands a prefix in sorted
  ID order. Unknown names, empty matches and unknown fields fail export.
- Choose `loose` for rare choices where downloading the other options would waste bandwidth.
  For choices used across many races, list the bundle in `fetch` once. Its pictures and binary
  data are selectable without repeating them in `loose`. Sounds still need a named group.
  A different scene may list the same bundle in `bundles` to hold all of it.
- `next` lists likely destinations in order. It does not limit where the game can go.
  Leave it out if the destination is hard to predict or memory is tight.

## Start the game

Run `game --project . project modules scenes`. It puts the module into `scripts/unone/`, and every
`project prepare` keeps it up to date ([Shared modules](shared-modules.md)).
Create one controller in `Game.start`. The first call to `open` should match `start`.
The module reads the resolved declaration from `data://unone/scenes`. The CLI reserves this ID.

```luau
local Scenes = require("./unone/scenes")
local scenes
local Game = {}

function Game.start(api)
    scenes = Scenes.create(api, {
        enter = {
            menu = function() showMenu() end,
            race = function(o) setDriver(o.with) end,
        },
        build = {race = function() return buildNextPiece() end},
        cover = function(k, name) drawCurtain(k, name) end,
        close = 0.22, open = 0.28,
    })
    scenes.open("menu")
    scenes.update(0)
end

function Game.update(api, dt)
    if not scenes.busy() and api.input.wasPressed("Race") then
        scenes.open("race", {assets={"texture://cars/red", "data://cars/red"}, with="red"})
    end
    scenes.update(dt)
end

return Game
```

Supply the drawing and game functions above and bind `Race` to a button. The engine checkout
has a complete example in `examples/scenes`. Call `update` once per tick even when the game is
waiting. Ignore taps while `busy()` is true, apart from a cancel or retry control.

1. The first opening starts closed. The start scene shows at once, since the player's loading screen
   waited for its pictures. Any other first scene keeps the cover until its own assets are in.
   Later openings close over the current scene. The optional cover gets 0 for clear and 1 for
   closed. The default publishes a plain full-screen panel with `api.ui.setRoot` in place of
   your UI, so call `update` after your own `setRoot` and publish yours again when it clears. To keep
   your UI under the cover, set `cover=false` and add `scenes.curtain()` as the last child of your
   root. It returns a panel, or nil while the scene is clear.
2. `current()` stays on the old scene until the new one can enter. `coming()` names the destination
   until the cover clears. `status()` counts ready and total requests (one per group, loose
   picture or deferred data ID). A group waits for both its pictures and its sounds.
3. Behind the closed cover, `enter` runs once. Optional `build` runs once per tick until it returns
   true. Both receive the options passed to `open`. The cover then opens. Another `open` changes
   the destination, even during a wait. `close` and `open` in its options set the seconds for that
   change alone, such as a long sweep into a race and a quick one into the garage. Failed requests retry with increasing pauses. Show
   `status().error` for details. After 20 seconds `status().stuck` lets the game offer
   `scenes.open("menu")` or another way back. A game that can draw without a missing file may set
   `patience=12`: the scene then opens after that many seconds with what is there. It goes on asking
   for the rest while it is built and while it is open. A `build` that cannot do without a bundle
   returns false until `has("bundle")` is true. Check `api.assets.status(id).state` before you load
   deferred data in such a game.
   For a cover that says how far it is: `shut()` gives the seconds since it closed over
   everything, nil until then (keep it closed for at least 0.2, a shorter one only flickers), `status().share` how much is there from 0
   to 1, and `status().since` the seconds since something last arrived.
   `Scenes.planned(api, function() return require("./source") end)` returns the exported plan and
   true, or your own plan and false in a run from the sources. Pass that one to `create` as its
   third argument.
4. Once open, the controller warms the next scenes one at a time. Use
   `scenes.prepare("race", {assets={"texture://cars/red"}})` to queue an extra choice.
   This does not enter the scene. Both calls also take `bundles={"shop"}`: whole bundles for this
   change alone, for what depends on a save. A returning player can then wait for what stands in
   front of him and get the rest once the scene is open. A slow connection can still leave work for the cover.
5. Once the scene is open, the controller tells the player about its `fetch` list. Call
   `scenes.fetch({bundles={"cars"}})` to make that choice from a save or at a better moment.
   The player starts when the line has been quiet for a moment, so scenes warmed by `next` come
   first, and it goes on during play. The hint never adds work to `status()`.
   Nothing calls `assets.request`, creates an owner or decodes a picture until something needs it.

## Export and memory

With Node.js 24 on PATH, use the usual Web export, platform export or project prepare command.
The CLI runs the bundled Web validator automatically before sealing the files. No publisher
step is needed. Native exports use the existing release player. Both Web variants work.
The CLI writes `content/scenes.json` and the [group plan](web-image-assets.md#formal-image-preload-plans)
in `content/image-assets.json`. The same plan limits apply, including 128 groups.
Use PNG, JPEG, WebP or KTX2 pictures with readable headers.

The start bundles supply `image_start` in bundle order. Their pictures followed by the next
scenes' pictures supply `image_order`. The export derives both. Written by hand in
`player.presentation.json` they fail with `LOAD_ORDER_REMOVED`. No browser trials run.
The Web player's own loading screen waits for startup pictures and eager data. It starts audio
separately, so the game's cover may stay up for sound receipts after that screen leaves.

Data in a start bundle is available before `Game.start`. Other bundled or loose data uses
[on-demand delivery](data-assets.md) in the export. That API requires the `bytes` decoder.
Put JSON, text or custom loaders in a start bundle if you need them. Unlisted data keeps its
manifest settings. The CLI never rewrites the source manifest.

The export report gives file bytes by kind, estimated decoded picture bytes (width times height
times four) and a warning for each scene over budget. Allow room for the startup pictures the
player keeps, the active scene, individual choices and scenes warmed by `next`. A required startup
set over budget can prevent the player from starting. One owner can hold up to 4,096 selectors.
The host can report 128 changes per tick, so large sets take several ticks.

Leaving drops the controller's holds and releases deferred data outside the destination and its
next scenes. Drop your own references too. Other owners, startup resources and caches can still
keep files or decoded pixels. A return trip can reuse kept files. See
[keeping picture files](web-image-assets.md#keep-the-files-not-the-pixels).

## Suggestions

Also searched as: scene advice, scene too heavy, SCENE_ADVICE, 場景建議.

The export looks at the declaration and prints what you may want to change, as `[Info] SCENE_ADVICE`.
The report has the same rows under `scene_advice`. Nothing changes by itself.

- `heaviest_scene`: the scene with the most picture memory and its three largest pictures, from 64 MB up.
- `in_no_scene`: pictures in no bundle and not in `loose`. They load when first drawn. No scene waits
  for them or lets go of them. Vector pictures are left out, since a bundle cannot hold them.

A play tells more, such as what a scene holds without drawing it or where players go next. It says nothing about
pictures that the game fetches behind a scene on purpose (`next`, `scenes.prepare`). It can also draft this file for a game that has none. See [play once](web-image-assets.md#play-once-and-get-suggestions).

## Web packs

Both Web exports group files to save requests. The page starts `content/packs/start.bin`
with the manifests. It contains production bytecode, eager data, `scenes.json`, the pictures
in `image_start` and the start bundles' sounds, in that order. Each file is usable as soon
as its bytes arrive. Other held bundles get their files next. Loose files
and files shared between held bundles normally stay single. A fetch list does not turn
another bundle's private files into shared files. It uses existing packs for overlaps and
packs the remaining physical files once, splitting after about 4 MiB at a file boundary.
A background part can contain a single file, including a large final file.

The Web player starts one low-priority part at a time, after 0.3 seconds without other downloads.
Hidden or offline pages defer new parts. Before a background part starts, an immediate
request goes straight to the individual file. The bundle of a scene starts at once instead, since
whoever opens the scene needs all of it. Call `scenes.fetch` for such a bundle as you ask for its first
file and the page keeps the whole bundle, so a file read twice is downloaded once. During transfer an urgent request can race
the stream after half a second (three seconds for an ordinary pack). Complete files survive a broken stream. Ask again to retry
the pack, or request a missing member normally. No download result goes back to the simulation.

The player keeps complete background files as Blobs, which the browser can store on disk.
Every read gets a fresh response, even after releasing the picture or deferred data.
The oldest arrivals leave first above 64 MiB. Set `fetch_keep_bytes` in `player.presentation.json`
to change this limit (0 disables background downloads, maximum 256 MiB). Evicted files can
still load individually. The picture file cache and decoded picture budget are separate.
See `export.json` under `fetch` for each declared download's file count, bytes and KB (1024 bytes).
Overlapping hints can name the same pack. Inspect `window.unonePlayerPerformance.snapshot().packs.fetch`
for retained files, bytes and each part's state. These diagnostics are only on the player.

Four or more sounds that load automatically after the first frame travel in separate packs,
split after about 1 MiB. The first request for a file starts its pack. A sound needed right
away can travel alone. If a pack breaks, the player asks for missing files individually.
The Web player keeps up to 32 MiB of picture files by default and fetches ahead only through
`image_order`. Set `image_keep_bytes` or `image_ahead` in `player.presentation.json` to change this.

The phone app and the fallback path still need the original files. Each pack adds another
copy of its files to the package, plus a small index in `content/packs.json`. See `packs`
in `export.json` for the files and byte counts. Set `"packs": false` in `player.scenes.json`
to keep the old loading behaviour when package size matters more than request count.
Native and App players ignore download hints and use local files. Without packs or on a host
without the hint API, selected files still load on demand. Existing copies of `scenes.luau` can
read the generated list of individual choices. Copy the new module and use an updated Web
runtime to enable background hints.

## Source runs and replays

`game run`, tests and source previews see the original manifest. They do not get the generated
data asset or the exported group registry. Pass a table as the third argument to `create`
(or as `declaration` in its options). Use expanded IDs, the same bundles, scenes and start,
and a `deferred` array of just the data IDs marked on demand in the source manifest.
Use `deferred={}` if all are eager. Supply `data` with all managed data IDs if they do not
use the `data://` prefix. The example shows the fallback. Unsupported groups count as ready.
Deferred data still waits for the host.

Holds and receipts live outside World. Use them for presentation only. UI published with
`setRoot` is part of the normal snapshot, as are changes your callbacks make. Replay with
the same recorded inputs and receipts. Keep simulation rules independent of loading time.
