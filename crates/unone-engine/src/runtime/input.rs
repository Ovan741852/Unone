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
    project::InputFrame,
    world::{Vec2, WorldSnapshot},
};

#[derive(Debug, Clone, Default)]
pub(super) struct InputState {
    pub(super) physical: crate::physical_input_session::PhysicalSession,
    pub(super) down: BTreeMap<String, bool>,
    pub(super) previous_down: BTreeMap<String, bool>,
    pub(super) pressed: BTreeSet<String>,
    pub(super) released: BTreeSet<String>,
    pub(super) pointer: PointerState,
    /// Connected gamepads' sticks and triggers this tick (buttons are actions).
    pub(super) gamepads: Vec<crate::project::GamepadInput>,
    pub(super) ui_sliders: BTreeMap<String, crate::project::SliderInteraction>,
    pub(super) pending_ui_sliders: BTreeMap<String, crate::project::SliderInteraction>,
    pub(super) ui_text_inputs: BTreeMap<String, crate::project::TextInputInteraction>,
    pub(super) pending_ui_text_inputs: BTreeMap<String, crate::project::TextInputInteraction>,
    /// Host data parsed at admission (shared, so a tick and its retry do not copy it).
    pub(super) host_data: BTreeMap<String, Rc<serde_json::Value>>,
    pub(super) pending_host_data: BTreeMap<String, Rc<serde_json::Value>>,
    pub(super) pending_presentation: crate::PresentationResourceInput,
    pub(super) pending_data_assets: Option<Vec<crate::DataAssetReceipt>>,
    /// Every name scripts have asked about, for INPUT_ACTION_UNKNOWN. Shared, not
    /// copied, when a reload snapshots this state.
    #[cfg(feature = "dev-tools")]
    pub(super) action_reads: Rc<RefCell<BTreeSet<String>>>,
}

#[cfg(feature = "dev-tools")]
impl InputState {
    pub(super) fn note_action_read(&self, action: &str) {
        let mut reads = self.action_reads.borrow_mut();
        if !reads.contains(action) {
            reads.insert(action.to_string());
        }
    }
}

impl InputState {
    /// Retryable host barriers must not discard an unconsumed semantic
    /// event. Repeated frames are idempotent; conflicting replacements
    /// are rejected before admitting any part of the new frame.
    pub(super) fn admit(&mut self, frame: &InputFrame, host_data: Vec<(String, Rc<serde_json::Value>)>) -> Result<(), Box<Diagnostic>> {
        let conflicts = frame.ui_sliders.iter().any(|(id, event)| self.pending_ui_sliders.get(id).is_some_and(|old| old != event))
            || frame.ui_text_inputs.iter().any(|(id, event)| self.pending_ui_text_inputs.get(id).is_some_and(|old| old != event));
        let presentation_conflict = !self.pending_presentation.is_empty()
            && !frame.presentation_resources.is_empty()
            && self.pending_presentation != frame.presentation_resources;
        let slider_count =
            self.pending_ui_sliders.len() + frame.ui_sliders.keys().filter(|id| !self.pending_ui_sliders.contains_key(*id)).count();
        let text_count = self.pending_ui_text_inputs.len()
            + frame.ui_text_inputs.keys().filter(|id| !self.pending_ui_text_inputs.contains_key(*id)).count();
        let host_count =
            self.pending_host_data.len() + frame.host_data.keys().filter(|channel| !self.pending_host_data.contains_key(*channel)).count();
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
        self.pending_ui_sliders.extend(frame.ui_sliders.clone());
        self.pending_ui_text_inputs.extend(frame.ui_text_inputs.clone());
        self.pending_host_data.extend(host_data);
        if !frame.presentation_resources.is_empty() {
            self.pending_presentation = frame.presentation_resources.clone();
        }
        Ok(())
    }
}

// Host writes may arrive several times between ticks. Publish one read-only
// edge snapshot for the tick and advance its held baseline only on success.
// A failed script/physics/job step must not consume the next retry's edges.
pub(super) struct InputTick {
    input: Rc<RefCell<InputState>>,
    down: BTreeMap<String, bool>,
    previous_pressed: BTreeSet<String>,
    previous_released: BTreeSet<String>,
    previous_ui_sliders: BTreeMap<String, crate::project::SliderInteraction>,
    previous_ui_text_inputs: BTreeMap<String, crate::project::TextInputInteraction>,
    previous_host_data: BTreeMap<String, Rc<serde_json::Value>>,
    committed: bool,
}

impl InputTick {
    pub(super) fn begin(input: &Rc<RefCell<InputState>>) -> Self {
        let mut state = input.borrow_mut();
        state.physical.begin();
        let pressed = state
            .down
            .iter()
            .filter(|(action, down)| **down && !state.previous_down.get(*action).copied().unwrap_or(false))
            .map(|(action, _)| action.clone())
            .collect();
        let released = state
            .previous_down
            .iter()
            .filter(|(action, down)| **down && !state.down.get(*action).copied().unwrap_or(false))
            .map(|(action, _)| action.clone())
            .collect();
        let sliders = state.pending_ui_sliders.clone();
        let text_inputs = state.pending_ui_text_inputs.clone();
        let host_data = state.pending_host_data.clone();
        Self {
            input: Rc::clone(input),
            down: state.down.clone(),
            previous_pressed: std::mem::replace(&mut state.pressed, pressed),
            previous_released: std::mem::replace(&mut state.released, released),
            previous_ui_sliders: std::mem::replace(&mut state.ui_sliders, sliders),
            previous_ui_text_inputs: std::mem::replace(&mut state.ui_text_inputs, text_inputs),
            previous_host_data: std::mem::replace(&mut state.host_data, host_data),
            committed: false,
        }
    }

    pub(super) fn commit(mut self) {
        let mut input = self.input.borrow_mut();
        input.previous_down = std::mem::take(&mut self.down);
        input.pending_ui_sliders.clear();
        input.pending_ui_text_inputs.clear();
        input.pending_host_data.clear();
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
            input.pressed = std::mem::take(&mut self.previous_pressed);
            input.released = std::mem::take(&mut self.previous_released);
            input.ui_sliders = std::mem::take(&mut self.previous_ui_sliders);
            input.ui_text_inputs = std::mem::take(&mut self.previous_ui_text_inputs);
            input.host_data = std::mem::take(&mut self.previous_host_data);
        }
    }
}

#[derive(Debug, Clone, Default)]
pub(super) struct PointerState {
    pub(super) position: Vec2,
    pub(super) screen_position: Vec2,
    pub(super) down: bool,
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
        if let Some(pointer) = &frame.pointer {
            let mut input = self.cells.input.borrow_mut();
            input.pointer.position = pointer.position;
            input.pointer.screen_position = pointer.screen_position.unwrap_or(pointer.position);
            input.pointer.down = pointer.down;
        } else {
            self.cells.input.borrow_mut().pointer.down = false;
        }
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
        self.begin_data_tick(frame.data_assets.as_deref().or(input.pending_data_assets.as_deref()))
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
        state.borrow_mut().pending_ui_text_inputs.insert("name".into(), edit.clone());
        {
            let _tick = InputTick::begin(&state);
            assert_eq!(state.borrow().ui_text_inputs["name"], edit);
        }
        assert!(state.borrow().ui_text_inputs.is_empty());
        assert_eq!(state.borrow().pending_ui_text_inputs["name"], edit);
        InputTick::begin(&state).commit();
        assert!(state.borrow().pending_ui_text_inputs.is_empty());
        InputTick::begin(&state).commit();
        assert!(state.borrow().ui_text_inputs.is_empty());
    }
}
