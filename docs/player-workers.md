# Rules beside the page, and performance evidence

Every Web game runs its simulation in a Worker and draws on the page, so a frame
takes as long as the longer of the two and not their sum. Nothing is declared for
it and nothing turns it off ([decision 0071](decisions/0071-a-web-game-runs-its-rules-beside-the-page.md)).
The result of a tick shows one frame later than it would on the page. Where no
Worker opens, or one does not answer within ten seconds, the page runs the
simulation itself, says `RUNTIME_WORKER_UNAVAILABLE` in the console, and the game
plays as it would have. A project of before may still name `runtime_backend` in
`player.presentation.json`; it is read and has no effect. The native player
[does the same by itself](profiling.md#rules-and-drawing-on-their-own-threads).

A sandboxed frame without `allow-same-origin` may not open a Worker by its address.
The player opens every Worker it needs there through a script of its own
(`web/shared/open-worker.mjs`), which the page's Content-Security-Policy has to allow:
`worker-src blob:`. The page compiles the WebAssembly while it loads pictures and
fonts, and hands the compiled module to the Worker. Such a frame has no browser
cache either, so the page asks for the Worker's two scripts with everything else it
opens with and hands them over as text; an export joins the simulation's Worker into
one script for that. Left to itself the Worker would ask for three files in a row,
half a second on a line that takes 150 ms there and back.

A tick crosses from the Worker by what changed in it: an entity whose values are those
of the last tick stays the page's own frozen object, and so does every direct child of
the screen that is byte for byte one of the last screen's, wherever it stood there
(`web/shared/instance-transfer.mjs`, `ui-tree-publication.mjs`). What drawing worked out
for a node therefore holds until the node itself changes. So a pool of hidden entities
costs nothing while it waits, and a number that appears in the middle of a list does
not make the rest of the list new.

The exported main-thread player and simulation Worker use the same command adapter.
Input, pause/step, project restart, save data and development commands pass through
an ordered bounded queue. RAF rendering stays separate from async simulation;
only one simulation tick runs at a time. Hidden/pause time is not simulated later.
After a command the Worker collects the scripts' garbage, a little at a time, until the
next one comes or none is left ([decision 0063](decisions/0063-garbage-is-collected-between-ticks.md)).
A simulation Worker is distinct from the optional compute Worker pool for Jobs.
Production strips the developer panel/ABI; Job execution is runtime functionality.

The Web player uses two clocks. The simulation advances at its configured
step. A display RAF samples the latest published frame and never waits for a
running command. Several refreshes can reuse a frame, and several updates can
finish before a refresh. A blocked main thread still delays both callbacks with
the page's own simulation, which only a page without a Worker has.

Where frames come, a tick that is due starts with one: ticks on a timer drift
across the refresh, and then frames without a new tick alternate with frames
that skip one. The main-thread backend shows the tick in the frame that started
it, a Worker's result in the next one. A deadline timer runs the ticks when no
frame comes within 25 ms, and when ticks take so long (half their step on the
main thread, three quarters in a Worker) that waiting for frames would lose
some.

`createPlaybackClocks` owns scheduling. The host selects play, draw-only or
stopped. The presentation lifecycle holds play during context loss, visibility
changes, or replacement until a complete redraw. A browser intersection
observer also suspends offscreen game canvases, where RAF may stop independently
of timers. The host checks surface availability before each simulation command. A separate host pause survives
the redraw. UI hit regions and the camera for pointer projection change with the
frame on screen: when a draw painted the new world, UI and cursor. A picture
that is still loading or failed leaves a hole in that frame and does not hold
them back. A draw that painted nothing, or whose UI pass kept its old picture
(`ui_held`), does.

Draw-only mode parks the display after a complete frame. A new publication,
viewport change or UI asset invalidation requests another frame. Live play
keeps its display callback at display cadence, but a display faster than the
simulation does not draw a publication again that is on screen, whole. It does
with interpolation, a presentation hook, render extensions or a custom renderer,
which can move between publications, and after a draw that was not complete.
So `completed_draws` follows the publications there, not the refresh rate.
The renderer's immutable entity projection can reuse unchanged objects from
the previous publication in this session. It compares projected fields by
value, so mutating a simulation object in place cannot alter an older frame.
Tables that keep their entries (runtime meshes, their copies and placements,
which of those are drawn, data textures) keep them here too: an entry that did
not change is the same frozen object with the same handles in the next frame,
and is neither copied nor compared again. Other packed resources use
publication-specific handles.

`simulate_ahead: true` in `player.presentation.json` batches the due
ticks into one command and allows the Worker to prepare a tick early when
work approaches a step. It can add input latency. Ordered physical input
is unsupported in this mode. With either setting the scheduler bounds catch-up
by recent tick cost and the step limit. A long pause never becomes a backlog.

To compare in one export, open it with
`?backend=worker&ahead=1` and `?backend=worker&ahead=0`, or `?backend=main`.

`interpolation: true` opts into presentation-only 3D transform interpolation.
Packed batches require explicit `interpolate_instances: ["batch_id"]` and stable
row identity/order. Count/asset changes snap. No extrapolation or simulation/hash
changes occur. Interpolation deliberately adds a publication interval of visual
latency and incurs CPU/GPU upload work; leave it off unless measurements justify
it. Camera, animation and 2D interpolation are not implemented here.

Worker instance publication copies only changed batch revisions, transfers buffers
and recycles replaced ones. Pool cap: 32 buffers / 16 MiB. World JSON still crosses
the boundary; this does not eliminate canonical serialization or all transfer cost.

## Repeatable performance gates

`node scripts/verify-performance-budget.mjs baseline.json candidate.json budgets.json report.json`

Evidence format: `version: 1`, `case` with project, seed, profile (`release`),
device, viewport and simulation_hz, and at least three `runs`. Each run contains
`ticks`, the canonical `digest` (`sha256:...`) and numeric `metrics`. Name metrics
explicitly, e.g. `host_tick_elapsed_p95_ms`, not ambiguous CPU/FPS claims.
Budgets are an array of `{metric, direction: "lower" | "higher",
max_regression_percent, absolute_limit?}`. The tool rejects missing measurements,
case mismatches and changed end-tick digests; it reports medians and run ranges.
It does not claim statistical significance. Browser render cadence is not proven
display FPS. An async tick span includes queue/barrier waiting; use executor traces
for attribution. Unsupported JS GC or allocation measurements must remain missing,
not fabricated zeros. This tool compares captured evidence; it is not yet a full
automated device-farm capture pipeline.
