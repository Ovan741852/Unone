//! The `api.profile` descriptors. Their bindings are in
//! runtime/bindings/profile.rs.

use super::{descriptor, parameter};
use crate::api::ApiDescriptor;

pub(super) fn descriptors() -> Vec<ApiDescriptor> {
    vec![
        descriptor(
            "profile.span",
            "diagnostics",
            "Run a function and record its wall time and Luau heap growth under a name; returns the function's results.",
            "Find which part of the game's own Luau is slow. Read the result with game perf, game run --json (performance.spans) or session perf.",
            "Never returns a time to the game, so a run is identical with or without spans. Spans are inclusive of nested spans; the function cannot yield. Do not time code with api.hostTime or report timings through observations.",
            vec![
                parameter("name", "string", "1-64 printable characters; at most 256 distinct span and counter names are kept"),
                parameter("fn", "() -> ...any", "The work to measure"),
            ],
            "...any (fn's results)",
            vec!["None beyond fn's own effects"],
            "Recorded on return; errors from fn propagate after recording. Works in every build, so instrumented code ships unchanged.",
            vec!["PROFILE_NAME_INVALID"],
            "local path = api.profile.span('ai.pathfind', function() return findPath(a, b) end)",
            vec!["profile.count"],
        ),
        descriptor(
            "profile.count",
            "diagnostics",
            "Add to a named per-frame counter (default 1).",
            "Count work per frame: nodes visited, cache hits, rebuilt meshes. Read totals and per-frame mean/max with game perf or game run --json (performance.counters).",
            "Counters never reach observations, digests or replays; use observations only for gameplay facts.",
            vec![parameter("name", "string", "1-64 printable characters"), parameter("n", "number?", "Finite amount, default 1")],
            "nil",
            vec!["None"],
            "Each frame's value closes when the frame ends.",
            vec!["PROFILE_NAME_INVALID", "PROFILE_COUNT_INVALID"],
            "api.profile.count('ai.nodes', visited)",
            vec!["profile.span"],
        ),
        descriptor(
            "profile.mark",
            "diagnostics",
            "Declare a milestone the game defines (city interactive, 主城可操作, level loaded) so load and startup measurements can stop at it.",
            "Call once when the game reaches a state it considers reached: the first screen a player can use, a scene that finished loading. The engine records the world frame; the official Web player adds when it accepted that frame and when it first presented it (unonePlayerPerformance.snapshot().milestones), and scripts/measure-web-export.mjs --milestone <name> waits for it. game perf and game run --json list marks with their frames (performance.marks).",
            "Not a per-frame event log: at most 256 marks are kept per run and later ones are counted as dropped. Never returns anything to the game and never reaches observations, digests or replays. The game owns the meaning; the engine does not judge whether the state was really usable.",
            vec![parameter("name", "string", "1-64 printable characters; the game's own milestone name")],
            "nil",
            vec!["None"],
            "Records the frame the current update produces (the loaded frame, 0, from the top level or Game.start). A host clock is added only by hosts that present frames.",
            vec!["PROFILE_NAME_INVALID"],
            "api.profile.mark('city.interactive')",
            vec!["profile.span", "profile.count"],
        ),
    ]
}
