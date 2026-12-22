//! Where a frame's time goes, and how much of everything a frame carries.
//!
//! An author who cannot profile cannot optimise. The engine owns the phases of
//! a frame, so it is the only thing that can say whether a slow game is slow in
//! its own Luau, in physics, or in publishing its state.
//!
//! Timings are wall clock, so they are deliberately kept out of `WorldSnapshot`
//! and therefore out of the observation digest: measuring a run must never
//! change what the run means. This module reports numbers and never a verdict —
//! "fast enough" depends on a target the engine does not know.

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use serde::Serialize;

mod collector;
mod markdown;
mod script_profile;

pub(crate) use collector::PerformanceCollector;
pub use markdown::to_markdown;
pub(crate) use script_profile::ScriptProfile;

/// Milliseconds, rounded so a report diffs cleanly between runs.
fn millis(duration: Duration) -> f64 {
    (duration.as_secs_f64() * 1_000.0 * 1_000.0).round() / 1_000.0
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct FrameTiming {
    pub script: Duration,
    pub physics: Duration,
    pub observe: Duration,
    pub total: Duration,
}

/// What one frame contained, so a cost can be read against a size.
#[derive(Debug, Clone, Copy, Default, Serialize, PartialEq, Eq)]
pub struct FrameCounts {
    pub entities: usize,
    pub instances: usize,
    pub instance_bytes: usize,
    pub rigidbodies: usize,
    pub ui_nodes: usize,
    pub effects: usize,
    pub particles: usize,
    pub observations: usize,
    /// Tweens still moving (docs/tween.md).
    pub tweens: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct PhaseCost {
    pub name: String,
    pub total_ms: f64,
    pub mean_ms: f64,
    /// Share of measured frame time, 0..1.
    pub share: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct SlowestFrame {
    /// Completed world frame, not the index within a profiling window.
    pub frame: u64,
    pub total_ms: f64,
    pub script_ms: f64,
    pub physics_ms: f64,
    pub observe_ms: f64,
    /// The `api.profile.span` names this frame ran, most time first (at most
    /// `MAX_FRAME_SPANS`): which part of the game made this frame slow. Run-wide
    /// span maxima cannot say that, since they may come from different frames.
    pub spans: Vec<FrameSpan>,
    /// Span names this frame also ran that `spans` leaves out (the least time).
    /// Names refused by the 256-name limit are not counted; the notes list them.
    pub spans_omitted: usize,
}

/// One span name's part of one frame.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct FrameSpan {
    pub name: String,
    /// The span open around its longest call in this frame (none for a span
    /// called straight from `update`): where its time went.
    pub parent: Option<String>,
    /// How many spans were open around that call: 0 straight from `update`.
    pub depth: u32,
    pub calls: u64,
    /// Inclusive, like `SpanCost.total_ms`: it contains the spans nested in it.
    pub total_ms: f64,
    pub max_ms: f64,
}

/// What a frame's spans came to: the kept ones and how many were left out.
#[derive(Debug, Clone, Default)]
pub(crate) struct FrameParts {
    pub spans: Vec<FrameSpan>,
    pub omitted: usize,
}

/// The slowest frames kept with their spans, per run or profiling window.
pub const MAX_SLOWEST_FRAMES: usize = 8;
/// Span names kept per slow frame, most time first.
pub const MAX_FRAME_SPANS: usize = 24;

#[derive(Debug, Clone, Serialize)]
pub struct PerformanceReport {
    /// Number of frames recorded, including frames outside the sample window.
    pub frames: u64,
    pub total_ms: f64,
    pub mean_frame_ms: f64,
    /// Median of the most recent bounded sample window.
    pub median_frame_ms: f64,
    /// The frame time 95% of retained sample-window frames came in under.
    pub p95_frame_ms: f64,
    pub slowest_frame: Option<SlowestFrame>,
    /// The slowest frames, slowest first (at most `MAX_SLOWEST_FRAMES`, the
    /// first is `slowest_frame`), each with the spans it ran: where to look
    /// before optimizing a frame-time tail.
    pub slowest_frames: Vec<SlowestFrame>,
    /// Frames per second this run would sustain at the measured mean.
    pub sustained_fps: f64,
    /// Fixed timestep budget per frame, for comparison.
    pub frame_budget_ms: f64,
    /// Retained sample-window frames that took longer than the fixed timestep budget.
    pub frames_over_budget: u64,
    pub phases: Vec<PhaseCost>,
    pub counts: FrameCounts,
    pub luau_memory_bytes: usize,
    /// Mean of max(heap_after - heap_before, 0) across recorded frames.
    /// Not allocation throughput: allocations freed within a frame are invisible.
    /// Cannot attribute GC pauses, native allocations or individual functions.
    pub luau_positive_heap_delta_bytes_per_frame: usize,
    /// Mean canonical snapshot JSON bytes in explicitly measured frames.
    ///
    /// Canonical JSON excludes packed instance pose payloads. Web JSON
    /// presentation and binary instance transport can make host envelope sizes
    /// substantially different.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observation_bytes: Option<usize>,
    /// Which build produced these numbers.
    ///
    /// A debug build measures debug costs, and the difference is large enough
    /// to invert a conclusion. Naming the profile in the report means nobody
    /// has to remember to ask.
    pub profile: &'static str,
    pub notes: Vec<String>,
    /// Where loading the project went, when this runtime loaded one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub startup: Option<StartupCost>,
    /// Spans the game recorded with `api.profile.span`, most total time first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub spans: Vec<SpanCost>,
    /// Counters the game recorded with `api.profile.count`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub counters: Vec<CounterTotal>,
    /// Milestones the game declared with `api.profile.mark`, in the order they happened.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub marks: Vec<ProfileMark>,
    /// What the game republished that it had already published: counted in
    /// headless runs and developer profile windows, absent elsewhere.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub presentation: Option<PresentationChurn>,
}

/// How much of what the game publishes for presentation repeats what it
/// published before. Counts, not times: the same run counts the same.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct PresentationChurn {
    pub ui: UiChurnReport,
    /// World meshes (`api.geometry3d.set`) given new content with the same
    /// number of indices as before, most bytes first: a picture rebuilt over
    /// and over, often one that follows only its age (docs/timed-fx.md).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub meshes_rewritten: Vec<MeshRewrite>,
}

/// One world mesh whose content the game wrote again with the same topology.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct MeshRewrite {
    pub id: String,
    /// Counted frames in which it was rewritten.
    pub frames: u64,
    /// Vertex and index bytes written, averaged over every counted frame.
    pub bytes_per_tick: f64,
}

/// The UI trees `api.ui.setRoot` published, node by node against the tree
/// published before each. A node is unchanged when that tree held a node with
/// the same id and the same own content (children are compared on their own).
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct UiChurnReport {
    /// Completed frames counted.
    pub ticks: u64,
    /// Trees accepted and published.
    pub publications: u64,
    /// `setRoot` calls given the frozen root already published, which cost nothing.
    pub skipped_republishes: u64,
    /// Nodes of the published trees, the screen root left out.
    pub nodes_published: u64,
    pub nodes_unchanged: u64,
    /// Nodes whose id was published before, with different content.
    pub nodes_changed: u64,
    /// Nodes whose id the tree before did not have.
    pub nodes_new: u64,
    /// Nodes `setRoot` converted and parsed. The rest of `nodes_published`
    /// came from subtrees an earlier publication checked: frozen tables it
    /// was given again at the same place, which cost no conversion or parse.
    pub nodes_parsed: u64,
    pub nodes_reused: u64,
    /// Averages over `ticks`; null before a frame is counted.
    pub publications_per_tick: Option<f64>,
    pub nodes_published_per_tick: Option<f64>,
    pub nodes_unchanged_per_tick: Option<f64>,
    pub nodes_changed_per_tick: Option<f64>,
    pub nodes_new_per_tick: Option<f64>,
    pub nodes_parsed_per_tick: Option<f64>,
    pub nodes_reused_per_tick: Option<f64>,
    /// `nodes_unchanged / nodes_published`, 0..1; null before a node is published.
    pub unchanged_share: Option<f64>,
    /// The top-level groups that republished the most unchanged nodes, most first.
    pub top_unchanged: Vec<UiChurnGroup>,
    /// Unchanged nodes of groups past the group limit, which no group lists.
    #[serde(skip_serializing_if = "is_zero")]
    pub unlisted_unchanged: u64,
}

/// The top-level nodes (children of the screen) whose ids differ only in
/// trailing number segments, such as `tag-12` and `tag-13` in group `tag`,
/// with every node under them.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct UiChurnGroup {
    pub group: String,
    /// One top-level id of the group, as published.
    pub example: String,
    /// Most top-level nodes of this group in one publication.
    pub instances: u64,
    pub nodes_published: u64,
    pub nodes_unchanged: u64,
    pub nodes_unchanged_per_tick: Option<f64>,
}

fn is_zero(value: &u64) -> bool {
    *value == 0
}

/// Loading a project, phase by phase. `imports` and `project` are zero for a
/// runtime made from packaged content.
#[derive(Debug, Clone, Copy, Default, Serialize, PartialEq)]
pub struct StartupCost {
    /// Bringing imported asset files up to date (docs/import-pipeline.md).
    pub imports_ms: f64,
    /// Reading the project, scene, data assets and sprite catalog.
    pub project_ms: f64,
    /// Compiling the entry script and running its top level.
    pub script_ms: f64,
    /// `Game.start`.
    pub start_ms: f64,
    pub luau_heap_after_start_bytes: usize,
}

impl StartupCost {
    pub(crate) fn set(&mut self, field: StartupPhase, duration: Duration) {
        let ms = millis(duration);
        match field {
            StartupPhase::Imports => self.imports_ms = ms,
            StartupPhase::Project => self.project_ms = ms,
            StartupPhase::Script => self.script_ms = ms,
            StartupPhase::Start => self.start_ms = ms,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum StartupPhase {
    Imports,
    Project,
    Script,
    Start,
}

#[derive(Debug, Clone, Serialize)]
pub struct SpanCost {
    pub name: String,
    pub calls: u64,
    /// Inclusive: a span's time contains the spans nested in it.
    pub total_ms: f64,
    pub mean_ms: f64,
    /// Over the most recent calls (up to the frame sample window).
    pub p95_ms: f64,
    pub max_ms: f64,
    /// Sum of positive Luau heap growth across calls; not allocation volume.
    pub heap_growth_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct CounterTotal {
    pub name: String,
    pub total: f64,
    /// Over every frame since the runtime started, counting frames where it stayed 0.
    pub per_frame_mean: f64,
    pub per_frame_max: f64,
}

/// A milestone the game declared with `api.profile.mark` ("city interactive").
/// The game owns what it means; the engine records the world frame it happened
/// in, and a host adds its own clock when it sees that frame (the official Web
/// player: when it accepts the snapshot and when it first presents it).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProfileMark {
    pub name: String,
    /// The world frame whose update declared it: the loaded frame (0) for the
    /// top level and `Game.start`, otherwise the frame that update produced.
    pub frame: u64,
    /// 1-based order among this runtime's marks.
    pub sequence: u64,
}

/// Marks since a host's last read, for hosts that poll them beside the world.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProfileMarksUpdate {
    /// Changes whenever a mark is recorded (or the first one is dropped).
    pub revision: u64,
    pub marks: Vec<ProfileMark>,
    /// Marks refused because `MAX_PROFILE_MARKS` were already kept.
    pub dropped: u64,
}

/// At most this many marks are kept per runtime; later ones are counted as
/// dropped, so a mark called every frame cannot grow memory. Marks are for
/// milestones, not per-frame events.
pub const MAX_PROFILE_MARKS: usize = 256;

/// At most this many distinct span and counter names are kept; later names are
/// dropped and reported, so a name built from data cannot grow memory.
pub(crate) const MAX_PROFILE_NAMES: usize = 256;

/// The recent window of frames that median, p95 and frames over budget use.
const MAX_FRAME_SAMPLES: usize = 1_024;

/// The build these timings came from.
pub const fn build_profile() -> &'static str {
    if cfg!(debug_assertions) { "debug" } else { "release" }
}

/// Time one phase of a frame.
pub(crate) fn timed<T>(work: impl FnOnce() -> T) -> (T, Duration) {
    let started = Instant::now();
    let value = work();
    (value, started.elapsed())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{
        FrameCounts, FrameParts, FrameSpan, FrameTiming, MAX_FRAME_SAMPLES, MAX_FRAME_SPANS, MAX_SLOWEST_FRAMES, PerformanceCollector,
        ScriptProfile, build_profile, to_markdown,
    };

    /// Run-wide span maxima may come from different frames, so they cannot say
    /// which spans made one slow frame; the slowest frames keep their own.
    #[test]
    fn the_slowest_frames_keep_the_spans_they_ran() {
        let ms = |n: u64| Duration::from_millis(n);
        let mut profile = ScriptProfile::default();
        let mut collector = PerformanceCollector::default();
        for index in 1..=20u64 {
            profile.begin_update(index);
            let ai = if index == 7 { 40 } else { 1 };
            profile.enter("world");
            profile.enter("ai");
            profile.span("ai", ms(ai), 0);
            profile.span("world", ms(ai + 2), 0);
            profile.enter("draw");
            profile.span("draw", ms(3), 0);
            if index == 7 {
                profile.enter("draw");
                profile.span("draw", ms(2), 0);
            }
            let total = ms(ai + 6);
            let parts = profile.frame_spans(collector.keeps(total));
            collector.record(index, FrameTiming { script: total, total, ..FrameTiming::default() }, parts);
        }
        let report = collector.report(FrameCounts::default(), 0, Duration::from_millis(16));
        let slowest = report.slowest_frame.clone().expect("a slowest frame");
        assert_eq!((slowest.frame, slowest.spans_omitted), (7, 0));
        let span = |name: &str, parent: Option<&str>, depth: u32, calls: u64, total_ms: f64, max_ms: f64| FrameSpan {
            name: name.to_string(),
            parent: parent.map(str::to_string),
            depth,
            calls,
            total_ms,
            max_ms,
        };
        assert_eq!(
            slowest.spans,
            [span("world", None, 0, 1, 42.0, 42.0), span("ai", Some("world"), 1, 1, 40.0, 40.0), span("draw", None, 0, 2, 5.0, 3.0)]
        );
        assert_eq!(report.slowest_frames.len(), MAX_SLOWEST_FRAMES);
        assert_eq!(report.slowest_frames[0].frame, 7);
        // Equal frames: the latest first, each with only its own frame's spans.
        let rest: Vec<u64> = report.slowest_frames[1..].iter().map(|f| f.frame).collect();
        assert_eq!(rest, [20, 19, 18, 17, 16, 15, 14]);
        assert!(report.slowest_frames[1..].iter().all(|f| f.spans
            == [span("draw", None, 0, 1, 3.0, 3.0), span("world", None, 0, 1, 3.0, 3.0), span("ai", Some("world"), 1, 1, 1.0, 1.0)]));
        // A child prints under its own parent, not under whatever sorts above it.
        let text = to_markdown(&report);
        assert!(
            text.contains("- frame 7: 46.000 ms (script 46.000)\n  - world 42.000\n    - ai 40.000\n  - draw 5.000, 2 calls, max 3.000\n"),
            "{text}"
        );

        // A frame that failed or was not recorded leaves nothing to the next one.
        profile.begin_update(21);
        profile.enter("ai");
        profile.span("ai", ms(1), 0);
        profile.enter("left open");
        profile.begin_update(22);
        profile.enter("draw");
        profile.span("draw", ms(1), 0);
        assert_eq!(profile.frame_spans(true).spans, [span("draw", None, 0, 1, 1.0, 1.0)]);
        // A frame not kept collects nothing and is still cleared.
        profile.begin_update(23);
        profile.enter("ai");
        profile.span("ai", ms(1), 0);
        assert!(profile.frame_spans(false).spans.is_empty());
        assert!(profile.frame_spans(true).spans.is_empty());
        // Parent and depth are those of the longest call: a short shallow call
        // must not hide where the time went.
        profile.begin_update(24);
        profile.enter("hooks");
        profile.enter("path");
        profile.span("path", ms(1), 0);
        profile.span("hooks", ms(1), 0);
        profile.enter("ai");
        profile.enter("plan");
        profile.enter("path");
        profile.span("path", ms(30), 0);
        profile.span("plan", ms(31), 0);
        profile.span("ai", ms(32), 0);
        let path = profile.frame_spans(true).spans.into_iter().find(|s| s.name == "path").expect("path ran");
        assert_eq!((path.parent.as_deref(), path.depth, path.calls, path.total_ms), (Some("plan"), 2, 2, 31.0));
    }

    /// A frame with more span names than are kept says how many it left out,
    /// ranks them on exact time, and a span whose parent was cut still shows.
    #[test]
    fn a_slow_frame_counts_the_spans_it_leaves_out() {
        let mut profile = ScriptProfile::default();
        profile.begin_update(1);
        profile.enter("outer");
        // outer and s02..s23 come first; s01 (2.4 us) and s00 (1.6 us) both
        // round to 0.002 ms and stand at the cut, 24th and 25th; s24..s29 less.
        for n in 0..30u64 {
            let name = format!("s{n:02}");
            profile.enter(&name);
            let nanos = match n {
                0 => 1_600,
                1 => 2_400,
                2..=23 => 10_000 * (n + 1),
                _ => 1_000,
            };
            profile.span(&name, Duration::from_nanos(nanos), 0);
        }
        profile.span("outer", Duration::from_millis(5), 0);
        let parts = profile.frame_spans(true);
        assert_eq!((parts.spans.len(), parts.omitted), (MAX_FRAME_SPANS, 31 - MAX_FRAME_SPANS));
        assert_eq!(parts.spans[0].name, "outer");
        assert_eq!(parts.spans.last().map(|s| s.name.as_str()), Some("s01"), "ranked on exact time, not on rounded time then name");
        assert!(parts.spans.iter().all(|s| s.name != "s00"));

        let mut collector = PerformanceCollector::default();
        collector.record(
            1,
            FrameTiming { script: Duration::from_millis(6), total: Duration::from_millis(6), ..FrameTiming::default() },
            parts,
        );
        let mut report = collector.report(FrameCounts::default(), 0, Duration::from_millis(16));
        let text = to_markdown(&report);
        assert!(text.contains("  - outer 5.000\n    - s23 0.240\n") && text.contains("  - ... 19 more span name(s)\n"), "{text}");
        // A span whose parent is not listed starts a branch and names it.
        report.slowest_frames[0].spans.remove(0);
        let text = to_markdown(&report);
        assert!(text.contains("  - s23 0.240 (in outer)\n"), "{text}");
        // A branch whose parent is not listed stays one branch: C under B, B (in A).
        let span = |name: &str, parent: &str, total_ms: f64| FrameSpan {
            name: name.to_string(),
            parent: Some(parent.to_string()),
            depth: 1,
            calls: 1,
            total_ms,
            max_ms: total_ms,
        };
        report.slowest_frames[0].spans = vec![span("C", "B", 10.0), span("B", "A", 9.0)];
        let text = to_markdown(&report);
        assert!(text.contains("  - B 9.000 (in A)\n    - C 10.000\n"), "{text}");
        // Without spans a frame still has an (empty) list, never a missing field.
        let mut plain = PerformanceCollector::default();
        plain.record(1, FrameTiming::default(), FrameParts::default());
        let json = serde_json::to_value(plain.report(FrameCounts::default(), 0, Duration::from_millis(16))).unwrap();
        assert_eq!(json["slowest_frames"][0]["spans"], serde_json::json!([]));
        assert_eq!(json["slowest_frame"]["spans_omitted"], 0);
    }

    /// A profile that cannot see the cost a host actually pays sends an author
    /// optimising the wrong phase. These three were invisible until now.
    #[test]
    fn a_profile_reports_the_costs_a_frame_time_alone_hides() {
        let mut collector = PerformanceCollector::default();
        for index in 0..4 {
            collector.record(index, frame(100, 200, 300), FrameParts::default());
            collector.record_heap_delta(1_000);
        }
        // Nothing asked for it, so nothing paid for it, and it is not reported.
        let quiet = collector.report(FrameCounts::default(), 0, std::time::Duration::from_millis(16));
        assert!(quiet.observation_bytes.is_none());
        assert!(!quiet.phases.iter().any(|phase| phase.name == "serialize"));
        assert_eq!(quiet.luau_positive_heap_delta_bytes_per_frame, 1_000);
        assert_eq!(quiet.profile, build_profile());

        for _ in 0..2 {
            collector.record_serialization(std::time::Duration::from_micros(500), 2_048);
        }
        let measured = collector.report(FrameCounts::default(), 0, std::time::Duration::from_millis(16));
        assert_eq!(measured.observation_bytes, Some(2_048));
        let serialize = measured
            .phases
            .iter()
            .find(|phase| phase.name == "serialize")
            .expect("a measured serialization cost must be reported as a phase");
        assert_eq!(serialize.mean_ms, 0.5, "use measured serialization frames");
        assert!((measured.phases.iter().map(|phase| phase.share).sum::<f64>() - 1.0).abs() < 0.003);
    }

    /// A debug number read as a shipping number inverts conclusions, so the
    /// report says which build it came from without being asked.
    #[test]
    fn a_debug_profile_says_so_in_its_own_notes() {
        let mut collector = PerformanceCollector::default();
        collector.record(0, frame(100, 200, 300), FrameParts::default());
        let report = collector.report(FrameCounts::default(), 0, std::time::Duration::from_millis(16));
        assert_eq!(report.profile, build_profile());
        let warned = report.notes.iter().any(|note| note.contains("DEBUG BUILD"));
        assert_eq!(
            warned,
            build_profile() == "debug",
            "the warning must appear exactly when the build is a debug build: {:?}",
            report.notes
        );
    }

    fn frame(script_us: u64, physics_us: u64, observe_us: u64) -> FrameTiming {
        let script = Duration::from_micros(script_us);
        let physics = Duration::from_micros(physics_us);
        let observe = Duration::from_micros(observe_us);
        FrameTiming { script, physics, observe, total: script + physics + observe }
    }

    #[test]
    fn it_names_the_phase_that_costs_the_most_and_the_worst_frame() {
        let mut collector = PerformanceCollector::default();
        collector.record(40, frame(1_000, 100, 100), FrameParts::default());
        collector.record(41, frame(1_000, 100, 100), FrameParts::default());
        collector.record(42, frame(9_000, 100, 100), FrameParts::default());

        let report = collector.report(FrameCounts { entities: 3, ..FrameCounts::default() }, 2048, Duration::from_micros(16_667));

        assert_eq!(report.frames, 3);
        let script = &report.phases[0];
        assert_eq!(script.name, "script");
        assert!(script.share > 0.9, "script share was {}", script.share);
        let slowest = report.slowest_frame.expect("a slowest frame");
        assert_eq!(slowest.frame, 42);
        assert!((slowest.script_ms - 9.0).abs() < 0.01, "{slowest:?}");
        assert_eq!(report.counts.entities, 3);
        assert_eq!(report.luau_memory_bytes, 2048);
    }

    #[test]
    fn it_counts_frames_that_missed_the_fixed_timestep_budget() {
        let mut collector = PerformanceCollector::default();
        collector.record(collector.frame_count, frame(1_000, 0, 0), FrameParts::default());
        collector.record(1, frame(20_000, 0, 0), FrameParts::default());
        let report = collector.report(FrameCounts::default(), 0, Duration::from_micros(16_667));
        assert_eq!(report.frames_over_budget, 1);
        assert!(report.sustained_fps > 0.0);
        assert!((report.frame_budget_ms - 16.667).abs() < 0.001);
    }

    #[test]
    fn an_empty_run_reports_nothing_rather_than_dividing_by_zero() {
        let report = PerformanceCollector::default().report(FrameCounts::default(), 0, Duration::from_micros(16_667));
        assert_eq!(report.frames, 0);
        assert!(report.slowest_frame.is_none());
        assert_eq!(report.sustained_fps, 0.0);
    }

    #[test]
    fn it_bounds_samples_while_preserving_cumulative_totals_and_maxima() {
        let mut collector = PerformanceCollector::default();
        collector.record(0, frame(100_000, 0, 0), FrameParts::default());
        for _ in 0..MAX_FRAME_SAMPLES {
            collector.record(collector.frame_count, frame(1_000, 0, 0), FrameParts::default());
        }

        assert_eq!(collector.samples.len(), MAX_FRAME_SAMPLES);

        let report = collector.report(FrameCounts::default(), 0, Duration::from_micros(16_667));

        assert_eq!(report.frames, (MAX_FRAME_SAMPLES + 1) as u64);
        assert_eq!(report.total_ms, 100.0 + MAX_FRAME_SAMPLES as f64);
        assert!((report.mean_frame_ms - 1.097).abs() < 0.001, "{report:?}");
        assert_eq!(report.median_frame_ms, 1.0);
        assert_eq!(report.p95_frame_ms, 1.0);
        assert_eq!(report.frames_over_budget, 0);

        let slowest = report.slowest_frame.expect("a slowest frame");
        assert_eq!(slowest.frame, 0);
        assert_eq!(slowest.total_ms, 100.0);
    }
}
