//! Preserve physical key transitions until the simulation can observe them.
//! Action names and the meaning of held/pressed state belong to the caller.
use std::collections::{BTreeMap, BTreeSet, VecDeque};

use winit::keyboard::{KeyCode, PhysicalKey};

#[derive(Default)]
pub(crate) struct ActionQueue {
    physical: BTreeSet<&'static str>,
    presented: BTreeSet<&'static str>,
    pending: BTreeMap<&'static str, VecDeque<bool>>,
}

impl ActionQueue {
    pub(crate) fn event(&mut self, action: &'static str, down: bool) {
        let changed = if down {
            self.physical.insert(action)
        } else {
            self.physical.remove(action)
        };
        // OS key repeats and duplicate releases are not new transitions.
        if changed {
            self.pending.entry(action).or_default().push_back(down);
        }
    }

    /// Advance each key by at most one transition per simulation tick. Different
    /// keys advance together, so a chord is not serialized across game frames.
    pub(crate) fn tick_actions(&mut self) -> impl Iterator<Item = &'static str> + '_ {
        for (action, edges) in &mut self.pending {
            if let Some(down) = edges.pop_front() {
                if down {
                    self.presented.insert(action);
                } else {
                    self.presented.remove(action);
                }
            }
        }
        self.pending.retain(|_, edges| !edges.is_empty());
        self.presented.iter().copied()
    }

    /// Cancel queued taps and release all presented keys on the next tick.
    pub(crate) fn reset(&mut self) {
        self.physical.clear();
        self.presented.clear();
        self.pending.clear();
    }
}

// Physical host keys are neutral action names; games map them to controls.
pub(crate) fn key_action(key: PhysicalKey) -> Option<&'static str> {
    match key {
        PhysicalKey::Code(code) => match code {
            KeyCode::ArrowLeft => Some("Left"), KeyCode::ArrowRight => Some("Right"),
            KeyCode::ArrowUp => Some("Up"), KeyCode::ArrowDown => Some("Down"),
            KeyCode::Delete => Some("Delete"), KeyCode::PageDown => Some("PageDown"),
            KeyCode::ShiftLeft => Some("ShiftLeft"), KeyCode::ShiftRight => Some("ShiftRight"),
            KeyCode::ControlLeft => Some("ControlLeft"), KeyCode::ControlRight => Some("ControlRight"),
            KeyCode::AltLeft => Some("AltLeft"), KeyCode::AltRight => Some("AltRight"),
            KeyCode::Numpad8 => Some("Numpad8"), KeyCode::Numpad2 => Some("Numpad2"),
            KeyCode::Numpad4 => Some("Numpad4"), KeyCode::Numpad6 => Some("Numpad6"),
            KeyCode::Numpad7 => Some("Numpad7"), KeyCode::Numpad9 => Some("Numpad9"),
            KeyCode::Minus => Some("Minus"), KeyCode::Equal => Some("Equal"),
            KeyCode::KeyA => Some("A"), KeyCode::KeyB => Some("B"), KeyCode::KeyC => Some("C"),
            KeyCode::KeyD => Some("D"), KeyCode::KeyE => Some("E"), KeyCode::KeyF => Some("F"),
            KeyCode::KeyG => Some("G"), KeyCode::KeyH => Some("H"), KeyCode::KeyI => Some("I"),
            KeyCode::KeyJ => Some("J"), KeyCode::KeyK => Some("K"), KeyCode::KeyL => Some("L"),
            KeyCode::KeyM => Some("M"), KeyCode::KeyN => Some("N"), KeyCode::KeyO => Some("O"),
            KeyCode::KeyP => Some("P"), KeyCode::KeyQ => Some("Q"), KeyCode::KeyR => Some("R"),
            KeyCode::KeyS => Some("S"), KeyCode::KeyT => Some("T"), KeyCode::KeyU => Some("U"),
            KeyCode::KeyV => Some("V"), KeyCode::KeyW => Some("W"), KeyCode::KeyX => Some("X"),
            KeyCode::KeyY => Some("Y"), KeyCode::KeyZ => Some("Z"),
            KeyCode::Digit0 => Some("0"), KeyCode::Digit1 => Some("1"), KeyCode::Digit2 => Some("2"),
            KeyCode::Digit3 => Some("3"), KeyCode::Digit4 => Some("4"), KeyCode::Digit5 => Some("5"),
            KeyCode::Digit6 => Some("6"), KeyCode::Digit7 => Some("7"), KeyCode::Digit8 => Some("8"),
            KeyCode::Digit9 => Some("9"), KeyCode::Space => Some("Space"), KeyCode::Enter => Some("Enter"),
            KeyCode::Escape => Some("Escape"), KeyCode::Insert => Some("Insert"),
            KeyCode::Home => Some("Home"), KeyCode::PageUp => Some("PageUp"),
            _ => None,
        },
        _ => None,
    }
}

#[cfg(test)]
mod key_tests {
    #[test]
    fn physical_keys_have_game_neutral_names() {
        use winit::keyboard::{KeyCode, PhysicalKey};
        for (key, name) in [(KeyCode::KeyW,"W"), (KeyCode::KeyQ,"Q"),
            (KeyCode::KeyT,"T"), (KeyCode::KeyG,"G"), (KeyCode::ArrowUp,"Up"),
            (KeyCode::ArrowDown,"Down"), (KeyCode::ArrowLeft,"Left"),
            (KeyCode::Space,"Space"), (KeyCode::Digit1,"1"), (KeyCode::Escape,"Escape"),
            (KeyCode::Insert,"Insert"), (KeyCode::Home,"Home"), (KeyCode::PageUp,"PageUp")] {
            assert_eq!(super::key_action(PhysicalKey::Code(key)), Some(name));
        }
        assert_eq!(super::key_action(PhysicalKey::Code(KeyCode::F12)), None);
    }
}

#[cfg(test)]
mod tests {
    use super::ActionQueue;

    fn tick(queue: &mut ActionQueue) -> Vec<&'static str> {
        queue.tick_actions().collect()
    }

    #[test]
    fn short_tap_survives_until_a_down_tick_then_an_up_tick() {
        let mut queue = ActionQueue::default();
        queue.event("W", true);
        queue.event("W", false);
        assert_eq!(tick(&mut queue), ["W"]);
        assert!(tick(&mut queue).is_empty());
        assert!(tick(&mut queue).is_empty());
    }

    #[test]
    fn held_keys_and_autorepeat_do_not_create_extra_edges() {
        let mut queue = ActionQueue::default();
        queue.event("Space", true);
        assert_eq!(tick(&mut queue), ["Space"]);
        for _ in 0..5 {
            queue.event("Space", true);
        }
        assert_eq!(tick(&mut queue), ["Space"]);
        assert_eq!(tick(&mut queue), ["Space"]);
        queue.event("Space", false);
        queue.event("Space", false);
        assert!(tick(&mut queue).is_empty());
        queue.event("Space", true);
        assert_eq!(tick(&mut queue), ["Space"]);
    }

    #[test]
    fn rapid_taps_keep_their_order_and_chords_advance_together() {
        let mut queue = ActionQueue::default();
        for _ in 0..2 {
            queue.event("A", true);
            queue.event("A", false);
        }
        queue.event("D", true);
        queue.event("D", false);
        assert_eq!(tick(&mut queue), ["A", "D"]);
        assert!(tick(&mut queue).is_empty());
        assert_eq!(tick(&mut queue), ["A"]);
        assert!(tick(&mut queue).is_empty());
    }

    #[test]
    fn reset_discards_pending_taps_and_releases_held_keys() {
        let mut queue = ActionQueue::default();
        queue.event("Held", true);
        assert_eq!(tick(&mut queue), ["Held"]);
        queue.event("Pending", true);
        queue.event("Pending", false);
        queue.reset();
        assert!(tick(&mut queue).is_empty());
        // A late physical release cannot replay an old transition.
        queue.event("Held", false);
        assert!(tick(&mut queue).is_empty());
        queue.event("Held", true);
        assert_eq!(tick(&mut queue), ["Held"]);
    }
}
