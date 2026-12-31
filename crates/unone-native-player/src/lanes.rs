//! Whether a tick runs beside the drawing. By itself a frame runs its tick and then draws what came of it. When the two
//! together no longer fit, the next tick runs while this one is drawn, and a frame takes as long as the longer of them.
//! That costs one tick between a touch and its answer, so a game that fits goes without.
use std::time::Duration;

use serde::Deserialize;

/// `--rules auto|beside|inline`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Mode {
    /// Beside while they do not fit; inline in a tool run, whose frames are compared.
    #[default]
    Auto,
    Beside,
    Inline,
}

impl Mode {
    pub(crate) fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "auto" => Self::Auto,
            "beside" => Self::Beside,
            "inline" => Self::Inline,
            _ => return None,
        })
    }
}

/// Two thirds of a frame: beyond that a busy moment misses the display.
const TIGHT: Duration = Duration::from_millis(11);
/// Half a frame: there is room again for both.
const ROOMY: Duration = Duration::from_millis(8);
/// Tight frames, less the others, before the tick goes beside: one that only loaded something does not count.
const TIGHT_FRAMES: u32 = 3;
/// Roomy frames in a row before it comes back: five seconds.
const ROOMY_FRAMES: u32 = 300;

pub(crate) struct Lanes {
    mode: Mode,
    beside: bool,
    tight: u32,
    roomy: u32,
    /// Frames that began a tick beside their drawing.
    frames: u64,
}

impl Lanes {
    pub(crate) fn new(mode: Mode, tool_run: bool) -> Self {
        let mode = if mode == Mode::Auto && tool_run { Mode::Inline } else { mode };
        Self { mode, beside: mode == Mode::Beside, tight: 0, roomy: 0, frames: 0 }
    }

    /// Whether this frame begins the next tick before it draws.
    pub(crate) fn go_beside(&mut self) -> bool {
        self.frames += u64::from(self.beside);
        self.beside
    }

    /// A frame ran `ticks` and did `own` of its own, waiting left out.
    pub(crate) fn worked(&mut self, ticks: Duration, own: Duration) {
        if self.mode != Mode::Auto {
            return;
        }
        let both = ticks + own;
        self.tight = if both > TIGHT { self.tight + 1 } else { self.tight.saturating_sub(1) };
        self.roomy = if both < ROOMY { self.roomy + 1 } else { 0 };
        if !self.beside && self.tight >= TIGHT_FRAMES {
            (self.beside, self.roomy) = (true, 0);
        } else if self.beside && self.roomy >= ROOMY_FRAMES {
            (self.beside, self.tight) = (false, 0);
        }
    }

    pub(crate) fn report(&self) -> serde_json::Value {
        serde_json::json!({"mode": format!("{:?}", self.mode).to_lowercase(), "frames_beside": self.frames})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HALF: Duration = Duration::from_millis(3);
    const LONG: Duration = Duration::from_millis(8);

    #[test]
    fn a_game_goes_beside_its_drawing_while_both_do_not_fit_and_comes_back_when_they_do() {
        let mut lanes = Lanes::new(Mode::Auto, false);
        for _ in 0..100 {
            lanes.worked(HALF, HALF);
            lanes.worked(LONG, LONG);
            assert!(!lanes.go_beside(), "every other frame is roomy");
        }
        for _ in 0..TIGHT_FRAMES {
            lanes.worked(LONG, LONG);
        }
        assert!(lanes.go_beside());
        for _ in 0..ROOMY_FRAMES - 1 {
            lanes.worked(HALF, HALF);
        }
        lanes.worked(HALF, LONG - HALF / 2);
        assert!(lanes.go_beside(), "one frame without room begins the wait again");
        for _ in 0..ROOMY_FRAMES {
            lanes.worked(HALF, HALF);
        }
        assert!(!lanes.go_beside());
    }

    #[test]
    fn a_tool_run_ticks_inline_unless_it_is_told_otherwise() {
        for (mode, tool_run, beside) in [(Mode::Auto, true, false), (Mode::Beside, true, true), (Mode::Inline, false, false)] {
            let mut lanes = Lanes::new(mode, tool_run);
            for _ in 0..10 {
                lanes.worked(LONG, LONG);
            }
            assert_eq!(lanes.go_beside(), beside, "{mode:?}");
        }
    }
}
