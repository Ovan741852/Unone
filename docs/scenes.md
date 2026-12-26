# Scenes and bundles

Use a loading screen between the menu and a level when each needs different pictures, sounds or data.
A scene here is a screen or place the game opens. The project's `main_scene` still describes its
entities, materials and particles in one file.

Also searched as: loading screen between menu and level, scene bundles, player.scenes.json, level transitions, preload the next scene.

## Choose what travels together

Put `player.scenes.json` beside `project.unone.json`. Keep only one loading plan. Remove
`player.image-assets.json` when switching to scenes. This example assumes the IDs are in the asset manifest.

```json
{
  "version": 1,
  "bundles": {
    "shared": ["texture://ui/atlas", "data://words/*"],
    "beach": ["texture://mesh/palm", "data://mesh/palm", "audio://wild"]
  },
  "scenes": {
    "menu": {"bundles": ["shared"], "next": ["race"]},
    "race": {"bundles": ["shared", "beach"], "next": ["menu"]}
  },
  "start": "menu",
  "loose": ["texture://cars/*", "data://cars/*"],
  "budget": {"max_bytes": 134217728, "max_entries": 256}
}
```

- Put things that arrive and leave together in a bundle. Share a small bundle across screens.
  Avoid one bundle with everything. The first scene would pay for every level and keep it in memory.
- Name declared `texture2d`, `audio` and `data` assets. A single final `*` expands a prefix in sorted
  ID order. Unknown names, empty matches and unknown fields fail export.
- Use `loose` for a choice made during play, such as the cars in this race. List the options here
  and pass only the chosen IDs to `open`. The player can stream individual pictures and request
  binary data. Give sounds a named bundle. The player's `streamable` list only accepts textures.
- `next` lists likely destinations in order. It does not limit where the game can go.
  Leave it out if the destination is hard to predict or memory is tight.

## Start the game

Copy `modules/scenes.luau` from the SDK into the game's `scripts/` next to the entry script.
Create one controller in `Game.start`. The first call to `open` should match `start`.
The module reads the resolved declaration from `data://unone/scenes`. The CLI reserves this ID.

```luau
local Scenes = require("./scenes")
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
   `patience=12`: the scene then opens after that many seconds with what is there. Check
   `api.assets.status(id).state` before you load deferred data in such a game.
4. Once open, the controller warms the next scenes one at a time. Use
   `scenes.prepare("race", {assets={"texture://cars/red"}})` to queue an extra choice.
   This does not enter the scene. Both calls also take `bundles={"shop"}`: whole bundles for this
   change alone, for what depends on a save. A returning player can then wait for what stands in
   front of him and get the rest once the scene is open. A slow connection can still leave work for the cover.

## Export and memory

With Node.js 24 on PATH, use the usual Web export, platform export or project prepare command.
The CLI runs the bundled Web validator automatically before sealing the files. No publisher
step is needed. Native exports use the existing release player. Both Web variants work.
The CLI writes `content/scenes.json` and the [group plan](web-image-assets.md#formal-image-preload-plans)
in `content/image-assets.json`. The same plan limits apply, including 128 groups.
Use PNG, JPEG, WebP or KTX2 pictures with readable headers.

The start bundles supply `image_start` in bundle order. Their pictures followed by the next
scenes' pictures supply `image_order`. Each list written in `player.presentation.json` wins,
even an empty list. The startup groups still require their pictures. No browser trials run.
The Web player's own loading screen waits for startup pictures and eager data. It starts audio
separately, so the game's cover may stay up for sound receipts after that screen leaves.

Data in a start bundle is available before `Game.start`. Other bundled or loose data uses
[on-demand delivery](data-assets.md) in the export. That API requires the `bytes` decoder.
Put JSON, text or custom loaders in a start bundle if you need them. Unlisted data keeps its
manifest settings. The CLI never rewrites the source manifest.

The export report gives file bytes by kind, estimated decoded picture bytes (width times height
times four) and a warning for each scene over budget. Allow room for the startup pictures the
player keeps, the active scene, loose choices and anything fetched ahead. A required startup
set over budget can prevent the player from starting. One owner can hold up to 4,096 selectors.
The host can report 128 changes per tick, so large sets take several ticks.

Leaving drops the controller's holds and releases deferred data outside the destination and its
next scenes. Drop your own references too. Other owners, startup resources and caches can still
keep files or decoded pixels. A return trip can reuse kept files. See
[keeping picture files](web-image-assets.md#keep-the-files-not-the-pixels).

## Web packs

Both Web exports group files to save requests. The page starts `content/packs/start.bin`
with the manifests. It contains production bytecode, eager data, `scenes.json`, the pictures
in `image_start` and the start bundles' sounds, in that order. Each file is usable as soon
as its bytes arrive. Other bundles get a pack each. Loose files and files shared by those
bundles stay single. No pack repeats a start file or holds just one file.

Four or more sounds that load automatically after the first frame travel in separate packs,
split after about 1 MiB. The first request for a file starts its pack. A sound needed right
away can travel alone. If a pack breaks, the player asks for missing files individually.
The Web player keeps up to 32 MiB of picture files by default and fetches ahead only through
`image_order`. Set `image_keep_bytes` or `image_ahead` in `player.presentation.json` to change this.

The phone app and the fallback path still need the original files. Each pack adds another
copy of its files to the package, plus a small index in `content/packs.json`. See `packs`
in `export.json` for the files and byte counts. Set `"packs": false` in `player.scenes.json`
to keep the old loading behaviour when package size matters more than request count.
Native exports always use single files.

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
