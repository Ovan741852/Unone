# Optional async player and performance evidence

`player.presentation.json` selects `runtime_backend: "main" | "worker"`. The
exported main-thread player and simulation Worker use the same command adapter.
Input, pause/step, project restart, save data and development commands pass through
an ordered bounded queue. RAF rendering stays separate from async simulation;
only one simulation tick runs at a time. Hidden/pause time is not simulated later.
A simulation Worker is distinct from the optional compute Worker pool for Jobs.
Production strips the developer panel/ABI; Job execution is runtime functionality.

`simulate_ahead: true` (with `runtime_backend: "worker"`) lets the Worker run the
next ticks while the page draws the current ones. By default a RAF waits for its
ticks and then draws, so a tick and a draw must fit one frame together; ahead,
each needs to fit on its own. Each RAF accepts the ticks started by the previous
one, starts every tick now due as one command, and draws. The cost is one more
frame between input and its picture, and a world coordinate taken from the pointer
may come from a camera one frame newer than the picture. Simulation, input order
and tick count stay the same. It
suits a heavy scene whose tick plus draw exceed a frame; leave it off when both
already fit, or when input must reach the screen as early as possible. Ordered
physical input is not supported with it.

Ticks that now and then outlast a frame would still lose one each. From the first
tick that keeps the Worker longer than 80% of a step, the page therefore keeps one
finished tick in hand: the next starts as soon as the last is accepted, so a long
tick may borrow time from its short neighbours. That is one more frame from input
to picture, and it ends after 120 shorter ticks in a row. It cannot help when the
average tick is longer than a step.

When ticks run late, a RAF makes up as many as take two steps of time at the pace
of the last ones, from one to five, in both orders. Ticks that take longer than a
step cannot be made up at all, so the game runs slower for as long as they last
and keeps showing a frame per tick. Five at a time would show a fifth of the
frames for the same lateness.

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
