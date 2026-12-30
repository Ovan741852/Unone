//! What the last frame submitted and how long each renderer phase took.
use std::time::Instant;

/// The last frame's counters, for reports.
#[derive(Default)]
pub struct Counts {
    /// Instances, sprites and projected batches submitted.
    pub submitted: u64,
    pub draws: u64,
    /// Bytes written to GPU buffers while preparing.
    pub uploaded: u64,
    pub triangles: u64,
    /// Submitted instances by level of detail.
    pub lod_counts: [u64; 4],
    /// Time of the 3D world prepare after the sprites: heightfield rebuilds,
    /// instance LOD split and batching. Set by the 3D path, zeroed by the 2D
    /// and hidden paths; a 3D prepare that fails first keeps the last value.
    pub lod_ms: f64,
}

/// A part of a frame's CPU time, in the order of a report.
#[derive(Clone, Copy)]
pub(super) enum Phase {
    Prepare,
    Classify,
    InstanceUpload,
    SpritePrepare,
    SpriteUpload,
    Acquire,
    EncodeSubmit,
    Present,
}

const PHASES: [&str; 8] =
    ["prepare", "classify", "instance_upload", "sprite_prepare", "sprite_upload", "acquire", "encode_submit", "present"];

/// Prepare starts the counters, draw recounts what it submits, and a frame
/// that fails part way keeps what it counted so far.
#[derive(Default)]
pub(super) struct Stats {
    counts: Counts,
    phases: [f64; PHASES.len()],
}

fn ms(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1000.
}

impl Stats {
    pub(super) fn counts(&self) -> &Counts {
        &self.counts
    }

    /// Milliseconds by phase.
    pub(super) fn phases(&self) -> impl Iterator<Item = (&'static str, f64)> {
        PHASES.into_iter().zip(self.phases)
    }

    /// Forget the last frame's draws before counting this one's.
    pub(super) fn clear_draws(&mut self) {
        self.counts = Counts { uploaded: self.counts.uploaded, lod_ms: self.counts.lod_ms, ..Default::default() };
    }

    /// Start a frame's prepare: no draws, uploads or batching time yet. The
    /// instance batching time is the 3D path's to set.
    pub(super) fn begin_prepare(&mut self) {
        self.clear_draws();
        self.counts.uploaded = 0;
        self.phases[Phase::Classify as usize] = 0.;
        self.phases[Phase::InstanceUpload as usize] = 0.;
    }

    /// A draw call that shows `instances`, of `triangles` together.
    pub(super) fn draw(&mut self, instances: u64, triangles: u64) {
        self.counts.draws += 1;
        self.counts.submitted += instances;
        self.counts.triangles += triangles;
    }

    /// Projected batches, each a draw call of its own.
    pub(super) fn draw_batches(&mut self, batches: u64, triangles: u64) {
        self.counts.draws += batches;
        self.counts.submitted += batches;
        self.counts.triangles += triangles;
    }

    /// Draw calls whose instances and triangles nobody counts.
    pub(super) fn draw_uncounted(&mut self, calls: u64) {
        self.counts.draws += calls;
    }

    /// The level of detail of `instances` drawn.
    pub(super) fn at_level(&mut self, level: usize, instances: u64) {
        self.counts.lod_counts[level] += instances;
    }

    pub(super) fn upload(&mut self, bytes: u64) {
        self.counts.uploaded += bytes;
    }

    /// The 3D world's instances are batched, begun at `since`; none in a frame without one.
    pub(super) fn batched(&mut self, since: Option<Instant>) {
        self.counts.lod_ms = since.map_or(0., ms);
    }

    /// `phase` ran from `since` to now.
    pub(super) fn ran(&mut self, phase: Phase, since: Instant) {
        self.phases[phase as usize] = ms(since);
    }

    /// `phase` ran once more.
    pub(super) fn ran_again(&mut self, phase: Phase, since: Instant) {
        self.phases[phase as usize] += ms(since);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_capture_counts_the_same_draws_once_and_keeps_the_uploads() {
        let mut stats = Stats::default();
        stats.upload(7);
        for _ in 0..2 {
            stats.clear_draws();
            stats.draw(3, 12);
            stats.at_level(1, 3);
        }
        let counts = stats.counts();
        assert_eq!((counts.draws, counts.submitted, counts.triangles, counts.lod_counts[1], counts.uploaded), (1, 3, 12, 3, 7));
        stats.begin_prepare();
        assert_eq!((stats.counts().draws, stats.counts().uploaded), (0, 0));
    }
}
