//! Host input: what a frame admits (actions, pointer, gamepads, physical
//! input, UI edits, host data, presentation receipts) and the per-frame scope
//! that consumes it.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

use super::EngineRuntime;
use crate::{
    diagnostics::Diagnostic,
    project::{InputFrame, Visibility},
    values::Vec2,
    world::WorldSnapshot,
};

/// Where the pointer is and whether it is down.
#[derive(Debug, Clone, Default)]
pub(super) struct Pointer {
    pub(super) position: Vec2,
    pub(super) screen_position: Vec2,
    pub(super) down: bool,
}

/// What a host reports once and a tick consumes.
#[derive(Debug, Clone, Default)]
struct Once {
    sliders: BTreeMap<String, crate::project::SliderInteraction>,
    text_inputs: BTreeMap<String, crate::project::TextInputInteraction>,
    /// Parsed at admission (shared, so a tick and its retry do not copy it).
    host_data: BTreeMap<String, Rc<serde_json::Value>>,
    visibility: Option<Visibility>,
}

/// What only this tick reads: which actions changed, and what was reported once.
#[derive(Debug, Clone, Default)]
struct TickInput {
    pressed: BTreeSet<String>,
    released: BTreeSet<String>,
    once: Once,
}

/// Everything hosts put in. Hosts write what is held and what waits for the
/// next tick; games read what is held and what [`InputTick`] made of the rest.
#[derive(Debug, Clone, Default)]
pub(super) struct InputState {
    physical: crate::physical_input_session::PhysicalSession,
    down: BTreeMap<String, bool>,
    /// `down` as the last committed tick saw it.
    previous_down: BTreeMap<String, bool>,
    /// Whether the last committed tick left the game put away.
    hidden: bool,
    pointer: Pointer,
    /// Connected gamepads' sticks and triggers this tick (buttons are actions).
    gamepads: Vec<crate::project::GamepadInput>,
    now: TickInput,
    pending: Once,
    pending_presentation: crate::PresentationResourceInput,
    pending_data_assets: Option<Vec<crate::DataAssetReceipt>>,
    /// Every name scripts have asked about, for INPUT_ACTION_UNKNOWN. Shared, not
    /// copied, when a reload snapshots this state.
    #[cfg(feature = "dev-tools")]
    action_reads: Rc<RefCell<BTreeSet<String>>>,
}

/// What games and the runtime read.
impl InputState {
    /// Before the first tick: the host data `Game.start` reads. The first tick
    /// puts its own in its place.
    pub(super) fn at_start(host_data: BTreeMap<String, Rc<serde_json::Value>>) -> Self {
        Self { now: TickInput { once: Once { host_data, ..Default::default() }, ..Default::default() }, ..Default::default() }
    }

    pub(super) fn is_down(&self, action: &str) -> bool {
        self.note_action_read(action);
        self.down.get(action).copied().unwrap_or(false)
    }

    pub(super) fn was_pressed(&self, action: &str) -> bool {
        self.note_action_read(action);
        self.now.pressed.contains(action)
    }

    pub(super) fn was_released(&self, action: &str) -> bool {
        self.note_action_read(action);
        self.now.released.contains(action)
    }

    pub(super) fn any_pressed(&self) -> bool {
        !self.now.pressed.is_empty()
    }

    pub(super) fn pointer(&self) -> &Pointer {
        &self.pointer
    }

    pub(super) fn gamepads(&self) -> &[crate::project::GamepadInput] {
        &self.gamepads
    }

    pub(super) fn slider(&self, id: &str) -> Option<&crate::project::SliderInteraction> {
        self.now.once.sliders.get(id)
    }

    pub(super) fn text_input(&self, id: &str) -> Option<&crate::project::TextInputInteraction> {
        self.now.once.text_inputs.get(id)
    }

    pub(super) fn host_data(&self, channel: &str) -> Option<&serde_json::Value> {
        self.now.once.host_data.get(channel).map(Rc::as_ref)
    }

    /// Whether this tick begins with `Game.onHide`, and with `Game.onShow` after how many seconds. A return whose
    /// leaving no tick heard of has both, so the two always come in pairs.
    pub(super) fn visibility_calls(&self) -> (bool, Option<f64>) {
        match self.now.once.visibility {
            None => (false, None),
            Some(Visibility::Hide) => (!self.hidden, None),
            Some(Visibility::Show { away }) => (!self.hidden, Some(away)),
        }
    }

    pub(super) fn physical(&self) -> &crate::physical_input_session::PhysicalSession {
        &self.physical
    }

    /// What the host says of its presentation resources, for the next tick.
    pub(super) fn pending_presentation(&self) -> &crate::PresentationResourceInput {
        &self.pending_presentation
    }

    #[cfg(feature = "dev-tools")]
    fn note_action_read(&self, action: &str) {
        let mut reads = self.action_reads.borrow_mut();
        if !reads.contains(action) {
            reads.insert(action.to_string());
        }
    }

    #[cfg(not(feature = "dev-tools"))]
    fn note_action_read(&self, _action: &str) {}

    /// Every action a script asked about, and every one a host has sent.
    #[cfg(feature = "dev-tools")]
    pub(super) fn action_reads(&self) -> BTreeSet<String> {
        self.action_reads.borrow().clone()
    }

    #[cfg(feature = "dev-tools")]
    pub(super) fn sent_actions(&self) -> impl Iterator<Item = &String> {
        self.down.keys()
    }
}

/// What hosts put in.
impl InputState {
    /// Retryable host barriers must not discard an unconsumed semantic
    /// event. Repeated frames are idempotent; conflicting replacements
    /// are rejected before admitting any part of the new frame.
    pub(super) fn admit(&mut self, frame: &InputFrame, host_data: Vec<(String, Rc<serde_json::Value>)>) -> Result<(), Box<Diagnostic>> {
        let waiting = &self.pending;
        let conflicts = frame.ui_sliders.iter().any(|(id, event)| waiting.sliders.get(id).is_some_and(|old| old != event))
            || frame.ui_text_inputs.iter().any(|(id, event)| waiting.text_inputs.get(id).is_some_and(|old| old != event));
        let presentation_conflict = !self.pending_presentation.is_empty()
            && !frame.presentation_resources.is_empty()
            && self.pending_presentation != frame.presentation_resources;
        let slider_count = with_new(&waiting.sliders, &frame.ui_sliders);
        let text_count = with_new(&waiting.text_inputs, &frame.ui_text_inputs);
        let host_count = with_new(&waiting.host_data, &frame.host_data);
        if conflicts
            || presentation_conflict
            || slider_count > 256
            || text_count > 64
            || host_count > crate::project::HOST_DATA_MAX_CHANNELS
        {
            return Err(Box::new(Diagnostic::error(
                "INPUT_UI_PENDING",
                "Semantic input is still pending",
                "Complete the pending tick with tick() or an unchanged input frame before submitting replacement UI events; no part of this frame was admitted.",
            )));
        }
        self.physical
            .stage(frame.physical.clone())
            .map_err(|e| Box::new(Diagnostic::error("INPUT_PHYSICAL_INVALID", "Physical input admission rejected", e)))?;
        if frame.data_assets.is_some() {
            self.pending_data_assets = frame.data_assets.clone();
        }
        self.down = frame.actions.clone();
        self.gamepads = frame.gamepads.clone();
        self.pending.sliders.extend(frame.ui_sliders.clone());
        self.pending.text_inputs.extend(frame.ui_text_inputs.clone());
        self.pending.host_data.extend(host_data);
        self.pending.visibility = frame.visibility.or(self.pending.visibility);
        if !frame.presentation_resources.is_empty() {
            self.pending_presentation = frame.presentation_resources.clone();
        }
        match &frame.pointer {
            Some(pointer) => {
                self.pointer = Pointer {
                    position: pointer.position,
                    screen_position: pointer.screen_position.unwrap_or(pointer.position),
                    down: pointer.down,
                }
            }
            None => self.pointer.down = false,
        }
        Ok(())
    }

    /// What this tick reads of what waits, and of what changed since the last one.
    fn next_tick(&self) -> TickInput {
        TickInput {
            pressed: newly_down(&self.down, &self.previous_down),
            released: newly_down(&self.previous_down, &self.down),
            once: self.pending.clone(),
        }
    }
}

/// How many entries `waiting` has once `more` joins it.
fn with_new<A, B>(waiting: &BTreeMap<String, A>, more: &BTreeMap<String, B>) -> usize {
    waiting.len() + more.keys().filter(|id| !waiting.contains_key(*id)).count()
}

/// The actions down in `these` and not in `those`.
fn newly_down(these: &BTreeMap<String, bool>, those: &BTreeMap<String, bool>) -> BTreeSet<String> {
    let up = |action: &String| !those.get(action).copied().unwrap_or(false);
    these.iter().filter(|(action, down)| **down && up(action)).map(|(action, _)| action.clone()).collect()
}

// Host writes may arrive several times between ticks. Publish one read-only
// edge snapshot for the tick and advance its held baseline only on success.
// A failed script/physics/job step must not consume the next retry's edges.
pub(super) struct InputTick {
    input: Rc<RefCell<InputState>>,
    down: BTreeMap<String, bool>,
    /// What the tick before read, put back if this one fails.
    previous: TickInput,
    committed: bool,
}

impl InputTick {
    pub(super) fn begin(input: &Rc<RefCell<InputState>>) -> Self {
        let mut state = input.borrow_mut();
        state.physical.begin();
        let now = state.next_tick();
        Self { input: Rc::clone(input), down: state.down.clone(), previous: std::mem::replace(&mut state.now, now), committed: false }
    }

    pub(super) fn commit(mut self) {
        let mut input = self.input.borrow_mut();
        input.previous_down = std::mem::take(&mut self.down);
        if let Some(visibility) = input.now.once.visibility {
            input.hidden = visibility == Visibility::Hide;
        }
        input.pending = Once::default();
        input.pending_presentation = Default::default();
        input.pending_data_assets = None;
        input.physical.commit();
        self.committed = true;
    }
}

impl Drop for InputTick {
    fn drop(&mut self) {
        if !self.committed {
            let mut input = self.input.borrow_mut();
            input.physical.fail();
            input.now = std::mem::take(&mut self.previous);
        }
    }
}

impl EngineRuntime {
    pub fn set_input(&mut self, action: impl Into<String>, is_down: bool) {
        self.cells.input.borrow_mut().down.insert(action.into(), is_down);
    }

    pub fn set_pointer_position(&mut self, position: Vec2) {
        let mut input = self.cells.input.borrow_mut();
        input.pointer.position = position;
        input.pointer.screen_position = position;
    }

    /// Set the host's normalized screen-space pointer without changing the
    /// world-space pointer. Native/Web hosts should use this when their
    /// viewport mapping can provide both coordinates.
    pub fn set_screen_pointer_position(&mut self, position: Vec2) {
        self.cells.input.borrow_mut().pointer.screen_position = position;
    }

    pub fn set_pointer_down(&mut self, is_down: bool) {
        self.cells.input.borrow_mut().pointer.down = is_down;
    }

    /// Apply one host-normalized input frame, advance the fixed-step runtime,
    /// and return the resulting observation.
    ///
    /// Native, Web, iOS and Android adapters should converge on this method
    /// instead of each maintaining a separate input-to-tick convention.
    pub fn tick_with_input(&mut self, frame: &InputFrame) -> Result<WorldSnapshot, Box<Diagnostic>> {
        frame.validate()?;
        let data_tick = self.admit_data_receipts(frame)?;
        let host_data = parse_host_data(frame)?;
        self.cells.input.borrow_mut().admit(frame, host_data)?;
        self.tick_admitted(data_tick).map_err(|mut diagnostic| {
            if frame.physical.is_some() {
                diagnostic.facts["physical_input"] = self.physical_input_report();
            }
            diagnostic
        })
    }

    /// The frame's data receipts, which must match any still pending, begin
    /// this tick's on-demand data delivery.
    fn admit_data_receipts(&self, frame: &InputFrame) -> Result<Option<crate::data_assets::deferred::Tick>, Box<Diagnostic>> {
        let input = self.cells.input.borrow();
        if let (Some(pending), Some(incoming)) = (&input.pending_data_assets, &frame.data_assets)
            && pending != incoming
        {
            return Err(Box::new(Diagnostic::error(
                "INPUT_DATA_ASSETS_PENDING",
                "Data receipts are pending",
                "Complete the pending tick before replacing its data receipts.",
            )));
        }
        self.data_assets().begin_tick(frame.data_assets.as_deref().or(input.pending_data_assets.as_deref()))
    }

    /// A tick without a frame of its own takes the receipts still pending.
    pub(super) fn begin_pending_data(&self) -> Result<Option<crate::data_assets::deferred::Tick>, Box<Diagnostic>> {
        self.data_assets().begin_tick(self.cells.input.borrow().pending_data_assets.as_deref())
    }

    /// Whether the game has `onHide` or `onShow`. A host tells only such a game, so that any other ticks as if nobody left.
    pub fn has_visibility_hooks(&self) -> bool {
        self.script.has_visibility_hooks()
    }

    pub fn physical_input_report(&self) -> serde_json::Value {
        self.cells.input.borrow().physical.report()
    }
}

/// Host data is parsed once, here, before any part of the frame is admitted: a channel
/// that is not JSON rejects the whole frame. Admitted values replace pending ones per
/// channel (latest state wins); they never conflict like one-shot UI edits.
fn parse_host_data(frame: &InputFrame) -> Result<Vec<(String, Rc<serde_json::Value>)>, Box<Diagnostic>> {
    let mut host_data = Vec::with_capacity(frame.host_data.len());
    for (channel, text) in &frame.host_data {
        let value = serde_json::from_str::<serde_json::Value>(text).map_err(|error| {
            Box::new(Diagnostic::error(
                "INPUT_HOST_DATA_INVALID",
                "Host data is not JSON",
                format!("host_data channel {channel:?} is not one JSON value ({error}); no part of this frame was admitted."),
            ))
        })?;
        host_data.push((channel.clone(), Rc::new(value)));
    }
    Ok(host_data)
}

#[cfg(test)]
mod text_input_tick_tests {
    use super::*;
    #[test]
    fn unsuccessful_input_tick_restores_snapshot_and_keeps_pending_edit() {
        let state = Rc::new(RefCell::new(InputState::default()));
        let edit =
            crate::project::TextInputInteraction {
                phase: crate::project::TextInputPhase::Change, text: "王重陽".into(), composing: false
            };
        state.borrow_mut().pending.text_inputs.insert("name".into(), edit.clone());
        {
            let _tick = InputTick::begin(&state);
            assert_eq!(state.borrow().text_input("name"), Some(&edit));
        }
        assert!(state.borrow().text_input("name").is_none());
        assert_eq!(state.borrow().pending.text_inputs["name"], edit);
        InputTick::begin(&state).commit();
        assert!(state.borrow().pending.text_inputs.is_empty());
        InputTick::begin(&state).commit();
        assert!(state.borrow().text_input("name").is_none());
    }
}
