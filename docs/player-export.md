# Player build and single-game export

For consumers without the Rust checkout, use the portable Core SDK and
`game --sdk <SDK> export web --output <empty directory>`; it selects a player from the
SDK, like `game export platform --target web`. The commands below that build a
player are publisher/source development workflows.

The default export is production. Use `-Player -Development` when building and
`export web --development` when exporting to include the shared AI/human tools.
See [development player and native tools](development-player.md) for the variant
contract, Lua registrations and native companion panel.

The official Web player uses the fixed shared presentation policy in
`web/shared/presentation-policy.mjs`: authored animation and startup transitions
remain enabled regardless of Windows/browser system motion preferences. It does
not replace `matchMedia` or change the operating system's settings. WebGPU,
WebGL and the optional precreated desynchronized WebGL context initially request
`powerPreference: "high-performance"`. This is a GPU selection hint; the browser,
driver and OS still control the adapter and scheduling. The policy does not raise
DPR or worker/memory budgets, change visibility pause behavior, enable authored
effects that were disabled, or override the platform's audio controls. Refresh
the official Web host/export to include this policy; the change needs no new WASM.

The player is a separate Cargo workspace at `crates/unone-player` to prevent
workspace feature unification with the CLI. It depends on `unone-engine` with
default features disabled. A compile-time assertion rejects an engine built with
`dev-tools`. Schema generation, asset/bundle authoring, verification, MCP-facing
sessions and script reload are unavailable in that build. The Web bridge shares
input, save, viewport, ticking and observation with the developer host.

Shipped players seed `api.random` per session. The official Web player draws a
fresh 64-bit seed on every load and restart and publishes it as
`document.body.dataset.playerSeed`; open the page with `?seed=<u64>` to reproduce a
reported session. The native player does the same for interactive play and writes
the seed to its report (`measurement.seed`); `--seed` overrides it. Native tool runs
(replay, headless, `--frames`/`--seconds` measurement, capture) and development
hosts keep the fixed seed 42 unless one is given, so digests stay comparable.

Shipped players also persist `api.save`. The Web player keeps the payload in
`localStorage`; the native player keeps it in one JSON file, per user on Windows
(`%APPDATA%/Unone/<project name>/save.json`) and in the activity's internal data
directory on Android (`save.json`, removed with the app). Other desktops use
`$XDG_DATA_HOME` (or `~/.local/share`)`/Unone/<project name>/save.json`. Project
name characters that are not portable in a path (`% < > : " / \ | ? *`, controls,
a trailing dot or space, device names such as `CON`) are written as `%XX`.
The Web player borrows the save's encoded bytes from the core when they change and
writes that text as is; it parses the JSON (and freezes it) only if something reads
the snapshot's `save_payload`, so a large save costs a copy and a write, not a parse.
Both players restore the payload before `Game.start` and write it again only when
the committed encoding changes: after `Game.start` and after each successful tick,
never on every frame. Native writes a synced `save.json.tmp` sibling and renames it
over the file, so an interrupted write leaves the previous or the new save. A save
that cannot be read or is not JSON stops startup with `NATIVE_SAVE_READ_FAILED` or
`NATIVE_SAVE_CORRUPT` and leaves the file untouched; the player never starts fresh
silently. An absent file means no save. The native report's `save` object records
the path, its source, whether a save was restored and how many writes happened;
`--describe` declares the contract under `save`.

### Joining a page to the player

A package that needs its own code around the Web player (accounts, cloud saves, sharing, analytics)
replaces `web/player/host.js`. Do not search and replace inside `web/player/main.js`: the SDK joins the
player's scripts, so their text is not a contract. The file is one module; every export is optional:

| Export | When |
| --- | --- |
| `saveKey` | The `localStorage` key of the save, in place of one made from the path and the project's name. |
| `restore(text)` | Before `Game.start`. Gets the stored text or `null` and returns the save to begin with as JSON text or `null`, or a promise of it. |
| `page()` | Before `Game.start`. Returns what the site knows better than the player's own look at the browser: `{lang, can}`, or a promise of it. See [Host data](host-data.md#what-a-game-hears-at-its-start). |
| `update(observations)` | After every accepted state of the game, before it is drawn. |
| `actions(hostActions)` | Once. Returns the host actions the player uses, wrapped or as they came. |
| `assetUrl(asset)` | Before a picture or a model's picture is fetched. Returns its address in place of `content/<source>`, or a promise of it. Leave such files out of `content/packs/`: a file in a pack is not asked for. |
| `drawn()` | After every drawn frame. |

```js
export const saveKey='my-game:save';
export {restore, page, update} from '../../bridge.js';
```

### Opening a game ahead of its player

A site shows a game's page before anybody presses play, and that time is enough to open the game. It loads
the export in a covered frame and sets `window.unoneHold`, a promise, before `web/player/main.js` runs. The
player then does all of its start (runtime, `Game.start`, shaders, the first picture), sets
`document.body.dataset.playerPrepared` and waits. When the promise resolves the game goes on from there: its
clock, input and sounds begin only now, and the size of the page is read again. A hold that never resolves
costs nothing but the memory; remove the frame when the visitor leaves.

An export says that it can do this with `<meta name="unone-hold" content="1">`.

For the game this means that `Game.start` may run minutes before the first `Game.update`. Ask for what the
first screen does not show in `update`, not in `start`, so that a visitor who never plays does not download it.

Native tool runs neither read nor write the save, so replays and measurements
cannot depend on earlier play: `--input-sequence`, `--headless`, `--frames N>0`,
`--seconds S>0`, `--freeze-simulation`, `--prewarm-ticks N>0` and `--capture-dir`
report `save.enabled: false` with a `disabled_reason`. `--save <path>` selects an
explicit file and enables persistence for headless and bounded test runs; under
`--input-sequence` the run starts from that file and never writes it. Projects that
disable the `save` system persist nothing on either player.

Production Web players and interactive native play keep a game running through
an over-budget UI frame or an occasional `Game.update` error; development
players, native tool runs and every CLI run fail fast. See
[runtime errors](#runtime-errors).

`player.presentation.json` includes the **web-wasm** overlay (bloom, worker backend,
interpolation) and shared UI/font settings, including the [startup screen](#startup-screen). Native wgpu packages the UI/font
settings and fails closed on web-only keys. Host identities and capability tables live in `game sdk inspect --json`;
see [portable SDK](portable-sdk.md).
Production Web exports default to `"image_start_auto": true` in `player.presentation.json`.
Set it to false to skip recording and slow-line trials. A game with [scenes](scenes.md) skips both by
itself. `image_start` and `image_order` cannot be written by hand (`LOAD_ORDER_REMOVED`). See [Start fast](web-image-assets.md#start-fast-and-fetch-the-rest-behind-it)
for the measurement, the project record and the limits of an input-free play.

For shared UI fonts, declare named/weighted TTF or OTF faces in `ui.fonts` and
use typed styles on the existing UI leaves; see [typography and styling](ui-styling.md).
Web exports cut faces marked `"subset": true` down to the text the game shows
and report coverage in `export.json` `font_subset`; see
[subset faces](ui-styling.md#subset-faces-in-web-exports).

From the repository root:

```powershell
./scripts/install-binaryen.ps1
cargo build -p unone-cli
node scripts/build-three-player.mjs
./scripts/build-web-live.ps1 -Player -Project _Games/dragon-tycoon3
./target/debug/game.exe --project _Games/dragon-tycoon3 export web --output _Games/dragon-tycoon3/dist/release --json
python scripts/serve-export.py _Games/dragon-tycoon3/dist/release --port 8176 --gzip
```

The official Python servers support Windows filesystem paths longer than 260
characters, including hashed release files and directory `index.html` requests,
without changing the registry. `serve-export.py` shares `serve-player.py`'s
resolved-root confinement and link/traversal rejection. Use these official
helpers instead of adding a separate server to each game. The real Windows
HTTP check is recorded in [the long-path evidence](evidence/2026-11-03-player-long-path.json).

Emscripten selection follows [platform toolchain](platform-toolchain.md).
Binaryen 131 is checksum pinned. The tested Unity Emscripten expects an older
Binaryen name-map format; release builds retain ABI names by enabling Emscripten
runtime assertions, then strip debug sections. This avoids producing a small
WASM that links successfully but fails browser instantiation. Rust/Luau still use
the speed-optimized release profile with LTO. This trades a larger download for
interpreter/publication throughput; compare the emitted runtime hashes, byte sizes
and actual player timings. Runtime assertions are not editor code.

Export requires a new destination and a matching release runtime manifest/hashes;
`--runtime <directory>` overrides the default `<project>/dist/player-runtime`.
Build with `-Project <directory>` to select the project's declared systems and
exclude unused capabilities from WASM. See [optional systems](optional-systems.md).
It validates the exact HostProject ingestion before writing, rejects path escapes
and destination collisions, and creates an inventory with file hashes and sizes.
Only declared content is copied. When the project has `player.image-assets.json`,
the export records its group names in `content/project.json` (`image_groups`),
so every player checks `api.assets.groups` names the same way. A native export
also carries the plan itself. Publishing the plan for the browser to hold the
pictures and sounds is a separate step; see
[publish after host integration](web-image-assets.md#publish-after-host-integration)
and [game requests](web-image-assets.md#game-requests). The output has one game, local JS/WASM/assets,
no project switcher, no debug panel, no authoring source directory dependency,
and no CDN. It can be served from a subdirectory.

`game sdk pack` builds Web templates once with Node and esbuild 0.25.12
(`UNONE_ESBUILD_BINARY` or pinned npx). Export needs no bundler or network.
The page preloads the shared code, Core and the selected renderer. Keep the
relative `web/player/main.js` module tag for hosts that delay startup. Workers
and the spatial GPU module load on demand. Development adds the developer
module. Both variants include linked source maps and vendor licences.
For individual modules use `game export web --single-files` or
`game export platform --target web --single-files`. Checkouts and SDKs
without joined templates already use that layout.

The player build requires Node.js 22+ and the current native CLI. Its acceptance
gate runs `game export web` on the replay fixture, loads the emitted
`content/project.json`, exported loader and exported release WASM, and compares
native observation digests. It also corrupts the emitted audio declaration and
requires the comparison to fail. Run it independently with
`node scripts/verify-player-parity.mjs`, or check an existing game export with
`node scripts/verify-host-parity.mjs --export <directory> --fixture <source-project>`.
Without replay tests, the latter compares a 60-frame replay. This is separate from the
developer-host gate, which assembles a payload from source and identifies itself
as `assembled-host`; it is not evidence for an exported player.

For a local emulator on the LAN, the measurement server supports an explicit
`--bind <your-LAN-IP>`; its default remains loopback. For example:
`python scripts/serve-export.py <export> --port 8187 --gzip --bind 192.168.0.100`.

Supported presentation: Three.js WebGL primitive boxes/spheres, textured
[static mesh JSON](static-mesh.md), image sprites, official Canvas UI, Web Audio, and native
3D particles, [legacy SKFE 1500 Effekseer and optional Bloom](sphere-sweeps-and-bloom.md).
Other mesh encodings, Spine and unsupported Effekseer encodings fail export.
The Effekseer JS/WASM is included only when declared by the game.
The WebGL export ships one minified, tree-shaken Three bundle instead of the two
dependent source modules. Rebuild it with the pinned esbuild script after changing
the renderer's Three API usage. Development hosts retain the original modules.

`document.body.dataset.playerMetrics` reports HTML-bootstrap-to-runtime readiness, first rendered
content and ResourceTiming bytes. `playerPerformance` reports sampled bridge/render
durations, draw calls, triangles, textures, particle count and dropped fixed steps.
These are raw measurements for AI investigation, not a bottleneck classifier.
To measure an export's load the same way every time (cold and warm runs, a
profiler pair, the game's own milestone, artifact hashes and conditions in one
report), run `node scripts/measure-web-export.mjs --export <dir> --output <report.json>`;
see [measuring a production Web export](profiling.md#measuring-a-production-web-export).
`unonePlayerPerformance.snapshot({includeMemory:true})` adds the player's memory owners
(WASM capacity, Luau heap, decoded image sets, GPU counts, render targets, audio) with
how they overlap; the same tool's `--scenario` samples them over scripted round trips.
Save restoration precedes Game.start; input/scheduler/UI/audio use shared host modules.

The official presentation wire retains unchanged ordinary UI as an immutable
encoded generation, alongside retained artwork and save publications. The shared
reader restores the complete public snapshot; game code does not manage these
leases or supply dirty IDs. Matching worker templates send a definition only
when that private generation changes. The renderer still validates new trees
and preserves scroll, input, asset/font and viewport invalidation. Encodings over
64 MiB use the ordinary inline path rather than changing Core admission limits.
See [the ownership and transaction contract](decisions/0046-immutable-ui-publication.md).

The official host also exposes the read-only
`window.unonePlayerPerformance.snapshot({windowMs:5000})` accessor. It reads cached
primitives from already accepted main/worker publications; it does not request a
tick, decode another world, pause, or reset the game. The detached frozen result
separates `simulation_frame`/`simulation_time_seconds` from
`completed_draws`/`last_presented_snapshot_frame`. A completed draw requires
explicit world, Canvas UI and required cursor readiness; pending resources and
older/custom renderer contracts are reported as skipped or unknown. Completion
means synchronous host submission, not GPU scanout acknowledgement.

`publication_at_ms` is the main host's snapshot-acceptance timestamp, paired with
`time_origin_ms`; it is not the worker's serialization time. Counters reset on a
successful project load/restart and include session-relative `dropped_steps_total`. Completed
interval quantiles use at most 512 samples ending within the requested window
(positive and at most 60000 ms), with retained count and endpoints reported;
they are not a complete history or an inferred FPS. Existing `playerPerformance`
dataset publication keeps its 30-draw cadence and includes a completion summary.
An absent accessor is an older host, not evidence of successful presentation.

For tools restricted to reading the DOM, opt in with exactly one query parameter
`unone_performance_feed=1`. The official host writes a JSON envelope to
`document.body.dataset.playerCompletion` (`data-player-completion`). Version 1
contains `completion`, the same read-only snapshot with `windowMs:1500` and
`includeRafSamples:true`, plus a monotonic sequence and query/publication times.
Read `completion.time_origin_ms` and `completion.queried_at_ms` together when
checking freshness. The existing completion/session/source/outcome semantics
still apply; the feed is not a game control interface or a scanout measurement.

The feed publishes after the scheduler has recorded its RAF callback, at most
once per 500 ms, and once at startup. It creates no timer and publishes nothing
while callbacks are stalled. Stale data, incomplete window coverage, missing
paired samples or a non-advancing sequence are not evidence of smooth playback.
Each report retains at most 512 rows and its serialized UTF-8 size is limited to
256 KiB. A feed error stops observation, retires its owned report and sets
`data-player-completion-feed-error` when the DOM sink remains writable; it does
not stop the game. A failed DOM cleanup can leave a stale report, so freshness
checks are required even when no error attribute is available. Teardown retires
the feed. Without the opt-in, it reads no snapshot/clock and writes no feed.

Reporting copies/sorts metrics, creates JSON and updates a DOM attribute. It can
perturb the measured program. `previous_completed_publication_ms` and
`max_completed_publication_ms` describe completed earlier feed publications,
including snapshot, encoding and attribute-write cost; the first report has no
previous cost. The maximum covers the feed's lifetime, rather than the 1500 ms
sample window. These are wall durations, not CPU or allocation/GC measurements.
The feed runs after the recorded callback endpoint, so its own cost is excluded
from that callback's stored duration and can delay a later RAF callback.
Compare instrumented and ordinary runs separately when attributing performance.

`UNONE_PLAYER_READY` waits abortably for the renderer, current Canvas assets and
required cursor artwork, then verifies a fresh complete submission at the final
frame barrier. Startup does not tick simulation or poll RAF while assets are
pending. Selected custom renderers must return an explicit synchronous draw
outcome (`{status:'completed'}` or `{status:'skipped',reason:...}`); an unknown
outcome fails with `PLAYER_COMPLETION_CONTRACT_MISSING` instead of reporting
READY. This host submission contract still does not acknowledge GPU scanout.

See the [probe report](../_Games/dragon-tycoon3/README.md) for actual measured
download/startup results and their limits. The local measurement server sends
correct WASM/MJS MIME types, no-store responses and optional gzip. It is a local
test utility, not a production server.


## Optional native delivery bundles

These archives are for installing a native player. They are not compressed and the Web
player does not read them; to shrink a Web download see
[download size](web-download-size.md).

After exporting a player, run `game export bundles --package <export-directory>` to
write content-addressed archives alongside its loose `content/` files. Pass
`--startup content/<file>` once per additional file the first frame needs.
Bootstrap data and fonts are included in the startup list automatically.
The CLI's JSON report includes the resolved `startup_files` list.

`unone-bundles/manifest.json` contains the version 1 Unone bundle manifest, a
map from each exported content path to its bundle ID, and the startup path list.
`content/packs.json` and its packs are left out: they are copies for the Web player.
Archive entries use the original `content/...` paths. Art, audio, fonts, and
bootstrap data are grouped separately, with larger groups split between files.
Publish the manifest and its referenced archives with the export. Rebuilding in
the same directory retains older immutable archives for readers of an earlier
manifest. A fresh output directory contains only the current generation.

### Open an installed game inside an App

An App for iOS or Android draws the player into a view of its own; the source checkout's
`crates/unone-native-player/include/unone_player.h` says how to build and call it. On Android the view is an
`ANativeWindow`, which goes away while the App is in the background (`unone_player_set_window`). An App for Windows is
written in Rust and uses the same crate directly: `unone_native_player::embed::EmbeddedPlayer::start` takes the `HWND`, and
`event` the window's winit events for mouse and keyboard. Esc ends a game that does not use the key itself: a host with a way
back of its own asks `keeps_escape` and keeps Esc from the others.

The host selects a completed
local generation and passes it to `unone_player_start_installed`. For a
directory export, pass a null `bundle_cache`. For an archive export, install
the following before opening it:

- Under `package_dir`, keep `export.json` and `native-player.json` and save
  `unone-bundles/manifest.json` as `bundles.json`.
- In the shared `bundle_cache` directory, keep each verified archive named
  `<sha256>.bundle`. Verify the size and SHA-256 before adding an archive.
  Installed generations can share archives with the same hash.

The player loads the startup files, then resolves other files from the same
generation when needed. Call `unone_player_frame` from the display link.
`unone_player_game_presented` becomes true after the first game frame is
submitted. A host can also check the game's own ready observation if the
first interactive screen needs game-specific setup.

A phone needs one to three seconds to build a game's shader programs the first
time, and the first picture waits for them. `unone_player_prepare` builds them
before the game is opened, on a thread of the host's own: while the player looks
at the game's page, or during the download as soon as everything but the fonts,
pictures and sounds is there. The game runs for a moment without a view, a sound
or a save written, so a script's `start` runs once more than the game is played.
It builds what the game shows, and what its materials say they will need or are
[guessed to](geometry3d.md#shader-programs); a player that opens the game before
that is done takes over the programs as they come.

### Shader code made ready for iPhones

Most of those seconds go into reading each shader's text. On a Mac with Xcode and its Metal toolchain the desktop player
does that once for everybody:

```sh
unone-native-player --root game --ready-code game/ready-code.bin
```

It runs the game as `unone_player_prepare` and a player's first two seconds do, without a window or a save, and compiles
every text the game draws with. `--ready-code-sdk` says what for: `iphoneos` (unless said; iOS 15 and later),
`iphonesimulator` or `macosx`. Two to seven seconds a game, 0.1 to 1.3 MB. It ends with
`UNONE_NATIVE_REPORT {"ready_code": {"texts": 50, "bytes": 504301, "skipped": []}}`.

The file lies beside `export.json` and is not listed there: the game is the same with it and without it. The code of a text
is found by a hash of the text, of what it reads and of how it was translated. So a file of another engine version, or of
another version of the game, is used as far as it fits, and never wrongly. What is not in it is compiled on the device as
before; stderr says so once for each shader (`READY_CODE_MISSING`), also when the driver refuses some of it
(`READY_CODE_REFUSED`) or the file is no such file (`READY_CODE_INVALID`). A run's `--report` has `ready_code` with how
often it was `found` and what was `missing`.

Make it again when the App gets another engine, if the engine's own shaders changed: `missing` tells. Android and Windows
have no such file ([why](decisions/0065-shader-code-is-made-ready-where-a-game-is-published.md#elsewhere)).

## Screen shape

The official players read the project's `display` (see
[the design shape](ui-responsive.md#the-design-shape-display)). With
`aspect: "keep"` the Web player sizes the canvas and its UI layer to the largest
centred rectangle of the design shape and refits on every resize; the native
player opens at the design size and holds its window to that shape. With
`expand` (or nothing declared) both fill the window and report its shape.

## Startup screen

While they start, the official players show a logo, a progress bar and the step
they are on. The rest of this section describes the Web player; see
[the native player](#the-native-startup-screen) for its steps.

The Web player's `index.html` draws the screen before any script runs; while the
browser fetches the player's modules the bar is indeterminate ("Loading
player…"). From then on the bar moves only when a real startup step progresses:
game content, image preparation (counted entries), fonts (counted faces), the
runtime (WASM) start, data assets (counted files, fetched alongside), `Game.start`,
the renderer, audio, and the first presented frame. Each step owns a fixed share
of the bar. The shares are not time estimates, so a step with a large download,
such as fonts or the runtime, holds the bar still while it loads. The screen fades
out when the first frame is presented, the moment the player logs
`UNONE_PLAYER_READY`.

The player publishes the screen's state as `document.body.dataset.playerStartup`:
`state` (`loading`, `ready` or `failed`), `progress` from 0 to 1, the
current `step`, `failed_step`, and each step's state, counts, start time
`started_ms` and completion time `ms`, both milliseconds after
`window.playerBoot`. The module-graph step (`player`) has no start of its own:
it runs from boot. `scripts/measure-web-export.mjs` reads these steps for its
startup breakdown; see [measuring a production Web export](profiling.md#measuring-a-production-web-export).

#### A first page of your own over it

A page that shows the game's title while it loads, from a script of yours, has two helpers in `index.html`:

- `await window.unonePicture('assets/title.webp')` is an address for an `<img>` or a `url()`. The picture comes out of the first
  pack as soon as its own bytes are in, so nothing is fetched twice; without that pack, or when the line breaks, it is the
  file's own address. It never rejects. The first pack keeps the order of the bundles of the `start` scene in `player.scenes.json`: name the pictures there first.
- `window.unoneStartup((now, stop) => …)` tells the state above now and at every change, until `stop()`.

A startup failure keeps the screen up, turns the bar red where it stopped, names
the step ("Startup failed while loading fonts") and shows the whole error as
selectable text. `document.body.dataset.playerError` carries the same message.
A fatal error after the first frame brings the screen back over the stopped game
("The game stopped"). Errors the `error_policy` recovers from do not.

The screen covers the window and centres on it. With `display.aspect: "keep"`
that is also the centre of the letterboxed stage, so the logo sits where the
game will appear, and a logo or an error never has to fit a narrow stage band
(a landscape game on a portrait phone).

### The native startup screen

Interactive native play opens its window at the design size and draws the same
screen from the first frame, before the heavy work: it reads only the manifest,
the presentation, the project's design size and the logo, then loads and
verifies the package's content files (the bar counts bytes, the label counts
files), runs `Game.start`, builds the renderer's resources and hands the
window to the game at its first frame. The label and errors use the system's
fonts, loaded on their own thread; the Unone logo is drawn with paths and needs
none. A startup failure stays on screen with the step it stopped in until the
window is closed, and the player then exits with the error (status 2), as
before. A fatal error after the first frame shows the screen again ("The game
stopped") instead of closing the window. Tool runs (`--input-sequence`,
`--headless`, `--frames`, `--seconds`, `--capture-dir`) skip the screen and
start and exit as they always have.

### A project's logo and background

By default both players show the Unone logo on their dark background. A project
declares its own in `player.presentation.json`:

```json
{
  "startup": {
    "logo": "brand/logo.png",
    "background": "#f4efe4"
  }
}
```

- `logo`: a project-relative PNG, JPEG, WebP or SVG of at most 1 MiB, shown
  instead of the Unone logo with the project name as its alternative text. The
  export checks the path and that the file holds the format its extension names,
  then copies it into `content/`.
- `background`: a `#rrggbb` colour. The text and bar track turn dark when dark
  text contrasts more with it (WCAG relative luminance), with a darker bar and
  error colour to match. Both players take these colours from
  `unone_engine::StartupTheme`.

Web exports also write both into `index.html`, so they show before any script or
content loads; the packaged `content/presentation.json` keeps `startup` for the
native player, which reads it there. `game export web`, `game project prepare
--target web`, native exports and `scripts/refresh-official-web.mjs` apply the
same rules, and unknown fields fail. The native player draws an SVG logo with the
static-SVG rules of UI images (no `<style>`, `<script>`, `<image>` or outside
references) and reports `STARTUP_LOGO_INVALID` on its screen otherwise.
Exports report `STARTUP_LOGO_PATH_INVALID`, `STARTUP_LOGO_FORMAT_UNSUPPORTED`,
`STARTUP_LOGO_SIZE_INVALID`, `STARTUP_LOGO_MISSING` or
`STARTUP_BACKGROUND_INVALID`.

### Windows native GPU memory profile

Set `"windows_gpu_memory": "memory_usage"` in `player.presentation.json` to
start the official Windows player with smaller wgpu allocation pools. For
example, a small 2D project can opt in this way.

```json
{
  "windows_gpu_memory": "memory_usage"
}
```

`performance` is the existing default and can be selected explicitly. The
setting takes effect when the GPU device is created, including the startup
screen and device recreation. Omit it when using older Windows runtimes, or
select a runtime that advertises the chosen profile in its descriptor. Exports
for other targets leave this Windows setting out of the packaged presentation.

The profile asks the graphics backend to favor memory use or allocation
throughput. It does not set a memory cap or change rendering quality. Compare
startup, asset streaming and frame timing in the real game on target hardware.
The native `--report` JSON records the selected profile and, when the backend
exposes a wgpu allocator report, the pool's reserved and allocated bytes before
the final screenshot. Keep those metrics separate from OS process memory and
GPU memory counters.

## Runtime errors

Two kinds of error can reach a released game while it runs: a UI publish over a
capacity limit (`UI_NODE_LIMIT`, `UI_DEPTH_LIMIT`, `UI_STRING_LIMIT`,
`UI_VIRTUAL_ITEM_LIMIT`), and an error escaping `Game.update`. The engine decides
what happens from an **error policy** the host sends in its load payload. The
policy is strict unless a host sends another one:

| Run | Policy |
| --- | --- |
| `game check`, `run`, `test`, previews, replays, `--rollback`, development Web players (`export web --development`) | strict: the error stops the run with its diagnostic |
| production Web player (`export web`, `project prepare --target web`, `refresh-official-web.mjs`) | `player.presentation.json` `error_policy`, or the release default below when it declares none |
| interactive native play (`export platform --target windows`/`android-*`) | the same package policy |
| native tool runs (`--input-sequence`, `--headless`, `--frames N>0`, `--seconds S>0`, `--capture-dir`) | strict, like their fixed seed and disabled save |
| production Web player opened with `?unone_errors=strict`; native player with `--error-policy strict` | strict, for QA runs that must fail loudly |
| native player with `--error-policy package` | the package policy, also for a tool run (a headless check of release behavior, or replaying a session that recovered) |

```json
"error_policy": {
  "ui_capacity": "keep_previous",
  "script_errors": "continue",
  "max_consecutive_script_errors": 60
}
```

That is the release default. Each field a declaration leaves out takes its
strict value (`"fail"`; 60), so `{"script_errors":"continue"}` alone keeps
`ui_capacity` strict. `max_consecutive_script_errors` is 1..3600.

- `ui_capacity: "keep_previous"`: `api.ui.setRoot` returns `false` instead of
  raising, the previous valid screen stays published (nothing is truncated or
  dropped) and the rest of the update runs. `api.ui.inspect().last_rejection`
  says why: `{code, frame, path, node, used, limit, message}`. See
  [the UI budget contract](ui-slice-and-budget.md). A virtual list window that
  would overflow keeps its published window.
- One bad UI node, under `script_errors: "continue"`: `api.ui.setRoot` publishes
  the rest of the page and returns `true`. A style value outside its range is
  brought into it (`font_size` 0 or below becomes 0.05); a node that still cannot
  be accepted (a negative width, a duplicate id, a key its kind does not take) is
  left out with its children. A page drawn every frame would otherwise reach
  `max_consecutive_script_errors` within a second and stop the game.
  `recovered_errors` counts them in `ui_repairs`, and `last_ui_repair` names the
  first of the last such publish: `{code, frame, node, left_out, message}`. The
  player sees no notice; the log and `unone-player-error` (`fatal: false`) do.
  A root that is not a screen, a page of which nothing is left and rules that
  span several nodes still raise. Strict runs raise at the first bad node.
- `script_errors: "continue"`: an error escaping `Game.update` skips the rest of
  that update; physics, jobs and the frame still complete, input is consumed,
  and the next tick runs `Game.update` again. When `max_consecutive_script_errors`
  ticks fail in a row the player stops with `SCRIPT_ERROR_LIMIT`, whose
  `facts.last_error` carries the last error. A tick whose update returns starts
  the count over. State the failed update had already changed stays changed.
  Errors in top-level code and `Game.start`, running out of memory, and host
  failures (jobs, spatial, physical input, physics) stay fatal.

A UI picture that cannot be drawn (a crop past its edge, a file that does not
read, an asset the package lacks) never stops a released game: the Web hosts and
native players leave out that one picture and draw the rest of the page. Native
players do so under any policy that is not strict; tool runs stop with the error.

The export writes the policy each player runs into `content/presentation.json`
and the export report's `error_policy`: production Web and native exports write
the declared or release policy, development exports always write the strict
one. A package without one (an older export) runs strict.

What a lenient player recovered from is published, never silent:

- the snapshot's `world.recovered_errors`: `ui_rejections`,
  `last_ui_rejection`, `script_errors`, `consecutive_script_errors` and
  `last_script_error` (`{frame, code, message}`). Strict snapshots never carry
  it, so their digests are unchanged;
- Web: `document.body.dataset.playerRecoveredErrors`, the same JSON, for QA
  tools; a small non-interactive notice at the bottom left while recoveries
  continue; `UNONE_PLAYER_READY` metrics `error_policy` (`"strict"` or the
  policy sent);
- native: the report's `error_policy` `{policy, source, recovered_errors}`, where
  `source` is `package`, `tool_run`, `flag` or `package_missing`; `--describe`
  declares the contract under `error_policy`. Pictures left out add
  `picture_errors` (a count) and `last_picture_error` (the message) to this
  `recovered_errors` and to an embedding App's `unone_player_recovered_errors`;
- a `UNONE_PLAYER_RECOVERED ...` warning (browser console; native stderr or
  logcat), at most one per kind every 5 s, counting what it skipped.

A game that wants its own fallback reads the `setRoot` result or
`api.ui.inspect().last_rejection`, and can copy the rejection into an
observation so tests see it. Under the strict policy a game may still `pcall`
`setRoot`; `last_rejection` records that rejection too.

Tests: `cargo test -p unone-engine --test error_policy`, the Web bridge's
`c_abi_error_policy_keeps_the_previous_screen_or_fails_strictly`,
`node --test web/shared/player-errors.test.mjs`, the native player's
`cargo test --lib -- error_policy recovery`, and, against a built runtime,
`node scripts/verify-error-policy-wasm.mjs --runtime <player-runtime-dir>`, which
drives the emitted WASM through the player's own runtime core.


## Raster construction request

The official Web renderer also accepts optional `"ui_text_atlas_size": 2048` in
`player.presentation.json`. Supported values are powers of two from 256 through
4096. When omitted, the renderer chooses 1024 or 2048 for new pages according
to the visible text block sizes and the device limit. It retains up to four
RGBA atlas pages and uses dedicated textures for text that does not fit.
Text continues to rasterize at the drawing-buffer resolution;
this setting does not change font size or UI scale. Text blocks larger than the
device's maximum texture size remain subject to the renderer/device limit. Inspect the
UI metrics `atlas_pages`, `atlas_page_size`, `atlas_reserved_bytes_estimate`,
`dedicated_text_textures` and `dedicated_text_bytes_estimate` for the actual
composition. These are allocation estimates, not driver or process totals.
This setting is Web-only and is rejected for native and custom renderers.

The optional official Web `texture_cache` says how much GPU memory images that are not
on screen may keep; most games leave it out. See [which images the GPU keeps](texture-cache.md).

Official Web presentation accepts optional `"antialias": false|true`. Omission
retains the existing true request. This is a renderer/context construction
option: re-export and relaunch with a new page/canvas to change it. A game
runtime restart does not rebuild the context. Native draws the world and
sprites with 4x MSAA when antialias is true (an adapter without 4x support
keeps one sample), and with one sample when it is omitted or false; it also
needs a relaunch to change. Explicit antialias on a custom renderer is rejected
with `ANTIALIAS_OFFICIAL_ONLY`; omit it for that extension contract. Null and
non-booleans are invalid.

One place opens the drawing surface, `web/renderer/open-surface.js`, from the best to the least, and says in
`canvas.dataset.renderMode` which one it became:

| `renderMode` | What is asked for |
|---|---|
| `normal` | the high-performance adapter with the requested antialiasing |
| `default` | the browser's own choice of adapter, same antialiasing |
| `light` | the same without antialiasing, then whatever context the browser gives; once more after 0.65 seconds, for a GPU process that is coming back. Bloom stays off |
| `software` | no WebGL at all: only for a game with `without_gpu`, see [playing without a graphics card](#playing-without-a-graphics-card) |

Only a refused context leads on; an exception or a shader error surfaces. Browsers without WebGL 2 stop after the
first request. A permanent failure reports `WEBGL_CONTEXT_UNAVAILABLE`, except for a game that says how it looks
without WebGL.

During play, a context loss suspends simulation and audio. The player redraws the
current snapshot after restoration and resumes after the world, UI and cursor all
complete a draw, respecting a separate host pause. A game with `Game.onHide` or `Game.onShow` hears of a hidden page
and of that pause, not of a lost context: see [When the player leaves and returns](put-away.md). A picture that failed to load does
not hold the game back, and one that is only late holds it for a second at most. Persisted page transitions keep
the VM alive. Leaving the page permanently releases the WebGL surface after disposal.
The renderer invalidates the current frame as soon as it sees a lost context, even
before the browser dispatches the loss event. Returning to a visible tab or restoring
a cached page first redraws the latest snapshot. A skipped or obsolete frame cannot
restart the clock.

For the official WebGL renderer without render extensions, after five visible
seconds without restoration the player tries one hidden canvas. The old context
can still recover during preparation. The new canvas replaces it once it has painted
the world, UI and overlay, with managed sprite resources prepared on it; a picture that
failed does not hold it back, one that is only late does for a second at most. Input
stays on the original element. UI that follows entities, the cursor picture and physical
viewport rows take their size from the canvas in use. Hiding
the page cancels preparation and starts a fresh delay on return. If the attempt
fails or takes over twelve seconds, the VM stays suspended pending the original
context's restoration. Custom renderers and render extensions wait for their
own context. The player never reloads the game to recover a lost context.

A web host can listen for `unone-playback-change` on the game window. Its
`detail.active` reports the initial state and then changes only when local simulation
stops or resumes. Use the inactive edge to release held controls in the room's
own protocol. On resume, request fresh authoritative state if needed. The player
leaves the transport running. While paused, `sendData` keeps the latest value per
channel and physical controls stay suspended. Room servers must also expire
stale input when the browser cannot notify them.

## Playing without a graphics card

Some browsers give no WebGL: a blocked driver, a remote desktop, an old computer. The official Web renderer can draw
the game on the processor there, with fewer pixels and without what only a graphics card can do. A game asks for it in
`player.presentation.json`:

```json
{"without_gpu": {}}
```

Without this key the page reports `WEBGL_CONTEXT_UNAVAILABLE`, as before. With it nothing changes for a browser that has
WebGL, and it does not download the code. The simulation, the input, the sound and the UI are the same in both; the UI
keeps its full size. Native players accept the key and do not use it.

An empty declaration is enough for a game made of sprites, plain meshes and particles. A material with a shader of its
own is the game's to describe, since no shader runs:

```json
{"without_gpu": {
  "looks": {
    "toy": "lit",
    "ink": "hidden",
    "flat_*": {"look": "tint"},
    "mesh:shot": {"look": "disc", "color": "#fff7a3", "edge": "#ff6c10"}
  }
}}
```

A key is the name of a material, or `mesh:<id>` for one mesh. A final `*` stands for the rest of a name. The mesh comes
before the material, a whole name before the beginning of one, and a long beginning before a short one.

| Look | What is drawn |
|---|---|
| `plain` | the picture times the vertex colour times the copy's colour |
| `lit` | the same, times a light from the attribute `normal3` and the uniform `sunDir` |
| `tint` | the outline of the picture in one colour: `color`, or the material's uniform `tone` |
| `disc`, `ring` | a circle as large as the mesh, in the mesh's plane when that is flat, else facing the camera |
| `hidden` | nothing |

A look is its name, or an object with `look` and these optional fields:

| Field | For | Meaning |
|---|---|---|
| `color` | `tint`, `disc`, `ring` | `#rgb` or `#rrggbb`; a circle takes the mesh's own colour without it |
| `edge` | `disc` | the colour of a line around it |
| `radius`, `width` | `disc`, `ring` | the radius and the width of the line, where 1 is half the mesh. Default 1 and 0.24 |
| `colors` | every mesh | what the numbers in the vertex and copy colours are. `linear` (default): as a shader reads them. `srgb`: as the screen shows them, for a shader that squares them or passes them on. `none`: they are no colours, leave them out |
| `ambient`, `sun` | `lit` | the light everywhere and the light from the sun. Default 0.8 and 0.3 |

A shader that nobody described is guessed: `lit` when it is solid and has normals, `plain` when it is solid, `hidden` when
it blends, because the full rectangle of a glow would cover the game. The console then says `WITHOUT_GPU_UNDECLARED` once
for each such material.

**How it draws.** With a 3D camera it fills triangles with a depth buffer. Without one it paints pictures and shapes with
Canvas 2D, in the same order as with a graphics card. `"draw": "paint"` paints a 3D scene too: sharper, but every item
covers the ones before it, and pictures have no perspective. Choose it for a game that is flat pictures under a 3D camera.
The picture gets smaller when drawing takes longer than 37 ms and larger again below 18 ms; ticks are never touched.

**A module of the game's own.** What no look describes, the game draws in a `.js` or `.mjs` module. Files it imports or
loads are listed in `files`; they are exported beside it.

```json
{"without_gpu": {"module": "presentation/without-gpu.js", "files": ["presentation/road.js"]}}
```

Its default export has the parts it needs, by the same keys as `looks`. A look for the same material still applies, for
example its `colors`; `hidden` hides it.

```js
export default {
  // Before everything else. pixels: Uint32Array, W x H, one tools.rgba number a pixel, the top row first.
  background(pixels, W, H, world) {},
  materials: {
    // The place and the colour of a copy: a hop, a number that is no colour. The cheapest part: it leaves the corners alone.
    crowd: {copy(copy, mesh, world) { copy[10] += Math.abs(Math.sin(world.time_seconds * 5 + mesh.number)); }},
    // Bones, sheet cells, anything a vertex shader does. Once for every copy that is drawn.
    doll: {vertex(out, mesh, copy, world, tools) {
      for (let i = 0; i < out.length; i += 9) out[i + 1] += Math.sin(world.time_seconds + out[i]) * .1;
    }},
    // The colour of a pixel. The outer function runs once a frame, the inner one for each pixel.
    skin: {pixel(world, tools, picture) {
      return (u, v, r, g, b, a) => tools.rgba(r * 255, g * 255, b * 255);
    }},
    // A floor without an end at the height y = 0.
    ground: {plane: 0, pixel(world, tools) {
      return (x, z) => (Math.floor(x) + Math.floor(z)) & 1 ? tools.rgba(90, 160, 70) : tools.rgba(80, 150, 60);
    }},
    // Anything Canvas 2D can draw, at the place of each copy.
    bar: {mark(ctx, place, copy, world, tools) {
      ctx.fillStyle = '#ffd924';
      ctx.fillRect(place.x, place.y, place.scale * copy[12], place.scale * .1);
    }},
  },
};
```

- `out` has nine numbers a vertex, `x y z u v r g b a`, and starts as the mesh's own. `copy` has the 16 numbers of
  `api.geometry3d.setInstances`: three axes, the place at 9 to 11, the colour at 12 to 15. An alpha of 0 leaves the copy
  out. `vertex` may change both and runs for every corner of every copy, seen or not, so leave light to the look `lit`. A copy
  whose colour is data must get 1 in one of them, or its look must say `"colors": "none"`.
- `mesh` has `vertices`, `stride` (numbers a vertex), `count` (vertices), `normal` (where in a vertex `normal3` begins, or
  -1) and `number` (which copy this is).
- `pixel` gets the colour as numbers from 0 to 1 and returns `tools.rgba`. An alpha of 0 leaves a hole. It works with
  triangles only: a painted scene ignores it. `picture` is the mesh's own, or null.
- `plane` needs a `pixel`, which is asked with `x` and `z` alone. An alpha of 0 is a hole here too. The floor stands for every triangle of the mesh that lies
  at that height; walls in the same mesh are drawn as usual, and for them `pixel` gets all six numbers.
- `place` has `x`, `y` (canvas pixels), `scale` (pixels in one world unit there), `number`, `mesh` and `corner(x, y, z)`,
  which turns a point of the mesh into `[x, y]`. With triangles, marks come after all meshes, and one whose place is
  behind something solid is left out unless the part says `through: true`.
- `tools.picture(id)` is `{data, width, height, image}`: one number a pixel, the top row first, and an image for
  `drawImage`. It is null while the picture loads, so ask each frame. `tools.numbers(id)` has the texels of a data texture,
  `tools.rgba(r, g, b, a)` makes a pixel of numbers from 0 to 255.
- A module that cannot be loaded, or has a part nobody knows (`WITHOUT_GPU_INVALID`), leaves nothing to draw with: the page
  reports `WEBGL_CONTEXT_UNAVAILABLE`, and the console has the cause.

**What is not drawn**: timed effects (`api.fx`), bloom, ambient occlusion and other passes, shadows, camera curvature,
Effekseer, `instances3d`, heightfields and mesh entities. Projected geometry is refused, and `without_gpu` beside
`"projected_raster": "upper_left_checked"` fails with `WITHOUT_GPU_PROJECTED_UNSUPPORTED`.

**To see it**, start Chrome with `--disable-3d-apis` and open the export. `canvas.dataset.renderMode` is `software` then.
The renderer's `metrics()` names what is missing: `undeclared` has the materials that were guessed, `not_drawn` the items
of the last frame that this surface leaves out (`fx`, `world`), `software_ms` its time and `picture` its size. A test can
demand that both lists are empty. A game with a renderer module of its own gets the same surface when it hands its options
on to `createThreeRenderer`. What every renderer gives the host is listed in `web/shared/renderer-contract.mjs`.

## Web renderer data ownership

The host publishes the graphics subset of each usable observation through
`createRenderWorld` in `web/player/render-world.mjs`. New world and entity
fields stay private by default. Extend its field lists and boundary tests
when adding graphics data; a test fails for a field the official renderer reads
that is not published. Keep save, network, audio and game state in the
host. Sprite resource preparation receives a separate serialized plan.

A renderer gets a frozen `{world}` frame. It may call
`options.instanceMemory({memory: descriptor})` synchronously during submission
with a descriptor from that frame. Use the supplied offset and length. The
returned buffer belongs to this reader, may be reused across frames and must
be treated as read-only. It is independent of the VM and of other readers.
Forged, expired or out-of-scope access throws.
`world.particles` lists every particle. While some are drawn over the UI the
list is made when it is first read; the official renderer takes those as rows
(`particleLayers` in `web/shared/particle-rows.mjs`). Custom renderers depending on
undeclared runtime fields or delayed heap reads need to migrate to this contract.
This API separates ownership within a trusted application. It does not sandbox
third-party JavaScript.

`createRenderSurface` scopes commands and callbacks to one renderer. To test
replacement with the official renderer, load a profiling build with
`?unone_profile=1` and run `await window.unonePlayerProfile.rebuildRenderer()`.
Concurrent requests share the replacement. The promise waits for a completed
presentation and may remain pending while hidden. The VM, session seed, save
and host pause survive. Run `node --test "web/**/*.test.mjs"` after changing
the boundary or the export list.

The official Web renderer also accepts `"webgl_desynchronized": true` as an
optional WebGL2 context creation hint. Omission retains the standard context.
The hint is requested before Three constructs its renderer; the normal context
attributes, including depth and compositing alpha, are unchanged. If the
request is rejected the normal context path is retried; browsers may also
ignore the hint. The `webgl_desynchronized` renderer metrics report whether
the request was attempted and the actual context attribute when available.
WebGPU does not use this WebGL hint. This option is fixed to the canvas
lifetime and needs a relaunch; it is rejected for custom renderers and native
export. Low-latency presentation may permit tearing, and memory gains depend on
the browser, graphics driver and compositor. Validate motion on the target
display before using it. Null and non-booleans are invalid.

The existing visible `UNONE_PLAYER_READY` console info (the player metrics, with
`resources` as a count; `document.body.dataset.playerMetrics` lists each resource)
includes `raster` with
`antialias_requested` (the original setting), `context_antialias` (null when unavailable)
and `webgl_fallback` (true after the lighter attempt succeeds). This is
default framebuffer/context evidence, not a claim that every pass has MSAA;
Bloom/AO offscreen targets, texture filtering and UI/font rasterization keep
their own policies. The ordinary renderer metrics repeat this diagnostic.

Optional `projected_raster="host"|"upper_left_checked"` is an official WebGL
constructor policy. Checked mode requires requested/effective AAfalse,
Bloom/AOoff, a game-declared hidden normal world (including empty snapshots),
isolated projected depth, and an actual per-target/context conformance gate.
Omission retains host raster. Explicit declarations on Native/WebGPU/custom
are unsupported. See [the full profile and lifecycle contract](projected-raster.md).
Export/preflight eligibility is not target GPU validation; current epoch/status
metrics must be checked, rather than reusing a historical READY after restore.

Handled errors also leave the player through the [public outgoing error contract](player-errors.md). Hosts can subscribe without a telemetry or platform dependency.
## Games made with a later engine

Every export lists the engine APIs its scripts name in `content/engine-api.json` (`{"version":1,"uses":["ui.setRoot", ...]}`).
A native player whose engine lacks one refuses the package before the game starts with `ENGINE_TOO_OLD`, so an app can
offer an older version of the game, the Web version or an update instead of failing in the middle of play. Exports without
the file start as before. The scan follows `api.…` and locals such as `local ui = api.ui`; other indirect uses are not listed.
Use that for an API the game can do without: `pcall(function() return api["geometry3d"]["setBounds"] end)` is false on an
older player, and the game still starts there.
A new API needs its name in `crates/unone-engine/src/api/names.txt`: run the `api::usage` tests once with
`UNONE_UPDATE_API_NAMES=1`.

# Trusted custom renderer actions

The official player passes `options.hostActions` (version 1) to a declared custom renderer.
Import `requireRendererHostActions` from `web/shared/renderer-selection.mjs`
to validate the version and complete interface before initializing an adapter.
Its exported JSDoc type is `RendererHostActions`. Calls return an acceptance
boolean; a retired/aborted renderer returns false and cannot inject stale input.
Use `setHeld(action, boolean)` for persistent state and atomic bit packets,
`pulse(action)` for one fixed-tick presses, or `transition(action, boolean)` for
ordered semantic button transitions. Names must be 1–128 characters without
control characters. To hand Luau a whole state (a renderer that owns rules or
networking), use `sendData(channel, value)` instead of held packet bits: Luau
reads it with `api.input.getHostData(channel)`; see [host data](host-data.md).
`sendData` is optional in version 1, so feature-detect it. This trusted capability feeds the ordinary host input and
works with main/worker backends; pause/blur/restart still release host input.
It is not exposed as an untrusted global or cross-origin message interface.
Do not dispatch made-up `KeyboardEvent.code` values: the physical keyboard path
accepts real key codes only. Custom adapters should reassert owned holds after
focus/resume where their own state remains active.
