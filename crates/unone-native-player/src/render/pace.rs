//! How large a world is drawn while the GPU cannot keep up: smaller, down to the scene pass's `min_scale`, and larger
//! again once there is room.
//!
//! A GPU with little to do runs slower to save power, so a long frame says nothing by itself. It is late when it nearly
//! fills its time: then the GPU runs as fast as it can. Whether a larger world fits is told by how long the frame would
//! take at that speed, which the gauge (gauge.rs) knows.
//!
//! A fight that begins is too much from one frame to the next. Where the gauge says that a frame is late even at full
//! speed, three of them in a row are enough; without that the mean of fifteen decides, a second in which each is late.

use std::collections::BTreeMap;

use super::clock::{GAUGE, UNTIL_SCREEN};

/// The most pixels to a point a 3D world is drawn with, as in the Web player.
const MOST_WORLD_PIXELS: f64 = 2.;
/// The least and the most of its full width and height where the game leaves that to the player, as in the Web player.
pub(super) const UNSAID: [f64; 2] = [0.625, 1.];
/// One frame of the 60 a second a game has.
const FRAME_MS: f64 = 1000. / 60.;
/// Shares of a frame: from here on the next one is late; what to aim for then; and what a larger world may take.
const LATE: f64 = 0.9;
const AIM: f64 = 0.7;
const ROOM: f64 = 0.75;
/// Frames whose mean decides.
const FRAMES: usize = 15;
/// Frames in a row that would be late at full speed, and there is no need to wait for a mean.
const SURE: usize = 3;
/// The steps scales go in, so that the targets are not made anew for nothing.
const STEP: f64 = 1. / 16.;
/// How many times in a row there has to be room before the world grows, at first and at most.
const PATIENCE: [u32; 2] = [3, 48];

/// How large a 3D world is drawn on a screen of so many pixels to a point, of the screen.
pub(super) fn world_share(pixel_ratio: f64) -> f64 {
    (MOST_WORLD_PIXELS / pixel_ratio).min(1.)
}

/// A game's own share leaves every point a pixel: a phone's three to a point can do with fewer, a monitor's one cannot.
pub(super) fn on_screen([least, most]: [f64; 2], pixel_ratio: f64) -> [f64; 2] {
    [least, most.max(1. / pixel_ratio.clamp(1., MOST_WORLD_PIXELS))]
}

pub(super) struct Pace {
    scale: f64,
    total: f64,
    frames: usize,
    /// What the gauge took after those frames, and at the GPU's full speed.
    gauges: Vec<f64>,
    full_speed: Option<f64>,
    /// How fast it ran at the last look, of its full speed.
    speed: Option<f64>,
    /// How many times in a row there was room.
    room: u32,
    patience: u32,
    /// How many times it has looked since the world last grew.
    since_grown: u32,
    /// The shares of a frame that the last ones would take at full speed, as long as each is too much.
    too_much: Vec<f64>,
    /// Frames drawn at another size whose times have yet to come.
    of_before: usize,
}

impl Default for Pace {
    fn default() -> Self {
        Self { scale: 1., total: 0., frames: 0, gauges: Vec::with_capacity(FRAMES), full_speed: None, speed: None, room: 0, patience: PATIENCE[0], since_grown: u32::MAX, too_much: Vec::with_capacity(SURE), of_before: 0 }
    }
}

impl Pace {
    /// The scale to draw at, between the least and the most the game allows.
    pub(super) fn scale(&self, [least, most]: [f64; 2]) -> f64 {
        self.scale.clamp(least, most)
    }

    /// How fast the GPU ran lately, of its full speed, where there is a gauge.
    pub(super) fn speed(&self) -> Option<f64> {
        self.speed
    }

    /// Whether the next frame's time is needed at once, out of turn.
    pub(super) fn in_a_hurry(&self) -> bool {
        !self.too_much.is_empty()
    }

    /// The times of the frames that came back, oldest first, while so many more are `under_way`. Without a `range` there is
    /// no world whose size could change, and only the GPU's speed is followed.
    pub(super) fn take(&mut self, frames: &[BTreeMap<&'static str, f64>], under_way: usize, range: Option<[f64; 2]>) {
        for (at, frame) in frames.iter().enumerate() {
            let Some(ms) = frame.get(UNTIL_SCREEN).or(frame.get("frame")) else { continue };
            let gauge = frame.get(GAUGE).copied();
            match range {
                Some(range) => self.took(*ms, gauge, range, frames.len() - at - 1 + under_way),
                None => { self.mean_with(*ms, gauge); }
            }
        }
    }

    /// The GPU took so long for a frame, and for the gauge after it. `under_way`: how many frames whose times are to come
    /// are drawn already.
    fn took(&mut self, ms: f64, gauge: Option<f64>, range: [f64; 2], under_way: usize) {
        if self.of_before > 0 {
            self.of_before -= 1;
            return;
        }
        let before = self.scale(range);
        self.add(ms, gauge, range);
        if self.scale(range) != before {
            (self.total, self.frames, self.of_before) = (0., 0, under_way);
            self.gauges.clear();
            self.too_much.clear();
        }
    }

    fn add(&mut self, ms: f64, gauge: Option<f64>, range: [f64; 2]) {
        let needed = gauge.zip(self.full_speed).map(|(now, full)| ms / FRAME_MS * (full / now).min(1.)).filter(|needed| *needed > LATE);
        match needed {
            Some(needed) => self.too_much.push(needed),
            None => self.too_much.clear(),
        }
        if self.too_much.len() == SURE {
            let needed = self.too_much.drain(..).sum::<f64>() / SURE as f64;
            self.shrink(needed, range);
        }
        if let Some(mean) = self.mean_with(ms, gauge) {
            self.look(mean, range);
        }
    }

    /// The share of their time that the last frames took, once there are enough of them.
    fn mean_with(&mut self, ms: f64, gauge: Option<f64>) -> Option<f64> {
        self.total += ms;
        self.frames += 1;
        self.gauges.extend(gauge);
        if self.frames < FRAMES { return None; }
        let mean = self.total / FRAMES as f64 / FRAME_MS;
        (self.total, self.frames) = (0., 0);
        self.look_at_gauge(mean > LATE);
        Some(mean)
    }

    /// What is late runs at full speed, also where that is less than it was: a warm phone slows down.
    fn look_at_gauge(&mut self, late: bool) {
        self.gauges.sort_by(f64::total_cmp);
        let now = self.gauges.get(self.gauges.len() / 2).copied();
        self.gauges.clear();
        self.full_speed = now.map(|now| if late { now } else { self.full_speed.map_or(now, |full| full.min(now)) }).or(self.full_speed);
        self.speed = now.zip(self.full_speed).map(|(now, full)| full / now);
    }

    fn look(&mut self, share: f64, range @ [least, most]: [f64; 2]) {
        let now = self.scale(range);
        let at_full_speed = share * self.speed.unwrap_or(1.);
        self.since_grown = self.since_grown.saturating_add(1);
        let larger = (now + 2. * STEP).min(most);
        if share > LATE && now > least {
            self.shrink(share, range);
        } else if larger > now && at_full_speed * (larger / now).powi(2) < ROOM {
            self.room += 1;
            if self.room >= self.patience {
                (self.scale, self.room, self.since_grown) = (larger, 0, 0);
            }
        } else {
            self.room = 0;
        }
    }

    /// To the size that fits, when frames take such a share of their time.
    fn shrink(&mut self, share: f64, range @ [least, _]: [f64; 2]) {
        let now = self.scale(range);
        // Growing was too early: wait longer the next time.
        if self.since_grown <= PATIENCE[0] {
            self.patience = (self.patience * 2).min(PATIENCE[1]);
        }
        let fits = now * (AIM / share).sqrt();
        self.scale = ((fits / STEP).floor() * STEP).min(now - STEP).max(least);
        self.room = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_game_without_a_world_tells_the_gpus_speed_and_changes_no_size() {
        let mut pace = Pace::default();
        let frames = |ms: f64, gauge: f64| vec![BTreeMap::from([("frame", ms), (GAUGE, gauge)]); FRAMES as usize];
        pace.take(&frames(3., 0.3), 0, None);
        pace.take(&frames(9., 0.9), 0, None);
        assert!((pace.speed().unwrap() - 1. / 3.).abs() < 1e-9);
        pace.take(&frames(40., 0.9), 0, None);
        assert_eq!((pace.scale([0.5, 1.]), pace.in_a_hurry()), (Pace::default().scale([0.5, 1.]), false));
    }

    #[test]
    fn a_world_has_two_pixels_to_a_point_at_most() {
        assert_eq!([1., 2., 4.].map(world_share), [1., 1., 0.5]);
    }

    #[test]
    fn a_games_own_scale_leaves_every_point_a_pixel() {
        assert_eq!([1., 1.6, 2., 3.].map(|ratio| on_screen([0.25, 0.5], ratio)), [[0.25, 1.], [0.25, 0.625], [0.25, 0.5], [0.25, 0.5]]);
        assert_eq!([1., 3.].map(|ratio| on_screen(UNSAID, ratio)), [UNSAID; 2]);
    }

    /// Plays `seconds` of frames that would take `full` ms at full size, a tenth of it whatever the size; every fourth
    /// is timed. The scales it went through.
    fn play(pace: &mut Pace, range: [f64; 2], full: f64, seconds: usize) -> Vec<f64> {
        let mut went = vec![pace.scale(range)];
        for _ in 0..seconds * FRAMES {
            let scale = pace.scale(range);
            pace.took(full * (0.1 + 0.9 * scale * scale), None, range, 0);
            if pace.scale(range) != went[went.len() - 1] {
                went.push(pace.scale(range));
            }
        }
        went
    }

    #[test]
    fn a_world_that_is_late_shrinks_at_once_and_no_farther_than_allowed() {
        let mut pace = Pace::default();
        assert_eq!(play(&mut pace, [0.5, 1.], 14., 20), [1.], "it keeps up");
        let went = play(&mut pace, [0.5, 1.], 20., 20);
        assert_eq!(went.len(), 2, "one change is enough: {went:?}");
        assert!(20. * (0.1 + 0.9 * went[1] * went[1]) < LATE * FRAME_MS && went[1] > 0.7, "{went:?}");
        assert_eq!(play(&mut Pace::default(), [0.5, 1.], 200., 20).last(), Some(&0.5));
        assert_eq!(play(&mut Pace::default(), [0.75, 0.75], 200., 20), [0.75], "a game that allows one size has that");
    }

    #[test]
    fn it_grows_again_with_room_and_does_not_go_to_and_fro() {
        let mut pace = Pace::default();
        play(&mut pace, [0.5, 1.], 40., 10);
        assert_eq!(play(&mut pace, [0.5, 1.], 8., 60).last(), Some(&1.));
        // A larger world that is late each time is tried ever more seldom: in ten minutes a few times.
        let mut pace = Pace { scale: 0.75, ..Default::default() };
        let mut changes = 0;
        for _ in 0..600 {
            let before = pace.scale([0.5, 1.]);
            pace.look(if before > 0.8 { 0.95 } else { 0.5 }, [0.5, 1.]);
            changes += u32::from(pace.scale([0.5, 1.]) > before);
        }
        assert!(changes < 20, "grew {changes} times");
    }

    /// A phone's GPU for `seconds`: frames that take `full` ms at full size and full speed, and a clock that goes as slow
    /// as it may while they fit. The scale at the end, and how many frames of those timed were late.
    fn play_on_a_phone(pace: &mut Pace, clock: &mut f64, full: f64, seconds: usize, gauged: bool) -> (f64, usize) {
        let (range, mut late) = ([0.625, 1.], 0);
        for _ in 0..seconds * FRAMES {
            let scale = pace.scale(range);
            let ms = full * (0.1 + 0.9 * scale * scale) / *clock;
            late += usize::from(ms > FRAME_MS);
            pace.took(ms, gauged.then_some(0.1 / *clock), range, 0);
            *clock = (*clock * (1. + 0.3 * (ms / FRAME_MS / 0.8 - 1.))).clamp(0.3, 1.);
        }
        (pace.scale(range), late)
    }

    #[test]
    fn a_gpu_that_slows_down_when_it_may_does_not_keep_the_world_small() {
        for gauged in [false, true] {
            let (mut pace, mut clock) = (Pace::default(), 1.);
            assert_eq!(play_on_a_phone(&mut pace, &mut clock, 25., 20, gauged).0, 0.625, "a fight is too much");
            let (scale, late) = play_on_a_phone(&mut pace, &mut clock, 9., 30, gauged);
            assert_eq!(scale, if gauged { 1. } else { 0.625 }, "the light picture after it, {clock}");
            assert!(late < 4, "{late} late");
            let (_, late) = play_on_a_phone(&mut pace, &mut clock, 15.5, 60, gauged);
            assert!(late < 60, "{late} late");
        }
    }

    #[test]
    fn a_warm_phone_is_as_fast_as_it_is_when_it_is_late() {
        let mut pace = Pace::default();
        (0..FRAMES).for_each(|_| pace.took(5., Some(0.1), [0.5, 1.], 0));
        (0..FRAMES).for_each(|_| pace.took(10., Some(0.2), [0.5, 1.], 0));
        assert_eq!(pace.speed(), Some(0.5), "it takes its time");
        (0..FRAMES).for_each(|_| pace.took(18., Some(0.2), [0.5, 1.], 0));
        assert_eq!(pace.speed(), Some(1.), "that is all it has");
    }

    #[test]
    fn a_fight_that_begins_shrinks_the_world_in_three_frames_and_once() {
        let (mut pace, range) = (Pace::default(), [0.5, 1.]);
        (0..FRAMES).for_each(|_| pace.took(8., Some(0.1), range, 0));
        pace.took(30., Some(0.1), range, 2);
        assert!(pace.in_a_hurry(), "the next frame is timed too");
        pace.took(8., Some(0.1), range, 2);
        assert!(!pace.in_a_hurry() && pace.scale(range) == 1., "one frame is no fight");
        (0..SURE).for_each(|_| pace.took(24., Some(0.1), range, 2));
        let scale = pace.scale(range);
        assert!(24. * scale * scale < LATE * FRAME_MS && scale > 0.6, "{scale}");
        (0..2).for_each(|_| pace.took(24., Some(0.1), range, 2));
        assert!(!pace.in_a_hurry(), "those were drawn before");
        (0..FRAMES * 3).for_each(|_| pace.took(24. * scale * scale, Some(0.1), range, 2));
        assert_eq!(pace.scale(range), scale);
    }

    #[test]
    fn a_gpu_that_only_has_to_wake_up_does_not_shrink_the_world() {
        let (mut pace, range) = (Pace::default(), [0.5, 1.]);
        (0..FRAMES).for_each(|_| pace.took(8., Some(0.1), range, 0));
        for clock in [0.4, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 1., 1., 1.] { pace.took(12. / clock, Some(0.1 / clock), range, 2); }
        assert_eq!(pace.scale(range), 1.);
    }
}
