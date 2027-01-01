//! How large a world is drawn while the GPU cannot keep up: smaller, down to the scene pass's `min_scale`, and larger
//! again once there is room.
//!
//! It acts only when frames are about to be late. A GPU with little to do runs slower to save power, so a long frame
//! says nothing until it nearly fills its time.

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
    /// How many times in a row there was room.
    room: u32,
    patience: u32,
    /// How many times it has looked since the world last grew.
    since_grown: u32,
}

impl Default for Pace {
    fn default() -> Self {
        Self { scale: 1., total: 0., frames: 0, room: 0, patience: PATIENCE[0], since_grown: u32::MAX }
    }
}

impl Pace {
    /// The scale to draw at, between the least and the most the game allows.
    pub(super) fn scale(&self, [least, most]: [f64; 2]) -> f64 {
        self.scale.clamp(least, most)
    }

    /// The GPU took so long for a frame.
    pub(super) fn took(&mut self, ms: f64, range: [f64; 2]) {
        self.total += ms;
        self.frames += 1;
        if self.frames == FRAMES {
            let mean = self.total / FRAMES as f64 / FRAME_MS;
            (self.total, self.frames) = (0., 0);
            self.look(mean, range);
        }
    }

    fn look(&mut self, share: f64, range @ [least, most]: [f64; 2]) {
        let now = self.scale(range);
        self.since_grown = self.since_grown.saturating_add(1);
        let larger = (now + 2. * STEP).min(most);
        if share > LATE && now > least {
            // Growing was too early: wait longer the next time.
            if self.since_grown <= PATIENCE[0] {
                self.patience = (self.patience * 2).min(PATIENCE[1]);
            }
            let fits = now * (AIM / share).sqrt();
            self.scale = ((fits / STEP).floor() * STEP).min(now - STEP).max(least);
            self.room = 0;
        } else if larger > now && share * (larger / now).powi(2) < ROOM {
            self.room += 1;
            if self.room >= self.patience {
                (self.scale, self.room, self.since_grown) = (larger, 0, 0);
            }
        } else {
            self.room = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
            pace.took(full * (0.1 + 0.9 * scale * scale), range);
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
}
