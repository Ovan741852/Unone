//! The frame collector: run-wide totals, a bounded window of recent
//! frames and the slowest frames, turned into a report.
use super::*;

#[derive(Debug, Clone, Copy)]
pub(super) struct FrameSample {
    frame: u64,
    timing: FrameTiming,
}

#[derive(Debug, Clone)]
struct SlowFrame {
    sample: FrameSample,
    parts: FrameParts,
}

impl SlowFrame {
    fn report(&self) -> SlowestFrame {
        let timing = self.sample.timing;
        SlowestFrame {
            frame: self.sample.frame,
            total_ms: millis(timing.total),
            script_ms: millis(timing.script),
            physics_ms: millis(timing.physics),
            observe_ms: millis(timing.observe),
            spans: self.parts.spans.clone(),
            spans_omitted: self.parts.omitted,
        }
    }
}

/// Retains exact cumulative counters for run-wide totals and a bounded recent
/// window for distributional metrics. A long-lived runtime therefore cannot
/// grow its profiling allocation once the window is full.
#[derive(Debug)]
pub(crate) struct PerformanceCollector {
    pub(super) samples: VecDeque<FrameSample>,
    pub(super) frame_count: u64,
    total: Duration,
    script: Duration,
    physics: Duration,
    observe: Duration,
    serialize: Duration,
    serialize_frames: u64,
    observation_bytes: u64,
    positive_heap_delta_bytes: u64,
    /// Slowest first; among equal times the later frame first.
    slowest: Vec<SlowFrame>,
}

impl Default for PerformanceCollector {
    fn default() -> Self {
        Self {
            samples: VecDeque::with_capacity(MAX_FRAME_SAMPLES),
            frame_count: 0,
            total: Duration::ZERO,
            script: Duration::ZERO,
            physics: Duration::ZERO,
            observe: Duration::ZERO,
            serialize: Duration::ZERO,
            serialize_frames: 0,
            observation_bytes: 0,
            positive_heap_delta_bytes: 0,
            slowest: Vec::with_capacity(MAX_SLOWEST_FRAMES + 1),
        }
    }
}

impl PerformanceCollector {
    /// Record what producing the host's observation cost this frame.
    ///
    /// Kept apart from `record` because only a profiling run pays for it: a
    /// normal `run` or `test` never serializes a snapshot per frame, and
    /// measuring a cost by adding it would be its own kind of lie.
    pub(crate) fn record_serialization(&mut self, duration: Duration, bytes: usize) {
        self.serialize = self.serialize.saturating_add(duration);
        self.serialize_frames = self.serialize_frames.saturating_add(1);
        self.observation_bytes = self.observation_bytes.saturating_add(bytes as u64);
    }

    /// Record the positive net heap change in one measured frame.
    pub(crate) fn record_heap_delta(&mut self, bytes: usize) {
        self.positive_heap_delta_bytes =
            self.positive_heap_delta_bytes.saturating_add(bytes as u64);
    }

    /// Whether a frame that took `total` would be kept among the slowest, so
    /// its spans are worth collecting.
    pub(crate) fn keeps(&self, total: Duration) -> bool {
        self.slowest.len() < MAX_SLOWEST_FRAMES
            || self.slowest.last().is_some_and(|slow| total >= slow.sample.timing.total)
    }

    /// `parts` is what `ScriptProfile::frame_spans` collected for this frame
    /// (empty when `keeps` said no).
    pub(crate) fn record(&mut self, frame: u64, timing: FrameTiming, parts: FrameParts) {
        self.frame_count = self.frame_count.saturating_add(1);
        self.total = self.total.saturating_add(timing.total);
        self.script = self.script.saturating_add(timing.script);
        self.physics = self.physics.saturating_add(timing.physics);
        self.observe = self.observe.saturating_add(timing.observe);

        let sample = FrameSample { frame, timing };
        if self.keeps(timing.total) {
            let at = self.slowest.partition_point(|slow| slow.sample.timing.total > timing.total);
            self.slowest.insert(at, SlowFrame { sample, parts });
            self.slowest.truncate(MAX_SLOWEST_FRAMES);
        }

        if MAX_FRAME_SAMPLES != 0 {
            if self.samples.len() == MAX_FRAME_SAMPLES {
                self.samples.pop_front();
            }
            self.samples.push_back(sample);
        }
    }

    pub(crate) fn report(
        &self,
        counts: FrameCounts,
        luau_memory_bytes: usize,
        frame_budget: Duration,
    ) -> PerformanceReport {
        let budget_ms = millis(frame_budget);
        if self.frame_count == 0 {
            return empty_report(counts, luau_memory_bytes, budget_ms);
        }

        let mean = self.total.div_f64(self.frame_count as f64);
        let (median, p95) = self.median_and_p95();

        let slowest_frames: Vec<SlowestFrame> = self.slowest.iter().map(SlowFrame::report).collect();
        let over_budget = self
            .samples
            .iter()
            .filter(|sample| sample.timing.total > frame_budget)
            .count() as u64;
        let mean_ms = millis(mean);

        PerformanceReport {
            frames: self.frame_count,
            total_ms: millis(self.total),
            mean_frame_ms: mean_ms,
            median_frame_ms: millis(median),
            p95_frame_ms: millis(p95),
            slowest_frame: slowest_frames.first().cloned(),
            slowest_frames,
            sustained_fps: if mean.is_zero() {
                0.0
            } else {
                (1.0 / mean.as_secs_f64() * 10.0).round() / 10.0
            },
            frame_budget_ms: budget_ms,
            frames_over_budget: over_budget,
            phases: self.phases(),
            counts,
            luau_memory_bytes,
            luau_positive_heap_delta_bytes_per_frame: (self.positive_heap_delta_bytes
                / self.frame_count) as usize,
            observation_bytes: (self.serialize_frames > 0)
                .then(|| (self.observation_bytes / self.serialize_frames) as usize),
            profile: build_profile(),
            notes: report_notes(),
            startup: None,
            spans: Vec::new(),
            counters: Vec::new(),
            marks: Vec::new(),
        }
    }

    /// The median and nearest-rank p95 frame times of the sample window.
    fn median_and_p95(&self) -> (Duration, Duration) {
        let mut totals: Vec<Duration> = self
            .samples
            .iter()
            .map(|sample| sample.timing.total)
            .collect();
        totals.sort_unstable();
        let sample_count = totals.len();
        debug_assert!(sample_count > 0);
        let median = totals[sample_count / 2];
        // Nearest-rank p95, which for small runs is simply the worst frames.
        let p95_index = ((sample_count as f64 * 0.95).ceil() as usize).clamp(1, sample_count) - 1;
        let p95 = totals[p95_index];
        (median, p95)
    }

    /// Script, physics and observe, and serialize when it was probed, each
    /// with its share of the measured time.
    fn phases(&self) -> Vec<PhaseCost> {
        let measured = self
            .script
            .saturating_add(self.physics)
            .saturating_add(self.observe)
            .saturating_add(self.serialize);
        let share = |part: Duration| {
            if measured.is_zero() {
                0.0
            } else {
                (part.as_secs_f64() / measured.as_secs_f64() * 1_000.0).round() / 1_000.0
            }
        };
        let phase = |name: &str, part: Duration| PhaseCost {
            name: name.to_string(),
            total_ms: millis(part),
            mean_ms: millis(part.div_f64(self.frame_count as f64)),
            share: share(part),
        };
        let mut phases = vec![
            phase("script", self.script),
            phase("physics", self.physics),
            phase("observe", self.observe),
        ];
        if self.serialize_frames > 0 {
            phases.push(PhaseCost {
                mean_ms: millis(self.serialize.div_f64(self.serialize_frames as f64)),
                ..phase("serialize", self.serialize)
            });
        }
        phases
    }
}

/// The report of a run with no frames.
fn empty_report(counts: FrameCounts, luau_memory_bytes: usize, budget_ms: f64) -> PerformanceReport {
    PerformanceReport {
        frames: 0,
        total_ms: 0.0,
        mean_frame_ms: 0.0,
        median_frame_ms: 0.0,
        p95_frame_ms: 0.0,
        slowest_frame: None,
        slowest_frames: Vec::new(),
        sustained_fps: 0.0,
        frame_budget_ms: budget_ms,
        frames_over_budget: 0,
        phases: Vec::new(),
        counts,
        luau_memory_bytes,
        luau_positive_heap_delta_bytes_per_frame: 0,
        observation_bytes: None,
        profile: build_profile(),
        notes: vec!["no frames were run".to_string()],
        startup: None,
        spans: Vec::new(),
        counters: Vec::new(),
        marks: Vec::new(),
    }
}

/// What every report says about its own numbers.
fn report_notes() -> Vec<String> {
    let mut notes =
        vec!["wall clock timings, excluded from the observation digest".to_string()];
    if build_profile() == "debug" {
        notes.push(
            "THIS IS A DEBUG BUILD. These are debug costs and are not a shipping measurement; rebuild with --release before drawing a conclusion."
                .to_string(),
        );
    }
    notes.push(
        "serialize is an optional canonical-JSON probe, not actual Web publication or decode time; measure those separately"
            .to_string(),
    );
    notes.push("luau_positive_heap_delta_bytes_per_frame is positive net heap growth, not total allocated bytes or GC pause attribution".to_string());
    notes.push(format!(
        "median, p95, and frames-over-budget use the most recent bounded sample window (up to {MAX_FRAME_SAMPLES} frames)"
    ));
    notes
}
