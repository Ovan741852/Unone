//! What the last frame submitted and how long each renderer phase took.

/// The last frame's counters and CPU phase times, for reports. Prepare
/// starts them, draw recounts what it submits, and a frame that fails part
/// way keeps what it counted so far.
#[derive(Default)]
pub struct Stats {
    /// Instances, sprites and projected batches submitted.
    pub(crate) submitted: u64,
    pub(crate) draws: u64,
    /// Bytes written to GPU buffers while preparing.
    pub(crate) uploaded: u64,
    pub(crate) triangles: u64,
    /// Submitted instances by level of detail.
    pub(crate) lod_counts: [u64; 4],
    /// Time of the 3D world prepare after the sprites: heightfield rebuilds,
    /// instance LOD split and batching. Set by the 3D path, zeroed by the 2D
    /// and hidden paths; a 3D prepare that fails first keeps the last value.
    pub(crate) lod_ms: f64,
    pub(super) classify_ms: f64,
    pub(super) upload_ms: f64,
    pub(super) acquire_ms: f64,
    pub(super) submit_ms: f64,
    pub(super) present_ms: f64,
    pub(super) prepare_ms: f64,
    pub(super) sprite_prepare_ms: f64,
    pub(super) sprite_upload_ms: f64,
}

impl Stats {
    /// Forget the last frame's draws before counting this one's.
    pub(super) fn clear_draws(&mut self) {
        self.submitted = 0;
        self.draws = 0;
        self.triangles = 0;
        self.lod_counts = [0; 4];
    }

    /// Start a frame's prepare: no draws, uploads or batching time yet. The
    /// instance batching time is the 3D path's to set.
    pub(super) fn begin_prepare(&mut self) {
        self.clear_draws();
        self.uploaded = 0;
        self.classify_ms = 0.;
        self.upload_ms = 0.;
    }
}
