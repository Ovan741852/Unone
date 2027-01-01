# Profiling for AI-directed optimization

## Measuring the game's own Luau: `api.profile`

Time a piece of game code with a named span and count per-frame work with a
counter; never time code with `api.hostTime` or report timings through
observations, which would change the run and its digest.

```luau
local path = api.profile.span("ai.pathfind", function() return findPath(a, b) end)
api.profile.count("ai.nodes", visited)
api.profile.mark("city.interactive") -- a milestone the game defines, see below
```

`span` returns the function's results and records wall time and Luau heap
growth; spans include the spans nested in them. `count` adds to a counter whose
value closes at the end of each frame. Nothing is returned to the game, so a run
is identical with or without profiling, and the calls work in every build.

Read the results where frame timings already appear: `game perf`, `game run
--json` (`performance.spans`, `performance.counters`) and the session `perf`
request. The same report has `performance.startup`: how long importing assets,
reading the project, running the script's top level and `Game.start` took, and
the Luau heap after start. At most 256 distinct names are kept; later ones are
dropped and listed in the report's notes.

### Which spans made a frame slow

A span's `max_ms` is its longest call over the whole run, so the maxima of two
spans may come from different frames. To read a frame-time tail, use the
report's `slowest_frames` instead: the eight slowest frames of the run (or of
the profiling window), slowest first, each with `spans`, the span names that
frame ran (most time first, at most 24; `spans_omitted` counts the rest) with
their calls, inclusive `total_ms`, longest call `max_ms`, `parent` (the span
open around its longest call, null straight from `update`) and `depth` (how
many spans were open around it). `slowest_frame` is the first of them. `game
perf` prints each frame's spans as a tree under their parents; the Web
development profile has them in `runtime.slowest_frames`. Wrap a game's
stages in spans (only code that does not yield: a span cannot cross a
coroutine yield) and the slowest frames say which stage, and which part of it,
to look at.

### Milestones the game declares: `api.profile.mark`

Only the game knows when it is usable: the city is interactive, a battle has
loaded. Say so once, when it happens:

```luau
if cityReady and not cityMarked then
    cityMarked = true
    api.profile.mark("city.interactive")
end
```

The engine records the name and the world frame (the loaded frame, 0, from the
top level or `Game.start`; otherwise the frame that update produces) and never
judges whether the state really was usable. `game perf` and `game run --json`
list them as `performance.marks`. The official Web player adds its own clock:
`window.unonePlayerPerformance.snapshot().milestones.rows` gives each mark's
`accepted_at_ms` (the main host accepted the snapshot that carried it) and
`presented_at_ms` (the first completed submission whose presented frame reached
it), on the same `performance.now()` clock as the rest of that report. Marks
never reach observations, digests or replays. At most 256 are kept per run, so
mark milestones, not every frame. The player polls one integer per tick and
reads the marks only when it changes; a runtime built before marks existed has
no `milestones` and the measurement tool below reports the milestone as null.

## Measuring a production Web export

### Auditing the published bundle

`audit-web-bundle.mjs` verifies the complete indexed Web export before reading its
project, asset catalog and image plan. It runs offline with Node.js 22+.

```sh
node scripts/audit-web-bundle.mjs --export dist/player --out bundle.json
node scripts/audit-web-bundle.mjs --export dist/next --hold inventory --baseline bundle.json --max-logical-bytes 80000000 --out next.json
```

The logical byte count covers one generation. The inventory also reports the
top-level aliases, index, manifest and local filesystem identities. Separate
alias files can cost additional disk space. A hard link outside the export can
keep storage allocated after removing one directory. The operating system and
compression determine allocated disk blocks. Compare actual browser requests
to establish transfer and cache reuse.

The report lists eager data IDs, including authored bytecode, and counts each
staged source URL once. It lists on-demand data separately. The catalog shows
the unique font sources and which ones block startup. A file shared by an eager
and deferred face counts once in `eager_font_bytes`. The asset catalog shows
which IDs share a source, and `duplicate_content` lists different logical URLs
with the same SHA-256. Each image-group estimate counts reservations per unique
asset ID. Its encoded size counts URLs once. `--hold` can be repeated to model
simultaneous groups alongside startup. Scene dependencies also cover hidden
sprites and particle emitters. Their estimated size describes the candidate set
before the host admits it to its preparation budget. An unknown image size
remains explicitly unknown. GPU residency and screen use require a runtime trace.

Review `findings[].code` to see the evidence behind each advisory.

| Finding code | What to inspect |
| --- | --- |
| `GENERATION_NAME_MISMATCH` | All indexed bytes verify, but resealing them produces a different generation name. |
| `ALIAS_SEPARATE_FILES` | The alias and immutable path are distinct local file objects. Check deployment storage and URL requirements. |
| `DUPLICATE_CONTENT_URLS` | Different generation paths have identical bytes. Check whether the URLs could share an asset. |
| `ASSET_IDS_SHARE_SOURCE` | Multiple IDs resolve to one URL. Review per-ID reservations and actual host loads. |
| `IMAGE_HEADER_INSPECTION` | A group or scene source has readable raster dimensions but no authored dimensions record. Check range requests in the target deployment. |
| `IMAGE_COLD_DIMENSIONS_UNKNOWN` | Bounded header inspection could not establish the decoded size. Check cold group admission before relying on a preload. |
| `IMAGE_GROUP_LIMIT_NEAR` / `IMAGE_GROUP_LIMIT_EXCEEDED` | A single group or the selected union approaches or exceeds its declared entry or byte budget. |
| `CATALOG_GROUP_COUNT_NEAR` | The plan approaches the publisher's limit of 128 named groups. |

`--near-ratio` sets the advisory threshold (default 0.9). To gate CI, repeat
`--fail-on CODE` or set `--max-logical-bytes`, `--max-duplicate-bytes`,
`--max-eager-data-bytes`, `--max-eager-font-bytes` or `--max-image-rgba-bytes`. A selected image with
unknown dimensions fails a requested RGBA limit. `--baseline` shows signed
metric deltas and the previous group selection. Use matching selections for a
like-for-like comparison. A valid report exits 0, a failed gate exits 1, and
an invalid input exits 2. `--out` requires a fresh filename outside the export.

### Comparing production replays

To compare two finalized production Web players on a deterministic input route, run

```sh
node scripts/compare-web-replay.mjs --before export-a --after export-b --input-sequence route.json --scope full --frames 500 --warmup 180 --seed 42 --out comparison.json
```

The tool verifies both release inventories and clean production runtimes. It loads two WASM
instances, compares the initial state and runs each input through both official JS hosts,
alternating which goes first on every tick. `--scope core` gives both runtimes the
before export's host and game content. Each scope measures the headless command through
observation restoration. The input file contains an array of `InputFrame` objects.
The report records every matched frame, source and input hashes, both timing distributions
and the distribution of per-frame differences. Warmup frames still undergo comparison.
A digest difference stops the run with a nonzero exit status and records the failing tick.
Use a fresh output filename outside the exports for each run.

For games that sample `api.hostTime`, pass `--host-time-tape tape.json`.
Save the `host_time` field from the matching SDK recording as this file. The
tool loads both games with the same replay clock before startup and verifies
that both consumed the entire recording. Match the seed, inputs and frame count
to that recording. The report identifies the tape by its SHA-256 and records
each side's clock mode. A live clock can produce different observations even
with identical inputs and seeds.

`scripts/measure-web-export.mjs` loads one production export in headless Edge
or Chrome, the same way every time, and writes one JSON report: every raw sample
beside its median and p95. Node 22+ and no dependencies.

```powershell
game --project <game> export web --output <new dir> --json
node scripts/measure-web-export.mjs --export <new dir> --output load.json --milestone city.interactive
```

By default it makes 5 cold runs (each a new browser process and profile, so the
HTTP and compiled-code caches are empty), 5 warm runs (one profile primed by a
first load that is kept but not summarized; each run is a new document) and one
profiler pair (the same warm load with `?unone_profile=1` and without it,
alternating which goes first). Every load uses seed 42 (`?seed=`), a 1280×720
viewport at DPR 1, emulated focus, cleared local storage, a muted browser that
is closed at the end, and a loopback server that applies the export's own
`cache_policy` from `export.json` (index.html revalidates, the release
generation is immutable) with ETags. A run waits for the first presented frame,
then for every `--milestone` to be presented, then `--settle-ms` (1000) before
reading everything once.

| Option | Use |
|---|---|
| `--cold N`, `--warm N`, `--profile-pairs N` | How many of each (0 skips a kind). |
| `--milestone NAME` (repeatable) | Wait for the game's `api.profile.mark(NAME)` to be presented and report it. |
| `--viewport 926x428 --dpr 3` | The device shape to emulate. |
| `--network slow-4g` or `LATENCY_MS,DOWN_KBPS,UP_KBPS`, `--cpu-throttle 4` | Browser emulation, recorded as such; not a real phone or radio network. |
| `--cache-control VALUE`, `--compress gzip` | Serve differently from the export's own policy. |
| `--backend main\|worker`, `--seed N` | Override the presentation's backend or the seed. |
| `--timeout-ms`, `--settle-ms`, `--frame-window-ms` | Per-load limit, the wait before sampling, the `unonePlayerPerformance` window. |
| `--keep-storage`, `--allow-development`, `--browser PATH`, `--headed` | Keep saves between runs, measure a development export (marked in the report), choose the browser. |
| `--scenario FILE`, `--scenario-runs N`, `--scenario-profile`, `--no-blank-control` | Drive the game through a scripted scenario: memory per round ([memory over round trips](#memory-over-round-trips---scenario)) and frame windows under load ([frame windows](#frame-time-under-load-frame-windows)); add a profiler-on diagnostic run; skip the blank-page control. |
| `--url PAGE` | Open a page you serve instead of serving `--export`; the player may sit in an iframe of it ([a player inside your page](#a-player-inside-your-page---url)). |
| `--attach URL`, `--attach-target TEXT`, `--device-label TEXT` | Take over one page of a browser that is already running, through its DevTools endpoint, instead of launching one ([a browser that is already running](#a-browser-that-is-already-running---attach)). |
| `--adb-socket auto\|package:NAME\|SOCKET`, `--adb-serial SERIAL`, `--adb PATH` | Find, forward and attach to an Android WebView or Chrome over adb ([Android over adb](#android-webview-or-chrome-over-adb---adb-socket)). |
| `--serve-port PORT` | Fix this tool's server port (default: any free one). |

| Report section | Contents |
|---|---|
| `artifact`, `engine`, `execution` | SHA-256 of export.json, index.html and runtime.json; the WASM and JS hashes (checked against the files before measuring); release root, file count, bytes; the engine source commit and whether it was dirty; variant, build profile, bytecode optimization level and profile mode. A development export is refused unless `--allow-development`. |
| `environment`, `conditions` | Browser product, user agent and flags; GPU as the browser reports it; OS and CPU; viewport, DPR, seed, server cache policy, emulation, `foreground_all_runs`. |
| `clock` | Origin `window.playerBoot`: the export's index.html sets it before any module loads. |
| `runs[]` | One per load. `metrics` holds the flat numbers the summary uses. Beside them: `startup_steps` (start, completion and duration of each startup-screen step: module graph, content, images, fonts, runtime, data, game, renderer, audio, first frame), `navigation`, `wasm` (fetch from Resource Timing, compile and instantiate from timing wrappers), `javascript`, `fonts`, `images` (queue, start, completion and decode per image from `unonePlayerAssets`), `milestones`, `frames` (one `unonePlayerPerformance` window), `memory` (JS heap, WASM linear capacity and image residency, never summed), `long_tasks`, `resources`, `server_requests`, `profile` (profiler-on runs), `foreground`, `console_errors`. |
| `summary` | `cold` and `warm`: for each metric, n, nulls, median, p95, min and max over the successful runs of that kind. `profiler_pairs`: off, on and on minus off. |
| `coverage` | Requested, completed and failed runs per kind, with each failure's error. The process exits 1 when a run failed. |

How to read it:

- Unknown is null, never zero. Sizes the browser hides (a cross-origin or
  opaque-origin response without `Timing-Allow-Origin`) are null, and a zero
  `transferSize` is not taken as a cache hit: `cache` comes from the browser's
  own network log, and `server_requests` shows what actually reached the server.
- Quantiles are per metric across runs of one kind. They are never added to one
  another; a within-run value such as `images.decode_ms_max` or
  `frames.successful_submission_p95_ms` is one number per run like any other.
  p95 is nearest-rank, so over five runs it is the slowest run.
- `player.first_successful_submission_ms` is the player's `first_presented_ms`:
  the startup frame was submitted and confirmed complete. It is not the moment a
  player can act; that is the game's milestone.
- Compare profiler-off runs for acceptance; profiler-on runs locate costs.
- The `split` WASM timing replaces `instantiateStreaming` with exactly the two
  steps it is specified as (`compileStreaming`, then `instantiate`) to time each;
  `--wasm-timing observe` times the original call instead. A worker backend loads
  WASM in a Worker the page cannot see, so its WASM timings are null.
- One machine, one browser, headless: not a phone, not GPU time, not physical
  display. Memory over scene round trips is the scenario mode below; long
  frame-time windows are a separate measurement.

### A player inside your page: `--url`

A game that needs its platform around it (a sandboxed iframe, a local stand-in
for the platform's server functions, a sign-in) is measured on the page that
provides it. Serve that page yourself and pass it with `--url`; keep `--export`
for the export the page serves, which the report hashes:

```powershell
node scripts/measure-web-export.mjs --export <export dir> --url http://127.0.0.1:8080/harness.html `
  --output load.json --milestone city.interactive --viewport 1360x820
```

- The player is the one frame whose document is the export's `index.html`: the
  page itself or an iframe of it, also a sandboxed (opaque-origin) one running in
  its own process. Two players in one page, or a player in an iframe of an
  iframe, fail with `MEASURE_PLAYER_AMBIGUOUS` or `MEASURE_PLAYER_NESTED`.
- Every frame gets the timing wrappers; every read, the heap and the
  `Performance` metrics come from the player frame, so times stay relative to
  its `window.playerBoot`.
- Scenario coordinates are CSS pixels of the player's own viewport, as in a
  plain export; the tool moves pointer input by the iframe's position in the
  page and focuses the iframe before keys, the way a click into it would. Size
  `--viewport` so the iframe has the size the scenario was written for.
- The tool adds `seed`, `backend`, `unone_profile` and `unone_profile_limit` to
  the page's query. The page has to pass them on to the player frame; a profiler
  run whose player has no profiler fails with `MEASURE_PROFILE_NOT_ENABLED`
  instead of being reported as profiled.
- The page's server decides caching and compression, so `--cache-control` and
  `--compress` do not apply, and `server_requests` is null. Storage is cleared
  for the page's origin and a non-opaque player origin; an opaque-origin player
  keeps no storage anyway.
- `runs[].player_frame` says where the player was: its URL, its document origin
  (`"null"` when sandboxed), whether it ran in its own process, and its offset
  and size in the page. The report names the page without its query.
- With the player in its own process, `os.largest_renderer` is usually that
  process, but this is the largest renderer, not necessarily the player's.

### A browser that is already running: `--attach`

On a phone or an emulator the player runs in a browser this tool cannot launch:
an app's WebView, or Chrome for Android. `--attach` takes over one page of a
running browser through its DevTools endpoint instead of launching Edge:

```powershell
node scripts/measure-web-export.mjs --export <export> --output webview.json --attach http://127.0.0.1:9222 `
  --scenario tests/memory-roundtrip-project/frame-tail-touch.scenario.json --device-label "what this device is"
```

- The endpoint is the DevTools HTTP root (`http://HOST:PORT`, what
  `adb forward` gives) or a WebSocket (`ws://…/devtools/browser/…` or
  `ws://…/devtools/page/<id>`). The page is the one whose URL or title contains
  `--attach-target TEXT`; without it, the only page, else the only visible one
  (a WebView says which are shown). Anything else fails with
  `MEASURE_ATTACH_AMBIGUOUS` or `MEASURE_ATTACH_NO_PAGE` and lists the pages; a
  page another DevTools client holds fails with `MEASURE_ATTACH_BUSY`.
- The tool navigates that page to its own server, so the browser must reach
  `http://127.0.0.1:PORT` on this machine (`adb reverse` does that, below) and
  an app WebView must allow cleartext HTTP to it. `--url` works here too.
- No cold runs: `--cold` is refused, because the browser is one process this
  tool did not start. Warm and scenario runs each load a new document in it, so
  its caches and heap carry over from run to run (`conditions.cold`,
  `conditions.warm`, `scenario.conditions.browser` say so).
- The viewport, DPR and touch points are the device's own. `--viewport` and
  `--dpr` override them only when given (`conditions.viewport_overridden`);
  `runs[].page` records inner size, screen size, DPR and `max_touch_points`.
- Touch steps go in as DevTools touch events. A browser that has touch points
  of its own is not emulated; `scenario.conditions.touch_emulation` and
  `scenario.runs[].touch` say which happened. These are events dispatched into
  the browser, not a finger on the screen.
- Before a touch scenario run the tool taps the blank page once and checks a
  pointer event arrived (`scenario.runs[].touch.probe`); if none did, the run
  fails with `MEASURE_TOUCH_NOT_DELIVERED` instead of timing out on a milestone
  later. After a two-finger sequence (a `pinch`), Chrome 150 on Android
  acknowledged DevTools touch commands and delivered none of them to any new
  page for about 10 minutes (9.5 measured); touches in the same page kept
  working. A scenario with a pinch therefore gives one run per measurement
  there: use `--scenario-runs 1`, or wait between measurements.
- DevTools touch is not touch latency on Android. The same map drag in Android
  Chrome on BlueStacks, as DevTools touch events and as
  `adb shell input touchscreen swipe` (Android's own input dispatch), gave
  `input_latency` p50 48.9 ms against 4–6 ms. The difference is all
  `input_delivery` (48.1 ms against 3–5 ms, from the event's own timestamp to
  the page): Chrome holds a DevTools touch about three frames. The engine's
  share (latency minus delivery) was about 0.7 ms either way. Neither path
  includes a touch screen's digitizer or the display. Each move of a DevTools
  touch drag also waits for that delivery, so an 800 ms drag took about 2.5 s.
- OS process memory is not read. DevTools reports the device's process ids,
  and reading those on this machine would name unrelated processes, so scenario
  checkpoints carry `os.supported: false` with `MEASURE_OS_MEMORY_UNAVAILABLE`.
  Player memory owners, the JS heap and DOM counters still come from DevTools.
- The browser is never closed. At the end the page is navigated to
  `about:blank` (the game stops drawing and playing) and the tool disconnects.
- `environment.os` is still the machine that ran the tool.
  `environment.browser.attached` names the endpoint and the page found there;
  `environment.device.label` is what `--device-label` said the device is, and
  `environment.device.reported` what adb read from it.

#### Android WebView or Chrome over adb: `--adb-socket`

```powershell
node scripts/measure-web-export.mjs --export <export> --output webview.json `
  --adb-socket package:<app package> --adb-serial 127.0.0.1:6610 `
  --scenario tests/memory-roundtrip-project/frame-tail-touch.scenario.json `
  --device-label "BlueStacks emulator on this PC (not a phone, not 4G)"
```

- Chromium on Android listens on an abstract socket per browser: an app's
  WebView on `webview_devtools_remote_<pid>` once the app calls
  `WebView.setWebContentsDebuggingEnabled(true)` (debug and test builds),
  Chrome on `chrome_devtools_remote`. `--adb-socket auto` takes the only one,
  `package:<name>` that app's WebView, or name the socket itself.
- The tool runs `adb forward tcp:<free port> localabstract:<socket>` and
  `adb reverse tcp:<server port> tcp:<server port>` (the device's own
  `127.0.0.1` then reaches this tool's server), reads a few build properties
  with `getprop` (maker, model, Android version, ABI, build type and any
  emulator property; no serials or identifiers) and the WebView provider from
  `dumpsys webviewupdate`, and removes both forwards when it is done.
- adb comes from `--adb`, `UNONE_ADB_PATH`, an Android SDK's platform-tools, or
  PATH. BlueStacks ships one as `HD-Adb.exe` in its install folder.
- BlueStacks 16: turn on Android Debug Bridge (settings, or
  `enable_adb_access="1"` in its instance `.conf` while it is closed) and start
  it with `HD-Player.exe --guest --present=embed --chrome=windows`
  (`--instance <name>` opened an empty desktop window that never booted the
  guest). The player forwards a localhost port it probes, not always 5555, to
  the guest's adb: its log in `%LOCALAPPDATA%\BlueStacks_polar\logs` says
  `adb port resolved: 6610`, and `HD-Adb connect 127.0.0.1:6610` makes that the
  serial. Its guest has Chrome and the system WebView but no app whose WebView
  allows debugging; Chrome opens `chrome_devtools_remote` only after its
  first-run screen (which accepts Google's terms) is done.
- Chrome 150's GPU process crashed (SIGSEGV in `CompositorGpuTh`) on the
  first three WebGL loads after each Chrome start, with BlueStacks set to its
  Vulkan renderer (`graphics_renderer="vlcn"`). The player reported the dead
  context as `SHADER_COMPILE_FAILED: engine-program` (empty logs: the
  context-lost event had not arrived yet); it now treats such a failure as a
  suspected loss and waits for the event (see
  [shader materials](shader-materials.md)). For tens of seconds Chrome
  refused new WebGL contexts (`Error creating WebGL context.`). After the third
  crash Chrome turned Vulkan off (`environment.gpu.feature_status.vulkan`
  `enabled_on` → `disabled_off`; an attached report reads the GPU again at the
  end as `environment.gpu_at_end`) and later loads ran, still on the emulated
  GPU through ANGLE. `adb logcat` shows `GPU process exited unexpectedly`.
- `environment.device.reported.emulator` is true only when an emulator
  property is present, and null otherwise: an emulator can report a phone's
  maker and model (BlueStacks does), so a missing marker does not mean a phone.
- An emulator's CPU and GPU are this PC's and the network path is adb reverse,
  not a radio network: label the report with `--device-label` and do not read
  it as a phone or 4G measurement. Keep the PC otherwise idle: a test suite
  on all cores once took the fixture's first submission in BlueStacks from
  about 135 ms to 4–8 s and an empty page's frame p95 to 50–83 ms. Every
  report records how busy this machine was, for any browser: `host.cpu_busy`
  per load and `host_cpu_busy` per frame window and blank control (the busy
  share of all logical CPUs, every process included).

### Memory over round trips: `--scenario`

A scenario drives the exported game with real browser input and samples memory
as it goes. The game marks each screen as usable with `api.profile.mark`; the
scenario presses keys or taps, waits for those marks, and repeats.

```powershell
node scripts/measure-web-export.mjs --export <export> --output memory.json --scenario round-trip.scenario.json
```

```json
{
  "schema": "unone.web-scenario.v1",
  "name": "city-tech-bag",
  "start_mark": "city.interactive",
  "phases": [
    {"name": "menus", "warmup_rounds": 2, "rounds": 20, "steps": [
      {"key": "KeyT"}, {"wait_mark": "tech.interactive"},
      {"key": "KeyB"}, {"wait_mark": "bag.interactive"},
      {"key": "Escape"}, {"wait_mark": "city.interactive"},
      {"wait_ms": 300}
    ]}
  ],
  "settle_ms": 10000,
  "sample_ms": 250
}
```

| Step | Does |
|---|---|
| `{"key": "KeyT"}` | Key down, `hold_ms` (50), key up, as DevTools input events with the browser's `code`, `key` and virtual key code. Codes: `KeyA`–`KeyZ`, `Digit0`–`Digit9`, `F1`–`F12`, `Escape`, `Enter`, `Space`, `Tab`, arrows and modifiers. |
| `{"tap": [x, y]}` | Mouse move, press, `hold_ms`, release at CSS pixels from the player's top-left. Fix the viewport (`--viewport`) when a scenario taps. With `"pointer": "touch"`: one finger down, `hold_ms`, up. |
| `{"drag": {"from": [x, y], "to": [x, y], "ms": 500, "moves": 31}}` | Mouse press at `from`, `moves` evenly timed moves over `ms`, release at `to`. With `"pointer": "touch"` beside `drag`: one finger the same way. |
| `{"pinch": {"at": [x, y], "from": 150, "to": 450, "ms": 500, "moves": 31}}` | Two fingers level with each other around `at`, `from` CSS pixels apart, moving to `to` apart (wider zooms in, narrower out), then both lift. |
| `{"wheel": {"at": [x, y], "dy": 100, "dx": 0, "count": 1, "interval_ms": 16}}` | `count` mouse wheel events at one point, `interval_ms` apart. |
| `{"wait_mark": "name"}` | Wait for the next presentation of that mark after the last one a step saw, up to `timeout_ms` (`step_timeout_ms`, 15000). Not allowed in a frame window's `loop`. |
| `{"wait_ms": 300}` | Stay on the screen. |

A scenario with any touch step (`"pointer": "touch"` or `pinch`) runs with touch
emulation from before the game loads, as `scenario.conditions.touch_emulation`
says: the game sees a touch device with 5 touch points, and the browser handles
touch gestures the way it does on a touch screen. A canvas that lets it
(`touch-action` other than `none`) loses a touch drag to the browser after its
first move (`pointercancel`), and a horizontal swipe can take the tab back a
page; the run then fails with `MEASURE_PLAYER_GONE` instead of waiting for
milestones that will not come. Touch timings come from DevTools touch events
in a desktop browser, not a phone's touch screen.

Each scenario run is a fresh browser: it loads cold, waits for `start_mark`,
takes a baseline checkpoint, runs every phase's warmup rounds (kept, left out of
trends) and measured rounds, then sits idle for `settle_ms` and takes a final
checkpoint. Every round ends with a checkpoint. `--scenario-runs N` repeats the
whole thing; with `--scenario`, cold, warm and profiler-pair runs default to 0.
A run records at most 256 marks, so the scenario refuses more waits than that.

What a checkpoint reads, and the sampler every `sample_ms` between them:

| Source | Metrics |
|---|---|
| `unonePlayerPerformance.snapshot({includeMemory:true}).memory` | One row per owner, flattened to `<owner>.bytes`, `<owner>.entries` and the owner's other counts. See the owner table below. |
| DevTools `Runtime.getHeapUsage`, `Memory.getDOMCounters` | `js_heap.used_bytes`, `js_heap.total_bytes`, `js_heap.backing_storage_bytes` (when the browser reports it), `dom.nodes`, `dom.listeners`, `dom.documents`. Nothing forces a collection. |
| The OS, per browser process (checkpoints only) | `os.<process>.working_set_bytes`, `peak_working_set_bytes` (the OS high-water mark since the process started), `private_bytes`, and on Windows `gpu_dedicated_bytes` and `gpu_shared_bytes` from the GPU process-memory counters. `<process>` is `browser_process`, `gpu_process` or `largest_renderer` (with one page open, the page's renderer). Linux reads `/proc` without GPU memory; other platforms report none. |

The player's owner rows (`includeMemory:true`; the default snapshot leaves them out):

| Owner | What the number is |
|---|---|
| `wasm.linear_memory` | Linear memory capacity. It only grows; it holds the Luau VM, engine state and published buffers. |
| `luau.heap` | The main Luau VM in use, garbage not yet collected included (within `wasm.linear_memory`). Null on a runtime built before this read existed. |
| `images.decoded.resident` | Every decoded image the broker holds, width × height × 4. |
| `images.decoded.active`, `.scene`, `.groups` | Images some consumer leases, the scene plan holds, or preload/load groups hold. Each is within `resident`; they overlap one another. |
| `images.decoded.inactive_cache` | Ready images no owner holds, kept by the bounded LRU (within `resident`, apart from the three above). |
| `canvas_ui.images` | Decoded images the current Canvas UI borrows (within `active`). |
| `gpu.textures`, `gpu.geometries` | three.js live texture and geometry counts. WebGL hides their bytes. |
| `gpu.world_textures`, `gpu.sprite_textures`, `gpu.ui_prefix` | Upload-size estimates and counts of world textures, sprite textures and the GPU UI prefix's textures, meshes and buffers (within `gpu.textures`). |
| `render_targets.drawing_buffer` | Canvas width × height × 4: a lower bound; depth, multisampling and swap chain are not included. `render_targets.post` gives post-processing target sizes when bloom is on. |
| `audio.decoded` | Decoded PCM as 32-bit float per channel. |
| `js.heap` | Null here: read outside the page through DevTools. |

`unmeasured` names what the page cannot see (browser process memory, driver
allocations, browser image copies, compositor buffers), and `failures` counts
image load failures, sprite texture errors and Canvas UI images in error, so a
round trip that broke a displayed image shows up.

The report adds `scenario`: the file's SHA-256 and parsed definition, then per
run a `baseline`, `phases[].rounds[]` (duration, each step with the mark's page
time and `presented_after_input_ms`, the checkpoint's metrics as `end`, the
largest sampled values as `peak`, and the raw OS rows), `phases[].trend`, the
`settled` checkpoint and every raw sample in columns. `trend.end` and
`trend.peak` give, per metric over the measured rounds: first, last, min, max,
the maximum of each half, `second_half_not_higher`, the least-squares
`slope_per_round`, `rounds_increased` and `increased_every_round`.
`scenario.summary` puts each run's baseline, last round, phase peaks and settled
values through the same median and p95 as startup runs.

How to read it:

- Never add owner rows, heaps or processes: `within` and `overlaps` say which
  ones hold the same bytes, and processes share memory the OS counts in each.
- A round's peak is the largest value sampled every `sample_ms`, not a
  continuous high-water mark; only `peak_working_set_bytes` is one.
- `second_half_not_higher` is a fact about this window. A garbage-collected heap
  can rise across rounds and fall later without leaking, and a flat window does
  not prove nothing leaks. Owner counts (`entries`) that keep rising across
  rounds are what to investigate.
- `closed_images` and released bytes are logical releases, not memory the
  browser or OS took back; read the `os.*` rows for that.
- `presented_after_input_ms` includes DevTools input delivery and is measured
  on the page clock; it is a screen-change cost, not a frame-time measurement.

### Trace image bundles across scenario phases

Add `"bundle_trace": {"sample_ms": 100, "expect_released": ["battle-palm"]}` to a scenario. Replace `battle-palm` with a group declared by the measured game, or omit the list to collect evidence only. Run the existing `measure-web-export.mjs --export <export> --scenario <scenario.json> --output <report.json>` command. The trace starts when the scenario takes control of the running player. It samples in the browser and takes an immediate sample at each round, frame phase, presented `wait_mark` and final settle. Run frame benchmarks separately when comparing small changes in frame time.

For a trace-enabled scenario the measurement requests a 20,000-entry Resource Timing buffer before navigation. A player with a running broker can report image loads without a group plan. Checking expected releases requires a group ownership snapshot at the end of the run.

Each `scenario.runs[].bundle_trace` has schema `unone.web-bundle-trace.v1`. Phase indices in `group_events`, `loads`, `resources` and `findings` refer to `phases[]`. An image request can begin in one phase and end in another. A start index of -1 identifies a request already underway at trace start. `draws` records actual increments of the player's skip reasons and errors in each phase. `final_held` lists the image groups holding leases. Ownership snapshots cover the public image-group broker and can miss transitions completed between samples.

To gate image scheduling, set `"bundle_trace": {"max_visible_queue_ms": 16.7}` in the scenario. The optional limit accepts finite milliseconds from 0 to 600000. Each load records its longest continuous wait for a load slot while the renderer needed the image. The phase in which the load finishes receives the sample, including failed and cancelled loads. `phases[].visible_queue` reports the sample count, worst asset ID and duration, and counts of over-budget loads and distinct asset IDs. A phase without observed waits reports a null worst ID and duration. A sample equal to the limit passes. In-flight loads produce a timing row when they finish.

| Finding code | Evidence |
| --- | --- |
| `BUNDLE_REPEATED_IMAGE_DECODE` | Multiple successful loads of the same asset ID each reported a measured decode duration. |
| `BUNDLE_REPEATED_NETWORK_TRANSFER` | Multiple Resource Timing entries for the same exact image URL each reported positive transfer bytes, including headers. Zero and hidden transfer sizes provide no evidence of retransmission. Output URLs omit query strings and fragments. |
| `BUNDLE_GROUP_ERROR`, `BUNDLE_DRAW_ERROR`, `BUNDLE_UI_DIAGNOSTIC_DRAWS` | A group entered the error state, the player counted draw errors, or it skipped draws for UI diagnostics. |
| `BUNDLE_EXPECTED_RELEASE_MISSING`, `BUNDLE_EXPECTED_GROUP_UNKNOWN` | An explicitly expected group still held leases or had an active/error state at the end, or the group was absent from the player's declared groups. These assertions fail the run. |
| `BUNDLE_VISIBLE_QUEUE_BUDGET_EXCEEDED` | A completed timing record exceeded the configured renderer wait budget. Each failing phase reports its worst asset and both counts. |
| `BUNDLE_VISIBLE_QUEUE_UNAVAILABLE`, `BUNDLE_VISIBLE_QUEUE_INCOMPLETE` | The requested queue gate fails if the player lacks the metric, records were overwritten between samples, or a supported reporter supplied an invalid duration. An older player can still run a trace without this gate. |
| `BUNDLE_TRACE_UNAVAILABLE`, `BUNDLE_TRACE_INCOMPLETE`, `BUNDLE_CATALOG_CHANGED` | A required observer was unavailable, timing history exceeded its capacity, or the player replaced its asset catalog. Missing observations stay explicit. |

The collector also works with an existing browser acceptance test. Import `createBundleTrace` from the SDK's `scripts/web-bundle-trace.mjs`, run its source in the player frame, call `mark(label)` after reaching each scene or before triggering its transition, then call `finish()` and write the returned JSON. The collector reads the official player APIs and Resource Timing. The JYRogue project includes a playable field battle, retreat, replay and return example. It also checks that returning to character selection releases the battle, school and nearby town groups. Run this command from that game's checkout.

```sh
node game/tools/battle-bundle-roundtrip.qa.mjs http://127.0.0.1:8279/ ../Unone battle-bundles.json
```

Pass the URL of the running official player and the path to its SDK or Unone checkout. The example uses Chrome and Playwright, and seeds only its own fresh browser context.

### Images larger than they are drawn

`window.unonePlayerImageFit.start()`, play, `.report()` lists each image's pixels
beside the size it was drawn at, its copies on the GPU, and how much is on screen, off
screen and loaded again. Use it when a scene takes much memory or uploads show up in slow
frames; [texture-cache.md](texture-cache.md#which-images-are-larger-than-they-are-drawn)
says what each finding asks for.

### Frame time under load: frame windows

A phase with `window_ms` instead of `rounds` measures frame time while the game
does something. `setup` runs once (it may wait for marks), then `loop` repeats
for `warmup_ms` (3000) and the measured `window_ms` (1000–600000):

```json
{"name": "map-drag",
 "setup": [{"key": "KeyM"}, {"wait_mark": "map.interactive"}],
 "loop": [{"drag": {"from": [300, 360], "to": [980, 360], "ms": 800}},
          {"drag": {"from": [980, 360], "to": [300, 360], "ms": 800}}],
 "window_ms": 30000}
```

During a window the memory sampler pauses and the tool reads the player's own
draw and input rows (`unonePlayerPerformance.snapshot({includeRafSamples:true,includeRafTicks:true})`)
every second (the player keeps 512 rows: 1.4 s at 360 Hz), stitching them by
sequence. A memory checkpoint follows the window.
Per window, `metrics` holds:

| Metric | What it is |
|---|---|
| `submission_interval` | Time between the end of consecutive completed scheduler draws: p50, p95, p99, max (nearest rank) and how many exceed 50 and 100 ms. |
| `raf_interval`, `new_snapshot_interval` | The same over those draws' RAF timestamps, and only over draws that showed a newer world frame. |
| `draw_sync` | Synchronous drawing time of each completed draw (callback end minus start). |
| `tick` | Wall time of the ticks of every RAF callback whose row falls in the window (a callback's ticks count with its draw; a cancelled preparation has no row): p50, p95, p99, max. A game's frame cost as the page paid it. Null from a player whose rows carry no wake. |
| `input_latency` | The player's own input-to-presentation rows inside the window (below). Null on a host that does not report them. |
| `input_delivery` | Of that, the time from the event's own timestamp to the page receiving it: how long the browser held the event before dispatching it. |
| `long_tasks` | Main-thread long tasks (over 50 ms, from a `longtask` observer) that overlap the window: count, total and largest, with up to 100 listed in `long_tasks` beside `metrics`. Null when the browser has no observer, or when the tool's list of 4096 was full before the window ended. Work under 50 ms is not a long task, however many refreshes it blocks. Each listed task is split into the player's RAF callbacks inside it (each callback goes to the task it overlaps most, one with no length to the task holding its instant, a task's end being the next task's start; `callbacks`, their `frames`; `partial` counts callbacks that only overlap it): `ticks` (each tick's wall time), `tick_ms`, `submit_ms` (drawing) and `other_ms` (the rest, never below 0: work the split cannot name). What is unknown is null, never 0: a task's `ticks`, `tick_ms` and `other_ms` when it holds a row from an older player (no wake or ticks), when the window's rows do not report ticks (then there are no totals either), and, with `submit_ms`, when it holds no callback while rows were lost between reads (`rows_missing` above 0). The totals add up the known tasks: `in_raf` (tasks holding a callback), `unknown` (tasks not split), `tick_ms`, `submit_ms`, `other_ms`, `max_ticks` (most ticks in one task) and `max_tick_ms` (the slowest tick inside a long task; null with none). |
| `dropped_steps` | Fixed steps the scheduler dropped during the window. |
| `completed_submissions`, `outcomes`, `rows`, `rows_missing`, `coverage` | Counts, skipped/unknown/error draws, draw rows inside the window, rows lost between reads over all the rows read (the first read reaches back before the window) and up to the player's row count at the last read (0 when stitching was complete), and how much of the window the completed draws span. |

Two controls separate the browser and the player from the game:

- **Blank page**: before loading the game, each run measures an empty page's
  `requestAnimationFrame` intervals for the longest window, in the same browser
  and viewport (`blank_control`). `--no-blank-control` skips it.
- **Minimal player**: put a phase on a screen that draws almost nothing (the
  fixture's `empty` screen), so the same export and runtime give a baseline.

`--scenario-profile` adds one more run with the player profiler on
(`?unone_profile=1&unone_profile_limit=2048`). Each window's `profile` adds up
the profiler's events per event kind and per span with its parent (`update >
backend_request > execute`, `draw > ui_draw`, ...): count, total, share of the
window, p50, p95 and max. It locates where frame time goes; its frame numbers
include the profiler's own cost and are never used for acceptance.

The summary takes each window value across runs (`<phase>.frames.submission_interval.p95_ms`
and so on); percentiles from different windows or runs are never pooled.

How to read it:

- These are host submission and RAF intervals in a headless browser. None of
  them is GPU completion or physical display scanout, and a phone is not
  measured.
- Compare a workload with both controls at the same viewport before blaming the
  game: a gap the blank page also shows comes from the browser or the machine.
- `input_latency` runs from the earliest browser input event a tick consumed to
  the first completed submission presenting that tick. Host-only effects (UI
  scroll, hover) are timed to the same submission.
- A long task is not always one slow frame. When its split shows several ticks,
  the scheduler ran more than one fixed step in that RAF (up to five): a display
  slower than the step does it every RAF (30 Hz runs two 60 Hz steps), and so
  does catching up (as many as fit two steps of time), after ticks that ran past the step if they are the cost
  (`tick` p95 against the step, then the slowest; `game perf` or the development
  build's `runtime.slowest_frames` says what ran in them) or after something
  else held the page if the ticks are cheap (look at the task before it). A
  task with no callback, a `partial` one or mostly `other_ms` is work the split
  cannot name: the browser, another handler, garbage collection, or a callback
  that resumed after awaiting a worker.

`tests/memory-roundtrip-project` is a fixture with image groups and both
scenarios (`round-trip.scenario.json` for memory, `frame-tail.scenario.json` for
frame windows); its README shows the export and measure commands.

## Performance targets: when to optimise and where

The engine measures but cannot know what fast enough is for a game, so it never
judges a measurement on its own. A project states its targets in
`project.unone.json`; every one is optional:

```json
"performance": {
  "p95_frame_ms": 8,
  "startup_ms": 3000,
  "luau_heap_bytes": 67108864,
  "heap_growth_bytes_per_frame": 4096,
  "span_p95_ms": {"ai.pathfind": 1.5},
  "ui_unchanged_nodes_per_frame": 20,
  "frames": 600,
  "input_sequence": "tests/inputs/battle.json"
}
```

`p95_frame_ms` covers the engine's own frame work (script, physics, observe);
host rendering comes on top, so leave it room inside the 16.667 ms fixed step.
`startup_ms` is the sum of the `performance.startup` phases, `span_p95_ms`
holds per-call targets for `api.profile.span` names.
`ui_unchanged_nodes_per_frame` caps how many UI nodes a frame may republish
unchanged, on average (see the next section). `frames` and
`input_sequence` choose the run `verify` measures, so it measures play rather
than an idle opening screen. New projects start with `p95_frame_ms`
16.667; zero, negative or non-finite targets are refused
(`PERFORMANCE_TARGET_INVALID`).

With targets declared, `game perf` (MCP `unone_perf`), `game run` (MCP
`unone_run`) and the `performance` gate of `game verify` warn for each one
missed: `PERF_FRAME_OVER_TARGET`, `PERF_STARTUP_OVER_TARGET`,
`PERF_SPAN_OVER_TARGET`, `PERF_HEAP_OVER_TARGET`,
`PERF_HEAP_GROWTH_OVER_TARGET`, `PERF_UI_UNCHANGED_OVER_TARGET`. Each names
where to start: the frame phase with the largest share and the game's costliest
spans, the slowest startup phase, the spans that grew the heap most, or the
parts of the screen republished unchanged, with a suggested next step in
`suggested_actions`. A span target the measured run never recorded is
`PERF_SPAN_UNMEASURED` (a typo, or play that never reaches it). The verify gate
fails when a target is missed; declare it advisory in `verify.steps` to report
without failing.

Timings mean nothing in a debug build or over fewer than 60 frames, so then
only heap and UI targets are compared, and `perf`/`verify` say why
(`PERF_TARGETS_DEBUG_BUILD`, `PERF_TARGETS_TOO_FEW_FRAMES`). The UI target is
a count, the same in any build and over any number of frames, so it is always
compared. Without any targets, `perf`, and `run` over 60 frames or more, warn
`PERF_TARGETS_UNDECLARED` with the measured numbers to choose from (UI ones
included), and the verify gate is not applicable. `game test` never compares:
its runs are short and share the machine.

### UI rebuilt every frame: `PERF_UI_UNCHANGED_OVER_TARGET`

Also searched as: ui rebuilt every frame, rebuild ui every tick, setRoot every frame, retained ui, virtual dom, ui churn, unchanged ui nodes, republish ui, UI 每幀重建, 介面每幀重建, 每幀 setRoot.

A game that builds its whole UI tree in every `Game.update` and publishes it
with `api.ui.setRoot` (the web/virtual-DOM habit) makes the engine convert,
check and send the same nodes again each frame. The function profiler shows
that as slow view functions, which invites making the rebuild faster. The
cheaper fix is not to rebuild what did not change. So the engine counts it.

Every headless run (`game run`, `game perf`, the verify `performance` gate)
and every developer profile window counts, for each tree `setRoot` publishes,
how its nodes compare with the tree published before it. A node is
**unchanged** when that tree had a node with the same id and the same own
content: kind, rect, text, style and the other fields, its children left out
(they are compared on their own). A node whose id was there with other content
is **changed**; one whose id was not there is **new**. An image batch counts
as one node whatever its quads. The counts are in `performance.presentation.ui`
of the run's or window's report:

| Field | Meaning |
|---|---|
| `ticks` | Frames counted |
| `publications` | Trees `setRoot` accepted and published |
| `skipped_republishes` | `setRoot` calls given the frozen root already published; they cost nothing |
| `nodes_published`, `nodes_unchanged`, `nodes_changed`, `nodes_new` | Nodes of the published trees (the screen root left out) |
| `nodes_parsed`, `nodes_reused` | Of `nodes_published`, the nodes `setRoot` converted and checked, and the nodes it took from subtrees an earlier publication checked (see [what a republish costs](#what-a-republish-costs)) |
| `*_per_tick` | The same divided by `ticks` (null before a frame is counted) |
| `unchanged_share` | `nodes_unchanged / nodes_published` |
| `top_unchanged` | The top-level groups (children of the screen) that republished the most unchanged nodes, most first |

A group joins top-level ids that differ only in trailing number segments
(`settlement-tag-557` and `settlement-tag-558` are group `settlement-tag`), so
copies made per entity or per slot add up. Each lists an `example` id,
`instances` (most top-level nodes of the group in one publication),
`nodes_published`, `nodes_unchanged` and `nodes_unchanged_per_tick`. They are
counts, not times: the same run counts the same, in any build. Players and
development players count nothing outside a profile window.

Declare `performance.ui_unchanged_nodes_per_frame` with a number chosen from
the measured `nodes_unchanged_per_tick`. When a run averages more,
`PERF_UI_UNCHANGED_OVER_TARGET` names the average and the top groups. Then:

- **Static scene content** (ground, buildings, props, map art, shadows) drawn
  as UI nodes belongs in retained world objects: entities with sprites,
  `api.geometry3d`, `api.instances3d`, or a retained image batch
  (`api.ui.imageBatch.define` once, then a node naming it with `content`; see
  [ui-components](ui-components.md)). Created once, they stay until changed.
- **Republish UI only when its model changes.** Keep the root `@unone/ui`
  built (`ui.screen`, frozen) from the last model and pass that same root to
  `setRoot` until something on screen changes: a root already published is not
  converted or checked again (`skipped_republishes` counts these calls). An
  identical `@unone/ui` construction returns the previous frozen node, so
  rebuild only the part whose data changed and the rest is reused.
- **Labels that track entities** (name tags, health bars) go in components
  with `follow={entity=id}`: the host moves them with their entity every frame,
  and the game publishes them again only when their text changes (see
  "Labels that follow an entity" in [ui-components](ui-components.md)).

The Web player already spares the unchanged ones part of the way: it encodes and checks a direct child of the
screen once and uses that again while the child stays equal at its place, and a leaf outside scroll views keeps
its text and geometry keys. What is left is the game's own building of the tree and its conversion from Luau.

Measure again and compare `nodes_unchanged_per_tick` and the groups.

#### What a republish costs

Also searched as: setRoot cost, ui republish cost, ui subtree reuse, ui layers, ui_convert_ms, ui_parse_validate_ms, 介面重發成本.

`setRoot` costs the subtrees that changed, not the size of the tree. Each
node of an accepted tree that is a frozen table, with everything below it
frozen too, is kept with the result of its check. When a later publication
holds the very same table at the same place, that subtree is taken as it was
checked: it is not converted from Luau or parsed again. Only the changed
nodes, the nodes above them up to the screen, and the screen's own list of
children cost conversion and checking. `@unone/ui` nodes are frozen, and an
identical construction returns the same node, so a screen built with the kit
gets this without doing anything else; one text that changes costs that text
and the components that hold it.

A subtree is reusable when all of these hold:

- it is the same frozen table (the same identity, not equal contents), and so
  is everything below it; a plain mutable table anywhere below, such as a live
  virtual list handle, makes it and every node above it convert again;
- it sits at the same nesting depth and in the same coordinate space (stage
  or scroll content) as when it was checked;
- the viewport aspect has not changed (anchored rects resolve against it);
- every retained image batch it draws (`content`) still has the revision it
  was checked against: `api.ui.imageBatch.define` with new contents makes the
  subtrees that draw it parse again.

The checks that span the whole tree stay exact. Node, string and Lua value
budgets add each reused subtree's stored counts; ids must still be unique
across the whole tree, so a new node that takes an id a reused subtree holds is
refused as before; a reused node's `background_for` that names a component
above it is checked against its new ancestors; and a component with `follow`
checks the reused nodes below it. A refused publication changes nothing that
is kept, and reports the same error a full check reports.

`nodes_parsed` and `nodes_reused` count both sides, so a screen whose
`nodes_parsed_per_tick` stays high either rebuilds its nodes as new tables
(build them with `@unone/ui`, or keep and pass the same frozen tables) or
changes them. In a `phase-profile` build, `ui_convert_ms` and
`ui_parse_validate_ms` follow `nodes_parsed`, not `nodes_published`. There
is no separate root per layer (scene, HUD, window): a window that changes
leaves the frozen subtrees of the scene and the HUD reused as they are.

### Meshes rebuilt every frame: `PERF_MESH_REWRITTEN_EVERY_FRAME`

Also searched as: PERF_MESH_REWRITTEN_EVERY_FRAME, meshes_rewritten, geometry3d rewritten every tick, effect mesh every frame, 網格每幀重寫.

The same counts list the world meshes (`api.geometry3d.set`) the game gave
new content with the same number of indices as the frame before:
`presentation.meshes_rewritten`, each with the frames it was rewritten in and
the bytes a frame. A mesh that is only moved (`setTransform`) or set again
with identical content is not counted.

When a mesh is rewritten in at least 90% of 30 or more counted frames, at
4 KB a frame or more, `perf`, `run` and the verify `performance` gate warn
`PERF_MESH_REWRITTEN_EVERY_FRAME`, naming the meshes. It is a hint, never a
missed target. Effects are the usual cause: a ring that grows or a slash that
fades rebuilds every vertex in Luau each frame, and the host copies and
uploads them again. If the picture follows its age, declare an fx kind and
emit it once; the GPU draws it from its age ([timed effects](timed-fx.md)).
Geometry rebuilt from gameplay state stays a mesh.

## Official production-player completion counters

The opt-in Web host trace separates `observation_view`, `observation_utf8` and
`observation_parse`, followed by `world_fields_restore`, `ui_tree_restore`,
`ui_images_restore`, `save_restore` and `publication_commit`. Each restore span
includes validation and any changed-generation decoding/freezing. These marks
are absent when profiling is off. A span named `jobs_dispatch` measures only
work since the preceding mark; it must not be interpreted as job execution.
Compare profiler-disabled runs for acceptance and use separate diagnostic runs
to locate a tail. A long restore span alone does not establish GC as its cause.
Runtime meshes, their packed copies and placements, and data textures travel by
difference (`world-tables-v1`); `world_tables_restore` follows
`world_fields_restore` in a publication that carries them. Changed leased fields additionally emit `world_field/<name>/utf8`, `/parse` and
`/freeze` spans. `world_field_publications` records each field's encoded bytes
and whether it changed; unchanged generations emit `/reuse` without reparsing.
The main Web player can publish a large crowd of ordinary 2D sprites as shared
sprite definitions and exact binary 2D transforms. The host still receives the
usual complete entity map. The profile reports `entity_poses/metadata_decode`
and `entity_poses/restore` in place of the packed entities' JSON decode. Worker
mode and the digested comparison path retain the canonical JSON transport.
The pack carries two revisions. Identical metadata (ids and sprite styles) keeps
`metadata_revision`, so the host does not parse it again; identical metadata and
bit-identical poses keep `revision`, so the host reads no WASM memory and reuses
its previous entity map (or rebuilds only the map around a changed JSON
remainder). With a new `revision` and the same metadata, an entity whose pose
did not change keeps its previous immutable object. `metadata_decode` reports
`changed:false` and zero bytes when nothing was read. Hidden sprites
(`visible:false`) send no pose: their eight pose values ride in the metadata's
`still` list by index into `ids`, so a moving crowd beside a large hidden pool
(a battle's idle slots, a town's off-screen props) reads only the visible poses,
and the hidden entity objects are reused until the metadata itself changes. A
pack may therefore hold zero poses; the crowd threshold counts visible and
hidden sprites together.

Sixteen or more live particles cross the same way in both modes: what the
particles of a play share is JSON once as a style, and each particle is one row of
numbers in memory. The host still receives the usual particle objects, rebuilt on
first read. A digested snapshot keeps the canonical JSON.

With `?unone_profile=1`, the official production host also records one `wake`
event per admitted scheduler RAF in that same bounded profiler ring. The
default limit is 256 events across all kinds; `unone_profile_limit=16..2048`
selects another capacity. Inspect `data-player-profile` or the existing
`window.unonePlayerProfile.report()` accessor. Overwritten records remain
counted, so complete JSON alone does not establish continuous coverage.

| Wake attributes | Meaning |
|---|---|
| `raf_time_ms`, `wake_start_ms`, `wake_end_ms` | Original browser RAF token and the enclosing asynchronous wake body. The body endpoint is captured after preparation finalization but before `onRafEnd`, completion-feed publication and legacy wake observers. |
| `generation`, `generation_end`, `reset_before_wake`, `reset_during_wake` | Clock-generation identity and reset markers captured before observers. The first observed generation has `reset_before_wake=true`. |
| `elapsed_ms`, `acc_before_ms`, `acc_after_elapsed_ms`, `acc_after_ms`, `acc_current_ms` | Actual scheduler elapsed time and debt snapshots. `acc_after_ms` retains the old generation's last admitted/debited debt; `acc_current_ms` can differ after cancellation/reset. Negative debt is retained. |
| `step_ms`, `tolerance_ms`, `max_catch_up_steps`, `due`, `admitted`, `lost`, `actual_steps`, `attempted_steps`, `dropped_delta` | Existing policy and outcomes, without changing them. `actual_steps` counts successful awaited scheduler tick calls; a coalesced request is not necessarily a distinct Core update. |
| `paused`, `paused_end`, `cancelled`, event `status` and sanitized `error_code` | Body state and cancellation/failure classification. A paused UI redraw is distinct from a cancelled preparation. Read `status` when deciding whether a wake failed. |

The `wake` event's own `wall_ms` measures recording the observation, not the
wake body or Core CPU work. Its `wake_start_ms`/`wake_end_ms` attributes enclose
awaited update and draw work, overlap their existing spans and must not be
added to those timings. The endpoint deliberately excludes subsequent feed
and wake observers; their work can still delay the next RAF. A zero-step wake
can redraw an old snapshot, while a later catch-up wake can execute multiple
ticks before one draw. These records help distinguish those cases; they do
not change a freshness gate or establish physical scanout. Healthy wakes omit
`error_code`; genuine errors retain only their sanitized leading code.

Wake recording is off by default: no new diagnostic packet, end-clock read
or Core/worker request is made. The development `PROFILE_WAKE` hook remains
independent and keeps its historical endpoint after `onRafEnd`. A throwing
new diagnostic callback is fenced and counted by the scheduler's read-only
`wakeDiagnosticFailures`; it cannot skip the legacy hook or next RAF. The
main profiler consumer contains record/sink failures and attempts to set
`data-player-profile-error` without stopping the game. No simulation policy,
clock, tolerance, tick count or schedule order is changed. Active profiling
still adds observer work: validate production cadence separately.

The same opt-in host profiler records `ui_asset` events for Canvas image
acquisition and retirement. Event status is `ok`; read the `transition` attribute
(`acquire_ready`, `loading`, `ready`, `failed`, `release` or `stale_result`) for
the asset lifecycle. A ready broker hit attaches synchronously and is never
reported as a new loading interval. Existing draw rows include `ui_composition`,
`ui_loading_count` and bounded-diagnostic counters to link pending draws.

Entry tokens are unique within `ui_asset_trace_epoch`. Origin composition,
asset generation and UI observation frame remain separate from the current
composition, generation, last UI frame, `current_entry` and `current_required`.
An asynchronous completion does not identify the Core frame that completed it.
Asset strings are capped at 128 UTF-16 code units, with full length and explicit
truncation flags; a prefix is not a complete or unique ID.

Reference metadata is capped at 256 assets and transition events at 128 per
composition, with cumulative overflow/failure counters. `current_refs_known`
distinguishes a missing metadata row from known zero references. Ordinary-image
opacity and rectangle/clip counts are descriptive; shared references are
aggregated. Batch references count definition asset-list membership, and
`batch_visibility_tested=false`: no new per-quad visibility scan is performed.
Required references are not necessarily painted pixels. These diagnostics do
not change acquisition, loading, clipping, rendering or resource lifetime.

The internal observer is installed only when profiling is enabled. Disabled
execution creates no diagnostic Map, event attributes, packet or clock read.
Origin tags are weak and scalar-only; they retain no Game node or image alias.
Observer exceptions are isolated from original errors, readiness waiters and
render requests. Disposal disconnects the observer. This is host diagnostics,
not a new Game API, asset-preload policy or FPS acceptance result.

Engine 0.2.0's official Web player exposes a read-only endpoint without enabling
the developer profiler:

```javascript
const sample = window.unonePlayerPerformance.snapshot({windowMs: 1000});
```

The version-1 report is detached and frozen. Querying does not tick, pause,
reset, decode another world, or send a worker command. The default window is
5000 ms; valid windows are finite, positive and at most 60000 ms.

| Fields | Meaning |
|---|---|
| `version`, `session`, `backend` | Schema version 1, successful-load/restart session and runtime backend. Compare deltas within one session. |
| `simulation_frame`, `simulation_time_seconds` | Latest decoded snapshot accepted by the main host, including worker execution. |
| `accepted_publications`, `publication_at_ms` | Count/time of main-host acceptances, not the worker's publication clock. |
| `time_origin_ms`, `queried_at_ms` | Main-host `performance.timeOrigin` and query `performance.now()`; completion timestamps use the same clock. |
| `draw_attempts`, `completed_draws`, `presented_frame_changes` | Attempts, completed world/UI/cursor submissions and changes of submitted simulation frame. Repeated redraws count as submissions, without advancing simulation. |
| `last_presented_snapshot_frame`, `last_completed_at_ms` | Last successful submission's frame/time. Pending/unavailable/incomplete passes cannot update these as successful draws. |
| `completion_contract`, `last_draw_status` | Explicit outcome availability (`available`/`unknown`) and latest result (`completed`/`skipped`/`unknown`/`error`). |
| `skipped_draws`, `unknown_draws`, `error_draws`, `skip_counts` | Non-completion counts, with fixed resource/context/diagnostic reasons. |
| `dropped_steps_total`, `paused` | Session-relative scheduler drops, or null if unavailable; current pause state. |
| `completed_intervals` | Window p95/p99 and coverage endpoints/sample count from a fixed 512-entry numeric ring. |
| `image_assets` | Official image-group holds/budgets, broker residency/reuse/eviction counts and bounded loading totals; null before the optional host accessor exists. Use `unonePlayerAssets.snapshot({includeTimings:true})` for at most 128 image-readiness records. See [image loading diagnostics](web-image-assets.md#loading-diagnostics). |

Measure counter/frame deltas over host wall time. RAF callbacks alone do not
prove rendering; completed submission alone does not prove 60 Hz simulation or
physical scanout. Report unknown/missing evidence as insufficient. The old
periodic `data-player-performance` report remains coarse, while this accessor
reads current counters. Its last dirty UI render cost is not the cost of every
draw. Resource/context skips must not be assigned zero render time.

The foreground official player retains the update → acceptance → draw order
within one originating RAF transaction. It awaits bounded fixed 60 Hz updates,
then submits their accepted snapshot before preparing another tick. Only one
update chain can be in flight; a delayed worker cannot enqueue another update
or claim a completed draw before acceptance. Catch-up is capped at five steps
and excess whole steps are counted as dropped. A bounded timestamp-rounding
tolerance retains negative debt. Paused players may redraw UI, while hidden
time is excluded on resume. Neither 60 simulation steps nor 60 completed
submissions establishes 60 changed presentations; compare all three counters.

A render-first preparation draft was withdrawn before packaging: updating the
next Luau View while the previous view remains visible advances game-owned
private projector/hit caches before input on that view is consumed. The current
input contract has no presented-view revision/history with which to reconstruct
those private caches. Keeping a last-drawn host snapshot alone cannot repair
them. The retained order avoids adding that whole-frame mismatch; it does not
create a new event-time or historical-view input guarantee.

Additional version-1 fields retain the original `completed_intervals` clock and
meaning. They never turn a failed completion-time gate into a passing result:

| Field | Meaning |
|---|---|
| `successful_submission_raf_intervals` | Browser RAF timestamp intervals for explicit successful scheduler RAF submissions. Pending, unknown and failed passes do not count. Repeated snapshots can count. |
| `new_snapshot_raf_intervals` | RAF intervals only when a valid advancing frame is globally first submitted in that RAF. Startup/manual frames already shown, repeats and regressions are excluded. |
| `submit_sync_wall`, `callback_sync_wall` | Actual wall duration of scheduler submission and its known synchronous drawing continuation, measured after awaited preparation. Startup/manual and worker/job waits are excluded. These are nested scopes, not additive CPU totals. |
| `preparation_wall` | Active update-chain elapsed time, including worker/job waits. Cancelled or stale-session chains cannot pollute this distribution. It is not a CPU measurement. |
| `raf_diagnostics` | Per-source and outcome totals, scheduler repeats/regressions/in-flight counts, callback/preparation totals and explicitly nominal deadline estimates. |

Each new distribution uses at most 512 numeric samples and reports max,
percentiles and coverage. Nominal deadlines compare actual work/readiness time
with the supplied RAF timestamp plus its target step budget (normally 16.667 ms).
They are estimates, not GPU, compositor, physical refresh or OS acknowledgements.
Update or draw work can still delay submission, a later RAF or physical scanout.
These diagnostics do not make over-budget work disappear.

Default queries and the existing 30-draw report include summaries only. To
inspect paired events separately from a low-overhead acceptance run:

```javascript
const diagnostic = window.unonePlayerPerformance.snapshot({
  windowMs: 1000,
  includeRafSamples: true,
});
const rows = diagnostic.raf_diagnostics.samples;
```

The opt-in array contains at most 512 detached frozen rows after window
filtering: `source`, `raf_time_ms`, `start_ms`, `end_ms`, `callback_end_ms`,
`snapshot_frame`, `outcome`, `new_snapshot`, `regression` and `in_flight`.
Sources distinguish `scheduler_raf`, `startup`, `manual` and unknown callers.
`end_ms` remains the actual submission attempt's completion clock, never the
RAF timestamp. A real scheduler RAF token survives asynchronous preparation;
its `start_ms` and `callback_end_ms` measure the actual synchronous drawing
continuation, not the elapsed await. Cancelled preparation has no successful
submission/cadence sample. Startup/manual draws retain null RAF fields.
`includeRafSamples`
must be a boolean; unknown public query options fail explicitly.
Each row also carries `sequence`, the draw's running number, so a reader that
queries overlapping windows can stitch rows without duplicates or gaps.
With `includeRafTicks: true` (also a boolean; the default rows, and so the
bounded performance feed, stay as they were) a scheduler RAF row also says what
its callback did before drawing, in fields only the rows that have them carry:
`wake_start_ms` (when the callback began), and when it ran ticks
`preparation_start_ms`, `preparation_end_ms`, `steps` and `tick_ms` (each
awaited tick's wall time to the microsecond, in order, the first eight). They
go on the one row each callback ends (its last submission, else a
`no_submission` row); a submission that recorded two rows (completed, then an
error from work after drawing) carries them on the second. A preparation that
is cancelled (paused or hidden mid-tick, or a tick that threw) has no
submission and so no row, its ticks included. With the default main-thread runtime a callback's ticks and its
drawing are usually one browser task; a tick that awaits a worker job resumes
in a later one, and with `?backend=worker` a tick's wall time is mostly
waiting for the worker. An older player refuses the option; readers retry
without it.

`input_latency` is always present: `admitted` ticks that consumed browser input,
`presented` ones whose frame a completed submission then showed, `pending`,
`dropped` (over 256 pending), and a `distribution` of input-to-presentation
time over the window. The player notes the earliest keyboard, pointer, wheel or
touch event not yet consumed (passive capture listeners that never change
routing); the tick that consumes it records its world frame; the first completed
submission whose presented frame reaches that tick ends the measurement. With
`includeRafSamples:true` it adds `samples`: `input_at_ms`, `delivered_at_ms` (when the page
received the event; the browser can hold an event after stamping it), `tick_frame`,
`presented_at_ms`, `latency_ms` and `sequence`. It is not scanout or GPU time.

`includeMemory:true` (also a boolean) adds `memory`: the player's memory owners
with how they overlap, described under
[memory over round trips](#memory-over-round-trips---scenario). Recording uses
fixed primitive storage and constructs row objects only for the opted-in query.

Unchanged official-player saves use an engine-issued immutable memory lease and
worker generation delta. The host reuses decoded read-only content and its encoded
storage string until replacement, clear, reload or unload. Canonical inspection
still contains the full save. This reduces publication/decode/JS allocation work;
it does not imply that game-owned save generation is allocation-free.

## Developer profiling

### Phase-only opt2 diagnosis

Use the separate `phase-profile` diagnostic runtime when locating Core costs in
an opt2 production workload. Build with `build-web-live.ps1 -Player -PhaseProfile`
and export it as a development artifact. It keeps production bytecode optimization
2 and installs no function sampler, allocation callback or GC callback. Ordinary
sampling development builds retain opt1. Production players expose neither
diagnostic request ABI. Check `runtime.json` (`phase_profile=true`,
`profile_mode="phase-only"`) and the report's `execution.phase_profile` and
`execution.bytecode_optimization_level`; native codegen remains disabled.

```javascript
await window.unoneDeveloper.request({method:"profile.start",sampling:false});
// Run the existing scenario; query after the measured window.
const report = await window.unoneDeveloper.request({method:"profile.stop"});
```

Core/Node uses `profile_start` / `profile_stop` through the existing developer
ABI. `sampling:true` fails `PROFILE_SAMPLING_UNAVAILABLE` in phase-only mode
without starting/resetting a window. `window.vm` reports null values with
`availability="not-collected"`; this mode cannot diagnose Luau GC or functions.
It is a diagnostic artifact, not a production FPS acceptance run. Measure active
versus stopped-window overhead on the same artifact and verify paired canonical
outputs before attributing a production workload.

`window.core_phases` retains the last 1,024 accepted tick attempts, tagged with
attempted/completed world frame. It splits raw UI conversion, typed parse/layout
validation, owned-tree commit/drop and image resource admission. These are
children of `script_total_ms`. `script_outside_measured_ui_ms` includes Luau
wrappers, gameplay and other bindings; it is not pure Luau time. World snapshot,
observation clone, UI clone and host-state clone are children of
`observe_total_ms`. Do not add parent and child spans. Failed attempts are
explicit, manual tools/load/start are excluded, and stop/error freezes the window.
Percentiles use retained attempts; totals span the window. There are no per-node
or per-quad clock reads.

`publication.frames` joins successful world publications by frame and path
(`direct`, `instances`, `retained`, `retained-instances`). Its four disjoint
`phase_order` entries cover canonical encode, exact hash, presentation metadata
and envelope. Retained resources use the same actual encode/hash operations;
diagnosis does not perform a second probe serialization. The ring is bounded to
1,024, with p50/p95/p99 calculated on read. Save preparation, final temporary/
lease retirement and ABI ingress can remain outside these spans. Treat the
outer ABI time minus measured phases as residual, not proof of Luau or GC.

For a separate opt2 function-attribution experiment, build with
`-Player -SamplingProfile`. This is `profile_mode="opt2-sampling"`, with
`execution.sampling_profile=true`; it uses the existing function safe-point
sampler and VM allocation/GC probes. Start with `sampling:true` and compare with
an unsampled window on the same artifact. Unlike phase-only mode it carries
callback overhead, and opt2 inlining can hide small functions. Counts are
safe-point samples, not exact milliseconds; native binding work is not sampled
asynchronously. This artifact is not eligible for production FPS acceptance.
The build script makes `-Development`, `-PhaseProfile` and `-SamplingProfile`
mutually exclusive. If Cargo features are combined directly, phase-only policy
takes precedence and function sampling remains unavailable.

Execution mode is now explicit in `execution` on profile reports and platform /
developer-session metadata. Diagnostic preview builds disable Luau native codegen
even when sampling is off. Pair diagnosis with a no-preview production-mode run;
see [paired validation and Wasm JIT distinctions](runtime-mode-validation.md).

Profiling is an engine primitive. Games keep their rules in Luau; AI chooses experiments and changes from evidence. No engine operation labels a subsystem as the bottleneck or automatically rewrites gameplay.

Web development players and the native developer endpoint accept the same strict requests:

```json
{"method":"profile.start","sampling":true}
{"method":"profile"}
{"method":"profile.stop"}
```

Start after warmup and scenario reset; stop before resetting again. `sampling` defaults to false. Each start creates a new ID and clears core counters; starting while active fails. The first/last frame delimit the measured completed ticks. Stop freezes the window, removes the interrupt callback and leaves gameplay running. Lua update failure also ends sampling. Cached counts carry a separate current frame: counts can change after a window is stopped.

A window also counts what the UI republished: `performance.presentation.ui` holds the window's publications, skipped republishes and published, unchanged, changed and new nodes, per tick and in total, with the top-level groups that republished the most unchanged nodes. These are counts, not times, and only a window counts them in a player (a publication outside one pays a flag check). A high `nodes_unchanged_per_tick` means the game rebuilds UI that did not change; see [UI rebuilt every frame](#ui-rebuilt-every-frame-perf_ui_unchanged_over_target) for what to do.

`profile` and `memory` no longer require a full world snapshot or observation digest. Core counts include packed instance count and unencoded instance bytes. Core frame percentiles retain at most 1,024 samples, while totals span the window. Web host CPU distributions retain at most 2,048 samples, expose total tick/render counts, and separate input transfer, WASM tick/publication, JSON decode and rendering. Native currently returns `host_window: null`; its runtime windows and Lua samples are available, but renderer CPU data is a last-frame value. GPU metrics use their own asynchronous rolling window and are not added to CPU times. The legacy `bridge_ms` includes WASM execution and must not be interpreted as pure transport.

Function attribution needs no game instrumentation. The profiler samples Luau stacks at VM safe points, with clock checks every 64 interrupts and at least 1 ms between samples. Each function has source, definition line, name, self sample count and inclusive sample count; stacks are leaf-first. Inclusive counts deduplicate recursive occurrences within a sample. Anonymous functions use source/line identity. Limits are 16,384 function keys, 4,096 stack keys (8,192 allocation stacks) and depth 32; overflow and truncation are explicit counters.

These are **sample counts, not exact milliseconds or call counts**. Safe-point distribution, short functions, inlining, native calls and garbage collection can bias attribution. There is no asynchronous sampling inside native execution. The hook itself has overhead, even when no sample is retained. Use sampling to locate candidates, then disable it for performance comparisons. No clock or timing result is exposed to gameplay or added to observation digests. Production players have no profiling request ABI or installed sampling hook.

### Which functions allocate

A window started with `sampling:true` also says which Luau functions allocate.
Every byte counted in `vm.allocation_growth_bytes` is credited, at the next VM
safe point, to the stack running there: `allocated_bytes` and `allocations` go
to its leaf function, `inclusive_allocated_bytes` to every function on it.
`allocation_stacks` lists the stacks that allocated, largest first, leaf first,
with their `bytes` and `allocations`. Unlike time samples these are not
sampled: each update's growth is credited in full, except what happens after
its last safe point, which `vm.allocation_attribution.unattributed_bytes`
reports (with `dropped_bytes` and `unlisted_stack_bytes` when a limit is reached).

A function's own share includes what the engine calls it made returned to it:
tables, strings and buffers made by `api` functions are Luau allocations of
the caller. An allocation just before a call can land on the callee's first
safe point. Every safe point after an allocation walks the stack, which slows
the update; the time sampler's clock stands still during those walks, so time
samples are not drawn toward allocating functions, but compare timings with
sampling off. Without sampling, `vm.allocation_attribution.status` is
`not-collected` and the lists are empty.

For a repeatable exported-WASM CPU experiment:

```powershell
node scripts/profile-player.mjs --export <development-export> --warmup 30 --frames 180 --repeats 3 --output baseline.json
node scripts/profile-player.mjs --export <development-export> --warmup 30 --frames 180 --repeats 1 --sampling --output functions.json
node scripts/compare-player.mjs --before <baseline-export> --after <candidate-export> --output comparison.json
```

The runner loads the actual exported payload, fixes seed/input, reloads for each repetition, records artifact hashes, raw phase samples and observation-digest checkpoints. It excludes renderer, GPU, RAF scheduling and recording. A CPU throughput improvement is not a measured browser FPS improvement. Compare repeated unsampled runs and digest checkpoints, then validate the real browser separately. Compare sampled/unsampled runs on the same artifact to quantify collection overhead.

The comparison runner alternates before/after order across fresh Node processes, uses the median of each run's mean CPU cost, and rejects mismatched digest checkpoints. Percent reductions from separate experiments must not be added together. The human Profile tab exposes start/stop and automatic Lua sampling through the same API; function rows show self and inclusive sample counts. Tool-registry polling is also lightweight and no longer serializes the world.

Worked example: [Legion Fall measurements](legion-fall-optimization.md). Transport details: [WASM memory instances](instance-memory-transport.md). Future game-owned kernels: [WASM compute proposal](proposals/wasm-compute-v1.md), not an implemented API.

For frame pacing, `host_window.render_cadence` reports bounded render-completion interval distributions plus total intervals exceeding 16.667 ms. These are CPU completion times, not verified display presentation. Use an unpaused foreground player; do not interpret paused renders as gameplay FPS. An average above 60 does not imply a stable 60 Hz cadence.

The Node runners accept `--checkpoint-every 1` for every-tick behavior comparison and `--setup-requests path.json` for up to 64 strict core Developer requests after each fresh load and before warmup. Discover control revisions first; an invalid or stale setup fails explicitly. Setup requests are recorded in the report. Use a game's own no-death stress control to keep population constant, and report both mean and p95 costs. The comparison summary includes both; reducing spikes is distinct from reducing total work.

`publication` now separates canonical encoding, exact SHA-256/cache work, presentation conversion and envelope output on the Web bridge. It shares the core window ID and reports bounded samples plus total byte/work counters. Native returns null. See [the cache contract](canonical-hash-cache.md) and [the tool review](performance-tools-review.md).

`runtime.slowest_frame.frame` is the completed world frame (older reports used the window's sample index). `runtime.slowest_frames` holds the window's eight slowest frames with the spans each ran (see "Which spans made a frame slow"). `host_window.dropped_steps_delta` excludes events before the window and becomes null for unavailable/reset counters. It freezes on stop.

Use `--no-profile-window` for before/after throughput comparisons without active publication timers. This does not remove the engine's existing passive runtime timing. For overhead assessment on the same export, `compare-player.mjs --before-profile-window disabled --after-profile-window enabled` records both conditions. `repeat_variation` exposes each pair's change and the observed range; mixed signs are not a reliable optimization result. `--sampling` cannot be combined with `--no-profile-window`.

Profiler output correction: luau_positive_heap_delta_bytes_per_frame measures positive net heap growth, not total allocation throughput. It replaces the misleading allocation key in new builds. See [proposal review and migration](performance-proposal-review.md); canonical replay bytes are unchanged.

## AI-readable wake timeline and VM metrics

Development player `describe.profiling` discovers report paths. Use the existing
`profile.start` / `profile` / `profile.stop` API; the human panel reads exactly the
same data. Core/Node requests use `profile_start` / `profile_stop` spelling.

- `host_window.timeline.wakes`: last 120 settled RAF/watchdog wakes, including
  scheduling, callback start/end, RAF timestamp, step/catch-up/drop result and
  bounded error text. The failed wake is recorded before error handling freezes
  the host window. Cancelled/hidden wakes have no callback span.
- `timeline.ticks`: last 360 ticks with completed world `frame`, start/end and
  input, WASM tick/publication, decode, post-tick CPU spans. Post-tick includes
  audio synchronization and save JSON/localStorage. Exceptions before completion
  appear in the wake error; they do not invent a successful tick span.
- `timeline.renders`: last 120 full draw-call spans with world frame and paused
  flag. `render_ms` covers renderer + DOM UI; span duration also includes metric
  collection and frame-attribute updates. Manual draws need not have a wake.
- All host times use this page's `performance.now()` clock. Join host ticks to
  `window.vm.frames` by world frame, not by subtracting Rust and JS timestamps.
  Total counts expose truncation relative to retained sample lengths. Stop
  freezes data; restart clears all traces. Read occasionally or after stop;
  repeatedly serializing a profile is itself work.

`window.vm` is available in native and development WASM builds. It measures only
the Luau update call (including its engine callbacks), not load/start or manually
invoked developer tools. `frames[].completed=false` identifies a failed script
update; its frame is the attempted next world frame. Totals span the window;
per-frame details retain the most recent 1,024 attempted updates.

`allocation_growth_bytes` sums `max(new_size-old_size,0)` from successful Luau
allocation/reallocation callbacks. `allocation_growth_events` counts positive
growth requests. This captures allocation churn even when objects die within
the same update. It is not heap delta, retained memory, allocator page overhead,
freed bytes, or Rust/JS allocation volume. Native and WASM object sizes can differ.

`incremental_gc_ms`, `incremental_gc_steps`, and `incremental_gc_max_step_ms`
measure paired Luau incremental-GC interrupts, including automatic assists.
They measure wall time within the update, with instrumentation overhead. They
are already inside script CPU time: **do not add them again**. Luau full GC does
not emit these pairs. `full_gc_ms`, `js_gc_ms`, and `rust_allocation_bytes` remain
null, while the report's versioned `availability` map labels each capability as
`unsupported`, `not-applicable`, or `not-collected`; unavailable values are
never encoded as zero. A RAF gap alone cannot prove GC, queue blocking, or actual display
presentation. GPU timing remains separate.

A supported GC step may report 0 ms when shorter than the host clock resolution;
its step count still increases. Zero measured time does not prove zero work.

Hooks exist only during a profiled update and are restored on errors. They chain
the existing function sampler and preserve mlua's callback userdata. No timing
enters Lua or canonical observations. The callback interpretation is audited
against vendored Luau 709 (`lmem.cpp`, `lgc.cpp`); dependency upgrades must recheck
the callback pairing and allocation semantics. Production does not compile the
VM probe or include the host profile module. See [validation](profiler-tools-validation.md).

## GPU time of the native player

A phone gets hot from its GPU first. `--gpu-times` times every pass of every
frame, where the adapter can (`TIMESTAMP_QUERY`; Metal and most desktop ones).
The report's `gpu_passes` has mean and p95 for each pass and for `frame`, all of
them together. On a GPU that draws in tiles, passes overlap: `frame` is the
number to compare, and it is less than their sum. `until_screen` is the same without
the last pass, which paints the screen itself. Every time is that of the GPU's clock at
the moment: with little to do it runs at a third of its speed. `gauge` is a work that is
always the same, 0.1 ms on an M4 at full speed, so multiply by `0.1 / gauge` before you
compare two builds, and take turns between them.

`--offscreen` (macOS) draws to no window, so it needs neither a display nor
somebody signed in at it, and it is not held to the display's rate.
`--pixel-ratio 3` gives it a phone's screen:

```sh
unone-native-player --root game --input-sequence fight.inputs.json --save fight.save.json \
  --live-resources --fixed-tick --warmup 0 --prewarm-ticks 0 --frames 360 \
  --width 2778 --height 1284 --offscreen --pixel-ratio 3 --gpu-times --report fight.json
```

An Apple M4 has the same kind of GPU as an iPhone and is about four times as
fast, so what it saves the phone saves too. Compare runs of the same input and
the same frames. Nothing else should use the GPU meanwhile.

To see where it goes, take the same fight at several `--pixel-ratio`s: what
does not shrink with the pixels are the vertices. `world_last_frame` in the
report has the size the world was drawn at and every visible mesh with its
triangles, those with the most first, so it says which one a
[simpler version](geometry3d.md#simpler-copies-far-away) would help, and how
many copies of each level were drawn. `--capture-dir <new-directory>
--capture-frame 150` keeps a picture of that frame alone, to compare two builds.

To see what one material costs, take the same frames with its `fragment` replaced by a flat colour, and measure
before changing it. In sea-fortress the suspects were `textureGrad`, the colour curve after each read and the size of the
pictures; each of them taken out saved nothing that could be told from two runs of the same game. The painted sea
was half of it, for what it works out at every pixel.

### What a game holds and asks of the device

The report's `picture_memory` says what the pictures on the GPU take, by what they are for: the pages' own pictures, the
atlas of what pages paint (`page_tiles`; `page_tiles_atlas` has its side and how much of it is in use), letters, and the world's.

An embedding App asks a running game with `unone_player_load`: the GPU's time for a frame since it asked last, draw calls,
the share of the screen's width the world is drawn at, and the memory of the scripts, the GPU and the whole process. One
frame in four is timed for it, which costs nothing that could be measured.

### Back from the background

`--away 250` (with `--offscreen`) sends the game to the background after that frame and brings it back at once. The player
prints what was on the GPU before, what of it stayed, and how long the first frame after it took:

```
UNONE_AWAY after=250 gpu_mib=204 away_mib=191 kept=true first_frame_ms=9.1
```

`UNONE_AWAY=offer` lets the system take the pictures, as iOS may once the app sleeps, and `UNONE_AWAY=suspend` lets go of
everything, as a host does that needs the memory. `UNONE_AWAY=short` stays and says the system is short of memory: pictures
the game does not show go (`away_mib` is then what is left after the next frame). The player says how much that was in any run, on a phone too:
`UNONE_PICTURES_LET_GO: 31 MB`. `UNONE_AWAY_SECONDS=10` stays
away that long, to look at the process from outside (`footprint`). See [decision 0066](decisions/0066-a-game-in-the-background-keeps-its-pictures.md).

What the player does by itself:

- It draws a 3D world with at most two pixels to a point, as the Web player
  does, and the UI with all the screen has. A game whose post chain is off, or
  that uses projected geometry, is drawn at the screen's full size.
  [`scale` and `min_scale`](render-pipeline.md#a-smaller-world) draw it smaller
  still, always or only while the GPU cannot keep up. A game that says neither
  goes down to 0.625 of its size before it is late.
- Only a cutout material can drop a pixel (`discard`). Any other opaque one is
  shaded once for each pixel, however many surfaces lie behind it.
- When a frame needs several ticks to catch up, `api.application.presenting()`
  is true only in the last of them. A game that leaves its drawing out of the
  others gets back to full speed sooner.

### Rules and drawing on their own threads

The native player runs the game's rules on a thread of its own. While both fit into
one frame it waits for a tick and draws it in that frame. When three frames
in a row take over 11 ms, it begins the next tick while it draws the last one:
a frame then takes as long as the longer of the two, and a tick shows one frame
later. After 300 frames of under 8 ms it goes back.

`--rules beside` and `--rules inline` hold it to one of the two, to compare them.
With a recorded input, `--fixed-tick` or a tool that wants the same run every time it
stays `inline` unless told. The report's `rules` says which it was (`mode`) and how
many frames had a tick beside them (`frames_beside`).

### What the native player does beside the frames

A frame of a running game waits for none of these; what is not ready is shown some
frames later, and the picture before stays until then.

- **Letters.** Each letter of a face and size is painted once into a page on the GPU
  and drawn as a small quad from there. New words cost a quad for each letter, and
  another colour or strength costs nothing: a number that counts or fades in a fight
  paints no picture. When the page is full, a new one is filled with what is shown and
  takes its place. Words with a box behind or around them, and emoji, keep a picture
  of their own.
- **UI pictures** are read, decoded, given their smaller sizes and put into GPU memory
  on a thread of their own. A new page takes the place of the old one when all of it
  is there, after half a second at the latest.
- **Data files** marked `on_demand` and **music** are read when they are first asked
  for, and none of them is kept in the package afterwards: the game holds what it made
  of them. A sound effect is read in the frame that plays it first.
- **Saves** are written by their own thread, the newest one only when several wait.
- **Shader programs** and world pictures: see [3D geometry](geometry3d.md#shader-programs).

In a tool run (a recorded input, `--headless`, `--frames N`) without `--live-resources`
all of this happens at once, in the frame that asks, so the run repeats exactly.

### Every frame of a long run

An average, a p95 or a p99 hides the one frame in five hundred that a player feels.
`--frame-log <file.tsv>` writes a line for every frame, and `scripts/frame-log.mjs`
tells of each late one what took its time:

```sh
unone-native-player --root game --input-sequence none.json --live-resources --fixed-tick \
  --warmup 0 --prewarm-ticks 0 --frames 440000 --offscreen --pixel-ratio 3 \
  --width 2778 --height 1284 --frame-log run.tsv
node scripts/frame-log.mjs run.tsv --cpu 2 --gpu 4 --list 40
```

| Column | Meaning |
|---|---|
| `interval_ms`, `work_ms`, `waited_ms` | Since the frame before; this frame's own time; the wait for the display besides |
| `rules_ms`, `tick_wait_ms` | The ticks this frame shows; how long the drawing stood waiting for them |
| `pictures_ms`, `sound_ms`, `draw_ms` | World pictures, sounds, everything the renderer did |
| `worked_ms`, `rules_worked_ms` | What the processor really worked for the drawing thread and for the tick |
| `gpu_ms` | With `--gpu-times`, where the adapter can |
| `heap_bytes`, `gpu_bytes`, `draws` | The scripts' memory, GPU memory (Apple only), draw calls |
| `world`, `gpu_speed` | The share of the width a 3D world is drawn at; how fast the GPU ran lately, of the fastest it can. With little to do it slows down, so compare `gpu_ms` × `gpu_speed` |
| `mark` | The game's observation `frame_mark`, when it changed |
| `phases` | The renderer's phases over 0.3 ms, and `built:` with the materials a frame stood still for |

- `--cpu 2 --gpu 4` asks what a machine would show whose processor is two times and
  whose GPU four times slower: roughly an iPhone, from a Mac with an M4.
- A late frame is `disturbed` when the time on the clock is not the time worked: another
  program had the processor. Run it again before looking for it in the game.
- The rounds come from the mark. A game that plays itself sets
  `api.observation.set("frame_mark", "round 3 fight")`; then the first table has the
  heap, its collections and the GPU memory of each round beside the ones before.

### What a round leaves behind

A heap that ends each round higher than the last is not yet a leak: a game keeps what it
has seen once. Compare what is left right after a full collection. `--heap-dumps
<new-directory>` writes that whenever the number after `round` in `frame_mark` changes,
and `scripts/heap-dump.mjs` tells what holds it, or what grew between two rounds:

```sh
node scripts/heap-dump.mjs heap/round-2.json heap/round-5.json --depth 4 --list 40
```

It counts each thing for the first place it is reached from. The process itself is
larger than the heap: read its size beside the run (`ps -o rss`, on macOS
`top -l 1 -stats mem`), after the first round, for the first one fills the caches.

## Native Sprite renderer measurements

Native reports expose `renderer_cpu_phases.sprite_prepare` (painter ordering and
instance packing) and `sprite_upload` (CPU buffer comparison/update and camera
uniform update). Both are contained in `prepare`; do not add them a second time
or interpret them as GPU duration. Unchanged packed instances skip GPU uploads.
The final capture's draw/instance counters describe one redraw, not the sum of
the presentation and screenshot passes.

Use `scripts/benchmark-native-sprites.mjs` with before/after release executables,
then `scripts/compare-native-sprites.mjs` to reject changed end-frame pixels or
simulation state. `scripts/smoke-native-sprites-android.mjs` runs the same packages
in an isolated Android test app. See [measured results, limitations and the
cross-backend color gap](evidence/2026-09-19-native-sprite-performance.md).
