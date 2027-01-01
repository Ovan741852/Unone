//! Whether the player put the game away, since when, and what the game has yet to hear of it (docs/put-away.md).
use std::time::{Instant, SystemTime};

use unone_engine::Visibility;

#[derive(Default)]
pub(crate) struct Away {
    /// What the clocks said when the player left, until the game heard of the return.
    left: Option<(Instant, SystemTime)>,
    word: Option<Visibility>,
}

impl Away {
    pub(crate) fn leave(&mut self) {
        // A glance that no tick ran in counts as away.
        self.left.get_or_insert_with(|| (Instant::now(), SystemTime::now()));
        self.word = Some(Visibility::Hide);
    }

    /// The player is here: back, or for the first time, which is no news.
    pub(crate) fn back(&mut self) {
        if let Some((clock, calendar)) = self.left {
            // The clock may stand still while the device sleeps, and the calendar may be set back: the longer one is right.
            let away = clock.elapsed().max(calendar.elapsed().unwrap_or_default());
            self.word = Some(Visibility::Show { away: away.as_secs_f64() });
        }
    }

    /// What the next tick tells the game, once.
    pub(crate) fn take(&mut self) -> Option<Visibility> {
        let word = self.word.take();
        if matches!(word, Some(Visibility::Show { .. })) {
            self.left = None;
        }
        word
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn each_word_is_told_once_and_the_first_look_is_none() {
        let mut away = Away::default();
        away.back();
        assert_eq!(away.take(), None);
        away.leave();
        assert_eq!((away.take(), away.take()), (Some(Visibility::Hide), None));
        away.back();
        assert!(matches!(away.take(), Some(Visibility::Show { away }) if (0. ..5.).contains(&away)));
        away.back();
        assert_eq!(away.take(), None);
    }

    #[test]
    fn the_longer_clock_counts_and_a_glance_between_ticks_does_not_start_it_again() {
        let mut away = Away::default();
        // As after a night of sleep, which the clock did not count.
        away.left = Some((Instant::now(), SystemTime::now() - Duration::from_secs(3600)));
        away.back();
        away.leave();
        away.back();
        let Some(Visibility::Show { away: seconds }) = away.take() else { panic!("no return") };
        assert!((3600. ..3605.).contains(&seconds), "{seconds}");
        // A calendar set back while the player was away.
        away.left = Some((Instant::now(), SystemTime::now() + Duration::from_secs(3600)));
        away.back();
        assert!(matches!(away.take(), Some(Visibility::Show { away }) if (0. ..5.).contains(&away)));
    }
}
