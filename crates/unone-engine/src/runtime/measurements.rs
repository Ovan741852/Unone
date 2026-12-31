//! What a runtime measures of itself: loading, every frame, and what the last
//! frame held. Never part of an observation or its digest.
use std::time::{Duration, Instant};

#[cfg(feature = "preview-tools")]
use super::profiling;
use super::{FIXED_DT, cells::ApiState, script::Script};
use crate::{
    performance::{FrameCounts, FrameTiming, PerformanceCollector, PerformanceReport, StartupCost, timed},
    world::WorldSnapshot,
};

/// Where one frame's time went.
pub(super) struct FrameParts {
    pub started: Instant,
    pub heap_before: usize,
    pub script: Duration,
    pub physics: Duration,
    pub observe: Duration,
}

pub(super) struct Measurements {
    frames: PerformanceCollector,
    counts: FrameCounts,
    startup: StartupCost,
    /// Whether to time the observation a host would receive. Off by default:
    /// only a profiling run should pay for a cost it is measuring.
    serialization: bool,
}

impl Measurements {
    pub(super) fn new(startup: StartupCost) -> Self {
        Self { frames: PerformanceCollector::default(), counts: FrameCounts::default(), startup, serialization: false }
    }

    pub(super) fn measure_serialization(&mut self, measure: bool) {
        self.serialization = measure;
    }

    /// Forgets the frames so far, for a measurement window.
    #[cfg(feature = "preview-tools")]
    pub(super) fn restart(&mut self) {
        self.frames = PerformanceCollector::default();
    }

    /// Keeps how much `snapshot` holds, so a report need not make another.
    pub(super) fn count(&mut self, snapshot: &WorldSnapshot) {
        let instances: usize = snapshot.instances3d.values().map(|b| b.count).sum();
        self.counts = FrameCounts {
            entities: snapshot.entities.len(),
            rigidbodies: snapshot.entities.values().filter(|e| e.rigidbody.is_some()).count()
                + snapshot.physics3d.as_ref().map_or(0, |p| p.bodies.len()),
            ui_nodes: snapshot.ui.as_ref().map_or(0, |t| t.children.len()),
            effects: snapshot.effects.len(),
            particles: snapshot.particles.len(),
            observations: snapshot.observations.len(),
            tweens: snapshot.tweens.as_ref().map_or(0, |tweens| tweens.playing),
            instances,
            instance_bytes: instances * 40,
        };
    }

    /// Records the frame's heap, serialization and phase timings, unless an
    /// active profile capture excludes this frame.
    pub(super) fn record(&mut self, snapshot: &WorldSnapshot, cells: &ApiState, script: &Script, parts: FrameParts) {
        #[cfg(feature = "preview-tools")]
        cells.ui_churn.borrow_mut().tick(&snapshot.geometry3d);
        #[cfg(feature = "preview-tools")]
        if !profiling::state(script.lua()).borrow_mut().includes(snapshot.frame) {
            return;
        }
        // Freeze heap and serialization counters with the same frame window.
        self.frames.record_heap_delta(script.heap().bytes().saturating_sub(parts.heap_before));
        if self.serialization {
            let (bytes, serialize_time) = timed(|| serde_json::to_vec(snapshot).map(|bytes| bytes.len()).unwrap_or(0));
            self.frames.record_serialization(serialize_time, bytes);
        }
        let mut profile = cells.script_profile.borrow_mut();
        profile.end_frame();
        let total = parts.started.elapsed();
        let spans = profile.frame_spans(self.frames.keeps(total));
        let timing = FrameTiming { script: parts.script, physics: parts.physics, observe: parts.observe, total };
        self.frames.record(snapshot.frame, timing, spans);
    }

    /// Cached counters: profiling must not clone/serialize the full scene.
    pub(super) fn report(&self, cells: &ApiState, script: &Script) -> PerformanceReport {
        let mut report = self.frames.report(self.counts, script.heap().bytes(), Duration::from_secs_f64(FIXED_DT));
        report.startup = Some(self.startup);
        cells.script_profile.borrow().apply(&mut report);
        #[cfg(feature = "preview-tools")]
        {
            report.presentation = cells.ui_churn.borrow().report();
        }
        report
    }
}
