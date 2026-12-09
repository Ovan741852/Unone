//! `api.input` (this tick's actions, pointer, gamepads, UI edits and host
//! data, plus the gestures package) and `api.random`.
use super::namespace::{Args, Namespace, Package, Ungated, Xy};
#[cfg(feature = "random")]
use super::namespace::Whole;
use super::value::{Json, ObservationJson};
use super::{Lua, Value};
use crate::project::GamepadInput;
use crate::world::Vec2;
use mlua::IntoLua;

/// Radial stick deadzone for api.input.getGamepad (docs/input-gamepad.md).
const GAMEPAD_DEADZONE: f64 = 0.15;

pub(super) fn input(ns: &Namespace<'_, Ungated>) -> mlua::Result<()> {
    ns.package("gestures", Package {
        id: "@unone/gestures",
        chunk: "@packages/unone-gestures",
        source: crate::runtime_packages::gestures_source(),
        manifest: crate::runtime_packages::gestures_info(),
    })?;
    interactions(ns)?;
    actions(ns)?;
    gamepads(ns)?;
    ns.read("getPointerPosition", |sim, (): ()| Ok(Xy(sim.input().pointer.position)))?;
    ns.read("getScreenPointerPosition", |sim, (): ()| Ok(Xy(sim.input().pointer.screen_position)))?;
    ns.read("isPointerDown", |sim, (): ()| Ok(sim.input().pointer.down))
}

/// Physical input, UI edits and host data: JSON of this tick, nil otherwise.
fn interactions(ns: &Namespace<'_, Ungated>) -> mlua::Result<()> {
    ns.read("getPhysicalBatch", |sim, (): ()| {
        let input = sim.input();
        // Physical v1 validates metadata as safe binary64 integers, including
        // monotonic microseconds past i32::MAX. Keep saves on their own boundary.
        // A game in design pixels (display.pixels) gets its points and viewports in them.
        let Some(batch) = &input.physical.active else { return Ok(None) };
        let mut value = serde_json::to_value(batch).map_err(mlua::Error::external)?;
        if let Some(design) = sim.world().projected_design {
            crate::projected::design_physical_batch(&mut value, design);
        }
        Ok(Some(ObservationJson(value)))
    })?;
    ns.read("getTextInputInteraction", |sim, id: String| match sim.input().ui_text_inputs.get(&id) {
        Some(event) => Ok(Some(ObservationJson(serde_json::to_value(event).map_err(mlua::Error::external)?))),
        None => Ok(None),
    })?;
    // Host data (docs/host-data.md): the JSON value a custom renderer sent on this channel, as a
    // table, in the tick that consumed it; nil on other ticks. Numbers keep binary64 like observations.
    ns.read("getHostData", |sim, channel: String| {
        Ok(sim.input().host_data.get(&channel).map(|value| ObservationJson((**value).clone())))
    })?;
    ns.read("getSliderInteraction", |sim, id: String| match sim.input().ui_sliders.get(&id) {
        Some(event) => Ok(Some(Json(serde_json::to_value(event).map_err(mlua::Error::external)?))),
        None => Ok(None),
    })
}

/// Action state. Each read of a named action is noted (dev-tools), so check
/// can report names nothing presses.
fn actions(ns: &Namespace<'_, Ungated>) -> mlua::Result<()> {
    ns.read("isDown", |sim, action: String| {
        let input = sim.input();
        #[cfg(feature = "dev-tools")]
        input.note_action_read(&action);
        Ok(input.down.get(&action).copied().unwrap_or(false))
    })?;
    ns.read("wasPressed", |sim, action: String| {
        let input = sim.input();
        #[cfg(feature = "dev-tools")]
        input.note_action_read(&action);
        Ok(input.pressed.contains(&action))
    })?;
    ns.read("hasPressedActions", |sim, NoArguments| Ok(!sim.input().pressed.is_empty()))?;
    ns.read("wasReleased", |sim, action: String| {
        let input = sim.input();
        #[cfg(feature = "dev-tools")]
        input.note_action_read(&action);
        Ok(input.released.contains(&action))
    })
}

/// What `hasPressedActions` takes: nothing. Unlike `()`, which ignores what
/// it is given, any argument is an error.
struct NoArguments;

impl Args for NoArguments {
    type Raw = mlua::MultiValue;
    fn decode(arguments: mlua::MultiValue) -> mlua::Result<Self> {
        if !arguments.is_empty() {
            return Err(mlua::Error::RuntimeError(
                "INPUT_ARGUMENTS_INVALID: input.hasPressedActions takes no arguments or options".into(),
            ));
        }
        Ok(NoArguments)
    }
}

// Gamepads (docs/input-gamepad.md): a radial deadzone keeps resting sticks
// at zero and rescales the rest to reach 1. Triggers are unchanged.
fn gamepads(ns: &Namespace<'_, Ungated>) -> mlua::Result<()> {
    ns.read("getGamepad", |sim, slot: Option<u8>| {
        let input = sim.input();
        let pad = match slot {
            Some(slot) if !(1..=crate::project::GAMEPAD_SLOTS).contains(&slot) => {
                return Err(mlua::Error::RuntimeError(format!("INPUT_GAMEPAD_SLOT_INVALID: slot must be 1 to {}, got {slot}", crate::project::GAMEPAD_SLOTS)));
            }
            Some(slot) => input.gamepads.iter().find(|pad| pad.slot == slot),
            None => input.gamepads.iter().min_by_key(|pad| pad.slot),
        };
        Ok(pad.cloned().map(Gamepad))
    })?;
    ns.read("getGamepads", |sim, (): ()| {
        let mut pads: Vec<Gamepad> = sim.input().gamepads.iter().cloned().map(Gamepad).collect();
        pads.sort_by_key(|pad| pad.0.slot);
        Ok(Gamepads(pads))
    })
}

/// One gamepad as Luau sees it: slot, sticks after the deadzone, triggers.
struct Gamepad(GamepadInput);

impl IntoLua for Gamepad {
    fn into_lua(self, lua: &Lua) -> mlua::Result<Value> {
        let pad = self.0;
        let table = lua.create_table()?;
        table.set("slot", pad.slot)?;
        table.set("leftStick", stick(pad.left_x, pad.left_y).into_lua(lua)?)?;
        table.set("rightStick", stick(pad.right_x, pad.right_y).into_lua(lua)?)?;
        table.set("leftTrigger", pad.left_trigger)?;
        table.set("rightTrigger", pad.right_trigger)?;
        Ok(Value::Table(table))
    }
}

fn stick(x: f64, y: f64) -> Xy {
    let length = (x * x + y * y).sqrt();
    let scale = if length <= GAMEPAD_DEADZONE { 0. } else { ((length - GAMEPAD_DEADZONE) / (1. - GAMEPAD_DEADZONE)).min(1.) / length };
    Xy(Vec2 { x: x * scale, y: y * scale })
}

/// Every connected gamepad, by slot.
struct Gamepads(Vec<Gamepad>);

impl IntoLua for Gamepads {
    fn into_lua(self, lua: &Lua) -> mlua::Result<Value> {
        let list = lua.create_table()?;
        for pad in self.0 {
            list.push(pad.into_lua(lua)?)?;
        }
        Ok(Value::Table(list))
    }
}

#[cfg(feature = "random")]
pub(super) fn random(ns: &Namespace<'_, Whole>) -> mlua::Result<()> {
    ns.change("nextFloat", |sim, (): ()| Ok(sim.random_mut().next_float()))?;
    ns.change("nextInt", |sim, (min, max): (i64, i64)| {
        sim.random_mut().next_int(min, max).map_err(mlua::Error::RuntimeError)
    })
}
