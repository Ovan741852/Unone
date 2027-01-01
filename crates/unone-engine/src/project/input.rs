//! One tick of host input: keys, pointer, gamepads, UI interactions and
//! host data, and the checks every host path runs before it is applied.
use super::*;

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct InputFrame {
    /// Omit for live host timing. An explicit list (including an empty list)
    /// fixes the on-demand data completions observed on this tick.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "crate::physical_input::present")]
    pub data_assets: Option<Vec<crate::DataAssetReceipt>>,
    #[cfg_attr(feature = "dev-tools", schemars(with = "crate::PhysicalBatch"))]
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "crate::physical_input::present")]
    pub physical: Option<crate::PhysicalBatch>,
    #[serde(default)]
    pub actions: BTreeMap<String, bool>,
    #[serde(default)]
    pub pointer: Option<PointerInput>,
    /// Host-projected semantic slider events, consumed once per successful tick.
    /// Values/ranges remain in the official Luau control, not platform adapters.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub ui_sliders: BTreeMap<String, SliderInteraction>,
    /// Host-owned UTF-8 editing snapshots, one event per ID per successful tick.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub ui_text_inputs: BTreeMap<String, TextInputInteraction>,
    /// Data a trusted custom renderer hands the game script (docs/host-data.md): one JSON text per
    /// channel, read with api.input.getHostData in the successful tick that consumes it. A later
    /// frame before that tick replaces a channel's value: it is the latest state, not a queue.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub host_data: BTreeMap<String, String>,
    /// Recorded presentation feedback, accepted only with a successful tick.
    #[serde(default, skip_serializing_if = "crate::PresentationResourceInput::is_empty")]
    pub presentation_resources: crate::PresentationResourceInput,
    /// Sticks and triggers of each connected gamepad (docs/input-gamepad.md).
    /// Buttons arrive as actions: Gamepad_A for any pad, Gamepad1_A for slot 1.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gamepads: Vec<GamepadInput>,
    /// The player put the game away, or looks at it again, since the last tick (docs/put-away.md).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visibility: Option<Visibility>,
}

/// What `Game.onHide` and `Game.onShow` hear. Consumed once by a successful tick, like host data.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Visibility {
    /// The game is put away: the tab or the app is no longer in front.
    Hide,
    /// The player is back, after `away` real seconds.
    Show { away: f64 },
}

impl Visibility {
    fn validate(self) -> Result<(), Box<crate::Diagnostic>> {
        match self {
            Self::Show { away } if !away.is_finite() || away < 0.0 => Err(Box::new(crate::Diagnostic::error(
                "INPUT_FRAME_INVALID",
                "Invalid time away",
                "visibility.show.away is how many real seconds the player was gone: a finite number, 0 or more",
            ))),
            _ => Ok(()),
        }
    }
}

/// Gamepad buttons in the W3C standard order; each becomes the actions
/// `Gamepad_<name>` (any pad) and `Gamepad<slot>_<name>`.
pub const GAMEPAD_BUTTONS: [&str; 17] =
    ["A", "B", "X", "Y", "LB", "RB", "LT", "RT", "Back", "Start", "LS", "RS", "Up", "Down", "Left", "Right", "Home"];
pub const GAMEPAD_SLOTS: u8 = 4;

/// Host data limits (docs/host-data.md): channels per frame and JSON bytes per channel.
pub const HOST_DATA_MAX_CHANNELS: usize = 16;
pub const HOST_DATA_MAX_BYTES: usize = 262_144;
/// A channel name: 1-128 bytes, not blank, no control characters.
pub fn valid_host_data_channel(channel: &str) -> bool {
    !channel.trim().is_empty() && channel.len() <= 128 && !channel.chars().any(char::is_control)
}

/// One connected gamepad on this tick. Sticks are in [-1, 1] with y positive
/// up; triggers in [0, 1]. Values are raw: api.input applies the deadzone.
#[derive(Debug, Clone, PartialEq, Default, Deserialize, Serialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct GamepadInput {
    /// 1 to 4, the N in Gamepad<N>_A.
    pub slot: u8,
    #[serde(default)]
    pub left_x: f64,
    #[serde(default)]
    pub left_y: f64,
    #[serde(default)]
    pub right_x: f64,
    #[serde(default)]
    pub right_y: f64,
    #[serde(default)]
    pub left_trigger: f64,
    #[serde(default)]
    pub right_trigger: f64,
}

impl GamepadInput {
    pub fn validate(pads: &[GamepadInput]) -> Result<(), String> {
        let mut seen = std::collections::BTreeSet::new();
        for pad in pads {
            if !(1..=GAMEPAD_SLOTS).contains(&pad.slot) || !seen.insert(pad.slot) {
                return Err(format!("gamepad slot {} must be 1 to {GAMEPAD_SLOTS} and appear once", pad.slot));
            }
            let sticks = [pad.left_x, pad.left_y, pad.right_x, pad.right_y];
            let triggers = [pad.left_trigger, pad.right_trigger];
            if !sticks.iter().all(|v| v.is_finite() && (-1.0..=1.0).contains(v))
                || !triggers.iter().all(|v| v.is_finite() && (0.0..=1.0).contains(v))
            {
                return Err(format!("gamepad slot {}: sticks must be in [-1, 1] and triggers in [0, 1]", pad.slot));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum SliderPhase {
    Start,
    Drag,
    End,
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SliderInteraction {
    pub phase: SliderPhase,
    pub ratio: f64,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum TextInputPhase {
    Change,
    Submit,
    Cancel,
    Focus,
    Blur,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct TextInputInteraction {
    pub phase: TextInputPhase,
    pub text: String,
    pub composing: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct PointerInput {
    pub position: Vec2,
    #[serde(default)]
    pub down: bool,
    /// Host-normalized logical UI coordinates. When omitted, world position
    /// is used as a compatibility-free default for headless callers.
    #[serde(default)]
    pub screen_position: Option<Vec2>,
}

impl InputFrame {
    /// Validate before mutating input or ticking, across every host path.
    pub fn validate(&self) -> Result<(), Box<crate::Diagnostic>> {
        if let Some(rows) = &self.data_assets {
            crate::DataAssetReceipt::validate(rows)
                .map_err(|e| Box::new(crate::Diagnostic::error("INPUT_DATA_ASSETS_INVALID", "Invalid on-demand data receipt", e)))?;
        }
        self.presentation_resources
            .validate()
            .map_err(|e| Box::new(crate::Diagnostic::error("INPUT_PRESENTATION_INVALID", "Invalid presentation resource feedback", e)))?;
        if let Some(b) = &self.physical {
            b.validate().map_err(|e| Box::new(crate::Diagnostic::error("INPUT_PHYSICAL_INVALID", "Invalid physical batch", e)))?;
        }
        if self.ui_sliders.len() > 256
            || self.ui_sliders.iter().any(|(id, event)| {
                id.trim().is_empty() || id.len() > 1024 || !event.ratio.is_finite() || !(0.0..=1.0).contains(&event.ratio)
            })
        {
            return Err(Box::new(crate::Diagnostic::error(
                "INPUT_FRAME_INVALID",
                "Invalid semantic slider input",
                "ui_sliders accepts at most 256 stable nonblank IDs (up to 1024 bytes), each with a phase and finite ratio in 0..1",
            )));
        }
        if self.ui_text_inputs.len() > 64
            || self.ui_text_inputs.iter().any(|(id, event)| {
                id.trim().is_empty()
                    || id.len() > 1024
                    || event.text.len() > 65536
                    || event.text.contains(['\n', '\r'])
                    || event.composing && matches!(event.phase, TextInputPhase::Submit)
            })
        {
            return Err(Box::new(crate::Diagnostic::error(
                "INPUT_FRAME_INVALID",
                "Invalid semantic text input",
                "ui_text_inputs accepts at most 64 stable IDs, single-line UTF-8 text <=65536 bytes, no submit during composition",
            )));
        }
        if self.host_data.len() > HOST_DATA_MAX_CHANNELS
            || self.host_data.iter().any(|(channel, text)| !valid_host_data_channel(channel) || text.len() > HOST_DATA_MAX_BYTES)
        {
            return Err(Box::new(crate::Diagnostic::error(
                "INPUT_FRAME_INVALID",
                "Invalid host data",
                "host_data accepts at most 16 channels (1-128 bytes, no control characters), each one JSON text of at most 262144 bytes",
            )));
        }
        self.visibility.map_or(Ok(()), Visibility::validate)?;
        GamepadInput::validate(&self.gamepads)
            .map_err(|e| Box::new(crate::Diagnostic::error("INPUT_GAMEPAD_INVALID", "Invalid gamepad input", e)))?;
        if self.actions.keys().any(|action| action.trim().is_empty()) {
            return Err(Box::new(crate::Diagnostic::error("INPUT_FRAME_INVALID", "Invalid action name", "Action names must not be blank")));
        }
        if let Some(pointer) = &self.pointer {
            crate::values::validate_vec2(pointer.position, "Pointer position")?;
            if let Some(screen) = pointer.screen_position {
                crate::values::validate_vec2(screen, "Pointer screen position")?;
            }
        }
        Ok(())
    }
}
