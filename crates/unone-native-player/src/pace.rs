//! When the game ticks: 60 times a second of the time that passed between
//! display frames, however often those come.
use std::time::{Duration, Instant};

/// Ticks one frame may catch up on; the rest are dropped.
const MOST_STEPS: u128 = 5;

/// How this frame's ticks are chosen.
#[derive(Clone, Copy)]
pub(crate) enum Ticking {
    /// None: the simulation is frozen, ending, or waits for its last frame to be shown.
    Held,
    /// One, whatever time passed (`--fixed-tick`).
    EachFrame,
    RealTime,
}

#[derive(Default)]
pub(crate) struct Pace {
    /// The last frame drawn since play went on; none passes time before the next.
    last: Option<Instant>,
    /// Elapsed nanoseconds times 60 not yet run as ticks; a tick is 10^9.
    backlog: u128,
    dropped: u64,
    paused: bool,
}

impl Pace {
    /// Plays on from now, without catching up the time spent in the background.
    pub(crate) fn resume(&mut self) {
        self.paused = false;
        self.last = None;
    }

    pub(crate) fn pause(&mut self) {
        self.paused = true;
        self.last = None;
        self.backlog = 0;
    }

    pub(crate) fn is_paused(&self) -> bool {
        self.paused
    }

    /// Ticks that were due and not run.
    pub(crate) fn dropped(&self) -> u64 {
        self.dropped
    }

    /// Begins the frame at `now` and says how long after the last it comes.
    pub(crate) fn frame(&mut self, now: Instant) -> Duration {
        self.last.replace(now).map_or(Duration::ZERO, |last| now - last)
    }

    /// The ticks to run for `elapsed` more time.
    pub(crate) fn steps(&mut self, elapsed: Duration, ticking: Ticking) -> usize {
        self.backlog += elapsed.as_nanos() * 60;
        let due = self.backlog / 1_000_000_000;
        self.backlog %= 1_000_000_000;
        match ticking {
            Ticking::Held => 0,
            Ticking::EachFrame => 1,
            Ticking::RealTime => {
                self.dropped += due.saturating_sub(MOST_STEPS) as u64;
                due.min(MOST_STEPS) as usize
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: Duration = Duration::from_millis(10);

    #[test]
    fn a_faster_display_ticks_sixty_times_a_second_all_the_same() {
        let mut pace = Pace::default();
        let ticks: usize = (0..100).map(|_| pace.steps(FRAME, Ticking::RealTime)).sum();
        assert_eq!((ticks, pace.dropped()), (60, 0));
    }

    #[test]
    fn a_long_frame_catches_up_five_ticks_and_drops_the_rest() {
        let mut pace = Pace::default();
        assert_eq!(pace.steps(Duration::from_millis(500), Ticking::RealTime), 5);
        assert_eq!(pace.dropped(), 25);
        assert_eq!(pace.steps(Duration::from_millis(500), Ticking::EachFrame), 1);
        assert_eq!(pace.steps(Duration::from_millis(500), Ticking::Held), 0);
        assert_eq!(pace.dropped(), 25, "only real time drops ticks");
    }

    #[test]
    fn the_time_in_the_background_does_not_pass() {
        let (mut pace, start) = (Pace::default(), Instant::now());
        assert_eq!(pace.frame(start), Duration::ZERO);
        assert_eq!(pace.frame(start + FRAME), FRAME);
        pace.pause();
        assert!(pace.is_paused());
        pace.resume();
        assert_eq!((pace.is_paused(), pace.frame(start + Duration::from_secs(60))), (false, Duration::ZERO));
    }
}
