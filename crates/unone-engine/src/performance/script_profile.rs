//! What a game measures about itself with `api.profile`: spans, counters
//! and marks, kept with the host and never returned to the game.
use super::*;

#[derive(Debug, Default)]
struct SpanStats {
    calls: u64,
    total: Duration,
    max: Duration,
    recent: VecDeque<Duration>,
    heap_growth: u64,
    /// The current frame's part, cleared when the next update begins.
    frame_calls: u64,
    frame_total: Duration,
    frame_max: Duration,
    frame_depth: u32,
    frame_parent: Option<String>,
}

#[derive(Debug, Default)]
struct CounterStats {
    total: f64,
    frame: f64,
    frame_max: f64,
}

/// What a game measures about itself with `api.profile`. Wall clock like the
/// frame phases: kept with the host and never returned to the game, so it
/// cannot reach the world, observations, digests or replay tapes.
#[derive(Debug, Default)]
pub(crate) struct ScriptProfile {
    spans: std::collections::BTreeMap<String, SpanStats>,
    counters: std::collections::BTreeMap<String, CounterStats>,
    frames: u64,
    dropped: std::collections::BTreeSet<String>,
    marks: Vec<ProfileMark>,
    dropped_marks: u64,
    /// The world frame a mark made now belongs to; the runtime sets it before each update.
    mark_frame: u64,
    /// Names of the spans open now (entered, not yet recorded), outermost
    /// first: `open[..open_len]`; the rest are spare buffers.
    open: Vec<String>,
    open_len: usize,
    /// Whether any span has a part in the current frame.
    frame_touched: bool,
}

impl ScriptProfile {
    /// Span `name`'s work is about to run; `span` closes it.
    pub(crate) fn enter(&mut self, name: &str) {
        if let Some(slot) = self.open.get_mut(self.open_len) {
            slot.clear();
            slot.push_str(name);
        } else {
            self.open.push(name.to_string());
        }
        self.open_len += 1;
    }

    fn clear_frame(&mut self) {
        if !self.frame_touched {
            return;
        }
        for stats in self.spans.values_mut() {
            stats.frame_calls = 0;
            stats.frame_total = Duration::ZERO;
            stats.frame_max = Duration::ZERO;
            stats.frame_depth = 0;
        }
        self.frame_touched = false;
    }

    /// The current frame's spans, most time first, if `keep` (the frame is
    /// one of the slowest so far); the frame's parts are cleared either way.
    pub(crate) fn frame_spans(&mut self, keep: bool) -> FrameParts {
        let mut parts = FrameParts::default();
        if keep && self.frame_touched {
            let mut ran: Vec<(&String, &SpanStats)> = self.spans.iter().filter(|(_, s)| s.frame_calls > 0).collect();
            // Ranked on exact durations: rounding to microseconds could tie two
            // spans at the cut and keep the faster one.
            ran.sort_by(|(an, a), (bn, b)| {
                b.frame_total.cmp(&a.frame_total).then(a.frame_depth.cmp(&b.frame_depth)).then_with(|| an.cmp(bn))
            });
            parts.omitted = ran.len().saturating_sub(MAX_FRAME_SPANS);
            parts.spans = ran
                .into_iter()
                .take(MAX_FRAME_SPANS)
                .map(|(name, s)| FrameSpan {
                    name: name.clone(),
                    parent: s.frame_parent.clone(),
                    depth: s.frame_depth,
                    calls: s.frame_calls,
                    total_ms: millis(s.frame_total),
                    max_ms: millis(s.frame_max),
                })
                .collect();
        }
        self.clear_frame();
        parts
    }

    fn admits(&mut self, name: &str, known: bool) -> bool {
        if known {
            return true;
        }
        if self.spans.len() + self.counters.len() < MAX_PROFILE_NAMES {
            return true;
        }
        if self.dropped.len() < 16 {
            self.dropped.insert(name.to_string());
        }
        false
    }

    /// A span entered with `enter` finished after `elapsed`.
    pub(crate) fn span(&mut self, name: &str, elapsed: Duration, heap_growth: usize) {
        self.open_len = self.open_len.saturating_sub(1);
        let depth = u32::try_from(self.open_len).unwrap_or(u32::MAX);
        let known = self.spans.contains_key(name);
        if !self.admits(name, known) {
            return;
        }
        if !known {
            self.spans.insert(name.to_string(), SpanStats::default());
        }
        let parent = self.open_len.checked_sub(1).map(|at| self.open[at].as_str());
        let stats = self.spans.get_mut(name).expect("admitted above");
        stats.calls += 1;
        stats.total = stats.total.saturating_add(elapsed);
        stats.max = stats.max.max(elapsed);
        stats.heap_growth = stats.heap_growth.saturating_add(heap_growth as u64);
        if stats.recent.len() == MAX_FRAME_SAMPLES {
            stats.recent.pop_front();
        }
        stats.recent.push_back(elapsed);
        // Where its longest call ran: a short call elsewhere must not hide
        // where the time went.
        if stats.frame_calls == 0 || elapsed > stats.frame_max {
            stats.frame_depth = depth;
            if stats.frame_parent.as_deref() != parent {
                stats.frame_parent = parent.map(str::to_string);
            }
        }
        stats.frame_calls += 1;
        stats.frame_total = stats.frame_total.saturating_add(elapsed);
        stats.frame_max = stats.frame_max.max(elapsed);
        self.frame_touched = true;
    }

    pub(crate) fn count(&mut self, name: &str, amount: f64) {
        let known = self.counters.contains_key(name);
        if !self.admits(name, known) {
            return;
        }
        let stats = self.counters.entry(name.to_string()).or_default();
        stats.total += amount;
        stats.frame += amount;
    }

    /// The update about to run produces world frame `frame`. No span is open
    /// between updates, and the last frame's parts are cleared even when it
    /// failed or was not recorded.
    pub(crate) fn begin_update(&mut self, frame: u64) {
        self.mark_frame = frame;
        self.open_len = 0;
        self.clear_frame();
    }

    pub(crate) fn mark(&mut self, name: &str) {
        if self.marks.len() >= MAX_PROFILE_MARKS {
            self.dropped_marks = self.dropped_marks.saturating_add(1);
            return;
        }
        let sequence = self.marks.len() as u64 + 1;
        self.marks.push(ProfileMark { name: name.to_string(), frame: self.mark_frame, sequence });
    }

    /// Cheap to poll every frame: changes only when a mark is recorded or the first is dropped.
    pub(crate) fn marks_revision(&self) -> u64 {
        self.marks.len() as u64 + u64::from(self.dropped_marks > 0)
    }

    /// The marks after sequence `after` (0 for all).
    pub(crate) fn marks_since(&self, after: u64) -> ProfileMarksUpdate {
        let start = usize::try_from(after).unwrap_or(usize::MAX).min(self.marks.len());
        ProfileMarksUpdate { revision: self.marks_revision(), marks: self.marks[start..].to_vec(), dropped: self.dropped_marks }
    }

    /// A frame finished: each counter's value for it is final.
    pub(crate) fn end_frame(&mut self) {
        self.frames += 1;
        for stats in self.counters.values_mut() {
            stats.frame_max = stats.frame_max.max(stats.frame);
            stats.frame = 0.0;
        }
    }

    pub(crate) fn apply(&self, report: &mut PerformanceReport) {
        let mut spans: Vec<SpanCost> = self
            .spans
            .iter()
            .map(|(name, s)| {
                let mut recent: Vec<Duration> = s.recent.iter().copied().collect();
                recent.sort();
                let p95 = recent.get((recent.len() * 95).div_ceil(100).saturating_sub(1)).copied().unwrap_or_default();
                SpanCost {
                    name: name.clone(),
                    calls: s.calls,
                    total_ms: millis(s.total),
                    mean_ms: millis(s.total.div_f64(s.calls.max(1) as f64)),
                    p95_ms: millis(p95),
                    max_ms: millis(s.max),
                    heap_growth_bytes: s.heap_growth,
                }
            })
            .collect();
        spans.sort_by(|a, b| b.total_ms.total_cmp(&a.total_ms).then_with(|| a.name.cmp(&b.name)));
        report.spans = spans;
        report.counters = self
            .counters
            .iter()
            .map(|(name, c)| CounterTotal {
                name: name.clone(),
                total: c.total,
                per_frame_mean: if self.frames == 0 { c.frame } else { c.total / self.frames as f64 },
                per_frame_max: c.frame_max.max(c.frame),
            })
            .collect();
        if !self.dropped.is_empty() {
            report.notes.push(format!(
                "api.profile keeps {MAX_PROFILE_NAMES} names; dropped: {}",
                self.dropped.iter().cloned().collect::<Vec<_>>().join(", ")
            ));
        }
        report.marks = self.marks.clone();
        if self.dropped_marks > 0 {
            report.notes.push(format!(
                "api.profile.mark keeps {MAX_PROFILE_MARKS} marks; {} later marks were dropped (mark milestones, not every frame)",
                self.dropped_marks
            ));
        }
    }
}
