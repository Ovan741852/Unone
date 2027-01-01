//! When the game ticks: 60 times a second of the time that passed between
//! display frames, however often those come.
//!
//! A frame begins a little early or late, by a millisecond or two when it had to wait for the screen. What it shows does not:
//! on a 60 Hz screen each picture stands for one tick. Counting the time it begins at gives a picture with no tick and then
//! one with two whenever the two beats lie close together, for seconds on end, which looks like a stutter at 60 frames a
//! second. So the screen's beat is learned, and a frame counts as the whole beats it is nearest to.
use std::time::{Duration, Instant};

/// Ticks one frame may catch up on; the rest are dropped.
const MOST_STEPS: i64 = 5;

/// How this frame's ticks are chosen.
#[derive(Clone, Copy)]
pub(crate) enum Ticking {
    /// None: the simulation is frozen, ending, or waits for its last frame to be shown.
    Held,
    /// One, whatever time passed (`--fixed-tick`).
    EachFrame,
    RealTime,
}

/// A tick, in what `Pace` counts time in: nanoseconds times 60.
const TICK: i64 = 1_000_000_000;

/// How long a picture stays on the screen, as the last frames have it.
#[derive(Default)]
struct Beat {
    /// How long the last frames took.
    recent: [i64; Self::FRAMES],
    seen: usize,
    /// What the frames so far took more than the beats they counted as.
    over: i64,
}

impl Beat {
    /// The middle one of so many frames tells the beat.
    const FRAMES: usize = 31;

    /// How much time a frame counts as that began `passed` after the last.
    fn counts_as(&mut self, passed: i64) -> i64 {
        if passed > 0 {
            self.recent[self.seen % Self::FRAMES] = passed;
            self.seen += 1;
        }
        let due = passed + self.over;
        if let Some(beat) = self.beat() {
            let whole = (due + beat / 2).div_euclid(beat) * beat;
            if whole > 0 && (due - whole).abs() * 10 <= beat * 3 {
                // A little of it is let go each time: the frames come to lie in the middle, as far as can be from a beat more or less.
                self.over = (due - whole) * 9 / 10;
                return whole;
            }
        }
        self.over = due.min(0);
        due.max(0)
    }

    /// Some ticks or a whole part of one. None while it is not known, and for a screen that does not fit the ticks (90 or 144 Hz).
    fn beat(&self) -> Option<i64> {
        if self.seen < Self::FRAMES { return None; }
        let mut recent = self.recent;
        let middle = *recent.select_nth_unstable(Self::FRAMES / 2).1;
        let fits = if middle * 4 >= TICK * 3 { (middle + TICK / 2) / TICK * TICK } else { TICK / ((TICK + middle / 2) / middle) };
        ((middle - fits).abs() * 100 <= fits * 6).then_some(fits)
    }
}

#[derive(Default)]
pub(crate) struct Pace {
    /// The last frame drawn since play went on; none passes time before the next.
    last: Option<Instant>,
    beat: Beat,
    /// Time not yet run as ticks.
    backlog: i64,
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
        let passed = i64::try_from(elapsed.as_nanos() * 60).unwrap_or(i64::MAX / 2);
        self.backlog += self.beat.counts_as(passed);
        let due = self.backlog / TICK;
        self.backlog %= TICK;
        match ticking {
            Ticking::Held => 0,
            Ticking::EachFrame => 1,
            Ticking::RealTime => {
                self.dropped += (due - MOST_STEPS).max(0) as u64;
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

    /// The ticks of each frame of a screen with so many pictures a second, whose frames begin up to `late` ms late.
    fn ticks_at(hertz: f64, late: f64, frames: usize) -> Vec<usize> {
        let mut pace = Pace::default();
        let begins = |frame: usize| {
            let chance = (frame as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(31).wrapping_mul(0xBF58_476D_1CE4_E5B9) >> 40;
            frame as f64 / hertz + late / 1000. * chance as f64 / (1u64 << 24) as f64
        };
        (1..frames).map(|frame| pace.steps(Duration::from_secs_f64((begins(frame) - begins(frame - 1)).max(0.)), Ticking::RealTime)).collect()
    }

    #[test]
    fn every_picture_of_a_sixty_hertz_screen_is_one_tick_though_frames_begin_late() {
        for hertz in [60., 59.94, 60.1] {
            for late in [0., 1., 3.] {
                let ticks = ticks_at(hertz, late, 4000);
                assert!(ticks[40..].iter().all(|&ticks| ticks == 1), "{hertz} Hz, {late} ms: {:?}", ticks[40..].iter().filter(|&&ticks| ticks != 1).count());
            }
        }
    }

    #[test]
    fn every_second_picture_of_a_faster_screen_is_a_tick_and_every_picture_of_a_slower_one_two() {
        assert!(ticks_at(120., 1.5, 4000)[40..].windows(2).all(|two| two[0] + two[1] == 1));
        assert!(ticks_at(30., 3., 2000)[40..].iter().all(|&ticks| ticks == 2));
    }

    #[test]
    fn a_screen_that_does_not_fit_the_ticks_keeps_the_time() {
        for (hertz, late) in [(90., 1.), (144., 1.), (75., 2.), (50., 3.), (165., 1.)] {
            let ticks: usize = ticks_at(hertz, late, (hertz * 100.) as usize).iter().sum();
            assert!((5990..=6010).contains(&ticks), "{hertz} Hz: {ticks}");
        }
    }

    #[test]
    fn a_picture_that_stays_twice_as_long_is_two_ticks() {
        let (mut pace, beat) = (Pace::default(), Duration::from_nanos(16_666_667));
        for _ in 0..40 { pace.steps(beat, Ticking::RealTime); }
        assert_eq!([beat, beat * 2, beat, beat * 3].map(|time| pace.steps(time, Ticking::RealTime)), [1, 2, 1, 3]);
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
