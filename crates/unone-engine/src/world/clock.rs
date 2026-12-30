//! Simulation time: the frame, whether a tick is running, and seconds.

const FRAMES_PER_SECOND: f64 = 60.0;

#[derive(Debug, Clone, Default)]
pub(crate) struct Clock {
    frame: u64,
    ticking: bool,
    seconds: f64,
}

impl Clock {
    /// The last finished frame, which observations show.
    pub(crate) fn frame(&self) -> u64 {
        self.frame
    }

    pub(crate) fn seconds(&self) -> f64 {
        self.seconds
    }

    /// The first frame whose observation can show what starts now: the one a
    /// running tick makes, else the present one.
    pub(crate) fn first_shown(&self) -> u64 {
        self.frame + u64::from(self.ticking)
    }

    /// The script and physics of the next frame begin.
    pub(crate) fn begin_tick(&mut self) {
        self.ticking = true;
    }

    /// The tick is over: its frame is the present one.
    pub(crate) fn advance(&mut self) {
        self.frame += 1;
        self.ticking = false;
        self.seconds = self.frame as f64 / FRAMES_PER_SECOND;
    }
}
