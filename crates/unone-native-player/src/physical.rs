//! `physical_input: ordered_physical_v1` on this host: window events as the ordered rows of
//! docs/ordered-physical-input.md, one batch per tick. The Web player's rules
//! (web/shared/ordered-physical-router.mjs); this host has no pointer capture to report.
use std::{collections::{BTreeMap, VecDeque}, time::Instant};

use serde_json::{Value, json};
use winit::{event::{MouseButton, MouseScrollDelta}, keyboard::{KeyCode, KeyLocation, ModifiersState, PhysicalKey}};

use crate::R;

const PROFILE: &str = "ordered_physical_v1";
const MAX_PENDING: usize = 4096;
/// A row is well under 1 KiB, so this many stay below the batch's 256 KiB.
const MAX_BATCH: usize = 256;

/// The window as the rows describe it: physical pixels and the display scale.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct View {
    pub width: u32,
    pub height: u32,
    pub scale: f64,
}
impl View {
    pub(crate) fn of(window: &crate::host::SharedWindow) -> Self {
        let size = window.inner_size();
        Self { width: size.width, height: size.height, scale: window.scale_factor() }
    }
    fn json(self, revision: u64) -> Value {
        json!({"revision":revision,"width":self.width,"height":self.height,"rect_left":0,"rect_top":0,
            "css_width":f64::from(self.width)/self.scale,"css_height":f64::from(self.height)/self.scale,"device_pixel_ratio":self.scale})
    }
    /// Its size in CSS pixels.
    pub(crate) fn css(self) -> [f64; 2] {
        [self.width, self.height].map(|side| f64::from(side.max(1)) / self.scale)
    }
    fn valid(self) -> bool {
        (1..=32768).contains(&self.width) && (1..=32768).contains(&self.height) && self.scale > 0. && self.scale <= 16.
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Source {
    Mouse,
    Touch(u64),
}
impl Source {
    fn kind(self) -> &'static str {
        if self == Self::Mouse { "mouse" } else { "touch" }
    }
}

/// One pointer: its epoch-local ID, held buttons and who owns the gesture.
struct Pointer {
    id: u64,
    buttons: u8,
    owner: Option<&'static str>,
}

/// The W3C button number and its bit in `buttons`.
pub(crate) fn mouse_button(button: MouseButton) -> Option<(i8, u8)> {
    match button {
        MouseButton::Left => Some((0, 1)),
        MouseButton::Middle => Some((1, 4)),
        MouseButton::Right => Some((2, 2)),
        MouseButton::Back => Some((3, 8)),
        MouseButton::Forward => Some((4, 16)),
        MouseButton::Other(_) => None,
    }
}

/// How far a turn of the wheel goes to the right and down, and whether in lines or in CSS pixels. A wheel step counts
/// three lines, as in browsers; both point the other way there.
pub(crate) fn turned(delta: MouseScrollDelta, scale: f64) -> ([f64; 2], &'static str) {
    match delta {
        MouseScrollDelta::LineDelta(x, y) => ([x, y].map(|way| f64::from(way) * -3.), "line"),
        MouseScrollDelta::PixelDelta(p) => ([-p.x / scale, -p.y / scale], "pixel"),
    }
}

/// winit names its key codes as W3C does, but for the Meta keys.
fn key_code(key: PhysicalKey) -> String {
    match key {
        PhysicalKey::Code(KeyCode::SuperLeft) => "MetaLeft".into(),
        PhysicalKey::Code(KeyCode::SuperRight) => "MetaRight".into(),
        PhysicalKey::Code(code) => format!("{code:?}"),
        PhysicalKey::Unidentified(_) => "Unidentified".into(),
    }
}

pub(crate) struct Queue {
    rows: VecDeque<Value>,
    sequence: u64,
    leased: u64,
    started: Instant,
    view: Option<View>,
    revision: u64,
    modifiers: ModifiersState,
    mouse_at: [f64; 2],
    pointers: BTreeMap<Source, Pointer>,
    pointer_serial: u64,
    /// Held keys and who owns each.
    keys: BTreeMap<(String, u8), &'static str>,
    full: bool,
}

impl Queue {
    /// The queue a package's presentation asks for.
    pub(crate) fn declared(presentation: &Value) -> Option<Self> {
        (presentation.get("physical_input")?.as_str() == Some(PROFILE)).then(|| Self {
            rows: VecDeque::new(), sequence: 0, leased: 0, started: Instant::now(), view: None, revision: 0,
            modifiers: ModifiersState::empty(), mouse_at: [0., 0.], pointers: BTreeMap::new(), pointer_serial: 0,
            keys: BTreeMap::new(), full: false,
        })
    }

    fn push(&mut self, kind: &str, route: &str, origin: &str, data: Value) {
        if self.rows.len() >= MAX_PENDING {
            self.full = true;
            return;
        }
        self.sequence += 1;
        let mut row = json!({"sequence":self.sequence,"received_us":self.started.elapsed().as_micros() as u64,
            "origin":origin,"route":route,"kind":kind});
        if let (Some(row), Value::Object(data)) = (row.as_object_mut(), data) {
            row.extend(data);
        }
        self.rows.push_back(row);
    }
    fn control(&mut self, kind: &str, data: Value) {
        self.push(kind, "control", "host_synthetic", data);
    }

    /// The rows of the next tick. Everything handed out counts as taken: a tick that fails ends the run.
    pub(crate) fn lease(&mut self) -> R<unone_engine::PhysicalBatch> {
        if self.full {
            return Err(format!("INPUT_PHYSICAL_QUEUE_FULL: more than {MAX_PENDING} rows wait for a tick"));
        }
        let events: Vec<Value> = self.rows.drain(..self.rows.len().min(MAX_BATCH)).collect();
        let after = self.leased;
        self.leased += events.len() as u64;
        serde_json::from_value(json!({"profile":PROFILE,"epoch":1,"after_sequence":after,"through_sequence":self.leased,"events":events}))
            .map_err(|error| format!("INPUT_PHYSICAL_INVALID: {error}"))
    }

    /// The window is there: at the start and after each return from the background.
    pub(crate) fn activate(&mut self, view: View) {
        if self.sequence == 0 {
            self.reset("load");
        }
        self.viewport(view);
        self.focus(true);
    }
    pub(crate) fn viewport(&mut self, view: View) {
        if view.valid() && self.view != Some(view) {
            self.view = Some(view);
            self.revision += 1;
            let row = json!({"viewport":view.json(self.revision)});
            self.control("viewport", row);
        }
    }
    pub(crate) fn focus(&mut self, focused: bool) {
        self.push("focus", "control", "browser", json!({"focused":focused,"scope":"window"}));
    }
    /// Input held now is over for the game; what its devices still send of it stays the host's.
    pub(crate) fn reset(&mut self, reason: &str) {
        self.control("reset", json!({"scope":"all","reason":reason}));
        for pointer in self.pointers.values_mut() {
            pointer.buttons = 0;
            if pointer.owner != Some("engine_ui") {
                pointer.owner = Some("host_ui");
            }
        }
        for owner in self.keys.values_mut().filter(|owner| **owner != "engine_ui") {
            *owner = "host_ui";
        }
    }

    pub(crate) fn set_modifiers(&mut self, modifiers: ModifiersState) {
        self.modifiers = modifiers;
    }
    fn modifiers(&self) -> Value {
        let m = self.modifiers;
        json!({"shift":m.shift_key(),"control":m.control_key(),"alt":m.alt_key(),"meta":m.super_key()})
    }
    fn point(&self, [x, y]: [f64; 2]) -> Option<Value> {
        let view = self.view?;
        Some(json!({"x":x,"y":y,"inside":x >= 0. && y >= 0. && x < f64::from(view.width) && y < f64::from(view.height),
            "viewport":view.json(self.revision)}))
    }

    fn pointer_row(&mut self, source: Source, phase: &str, button: i8, at: Option<[f64; 2]>) {
        let Some(pointer) = self.pointers.get(&source) else { return };
        let (id, route) = (pointer.id, pointer.owner.unwrap_or("game"));
        let mut row = json!({"pointer_id":id,"pointer_type":source.kind(),"phase":phase,"button":button,"buttons":pointer.buttons,
            "modifiers":self.modifiers()});
        if let Some(at) = at {
            let Some(point) = self.point(at) else { return };
            row["point"] = point;
        }
        self.push("pointer", route, "browser", row);
    }
    fn new_pointer(&mut self, source: Source, owner: Option<&'static str>) {
        self.pointer_serial += 1;
        self.pointers.insert(source, Pointer { id: self.pointer_serial, buttons: 0, owner });
    }
    /// A button went down, or a finger touched (button 0). `engine_ui`: the game's UI took it.
    pub(crate) fn down(&mut self, source: Source, (button, bit): (i8, u8), at: [f64; 2], engine_ui: bool) {
        // Another button of a held mouse is a move, and the gesture keeps its owner.
        let chord = self.pointers.get(&source).is_some_and(|pointer| pointer.buttons != 0) && source == Source::Mouse;
        if !chord {
            self.new_pointer(source, Some(if engine_ui { "engine_ui" } else { "game" }));
        }
        if let Some(pointer) = self.pointers.get_mut(&source) {
            pointer.buttons |= bit;
        }
        self.pointer_row(source, if chord { "move" } else { "down" }, button, Some(at));
    }
    pub(crate) fn moved(&mut self, source: Source, at: [f64; 2]) {
        if !self.pointers.contains_key(&source) {
            // A mouse hovers; a finger whose start was not seen is not the game's.
            self.new_pointer(source, (source != Source::Mouse).then_some("host_ui"));
        }
        self.pointer_row(source, "move", -1, Some(at));
    }
    pub(crate) fn up(&mut self, source: Source, (button, bit): (i8, u8), at: [f64; 2]) {
        if !self.pointers.contains_key(&source) {
            self.new_pointer(source, Some("host_ui"));
        }
        let Some(pointer) = self.pointers.get_mut(&source) else { return };
        pointer.buttons &= !bit;
        let held = pointer.buttons != 0;
        self.pointer_row(source, if held { "move" } else { "up" }, button, Some(at));
        if source != Source::Mouse {
            self.pointers.remove(&source);
        } else if !held && let Some(pointer) = self.pointers.get_mut(&source) {
            pointer.owner = None;
        }
    }
    pub(crate) fn cancel(&mut self, source: Source) {
        self.pointer_row(source, "cancel", -1, None);
        if let Some(pointer) = self.pointers.remove(&source) {
            self.control("reset", json!({"scope":"pointer","pointer_id":pointer.id,"reason":"pointer_cancel"}));
        }
    }

    pub(crate) fn mouse_moved(&mut self, at: [f64; 2]) {
        self.mouse_at = at;
        self.moved(Source::Mouse, at);
    }
    pub(crate) fn mouse_button(&mut self, button: MouseButton, down: bool, engine_ui: bool) {
        let Some(button) = mouse_button(button) else { return };
        if down { self.down(Source::Mouse, button, self.mouse_at, engine_ui) } else { self.up(Source::Mouse, button, self.mouse_at) }
    }
    /// `engine_ui`: the game's UI scrolled with it.
    pub(crate) fn wheel(&mut self, delta: MouseScrollDelta, engine_ui: bool) {
        let (Some(point), Some(view)) = (self.point(self.mouse_at), self.view) else { return };
        let ([x, y], unit) = turned(delta, view.scale);
        let row = json!({"delta_x":x,"delta_y":y,"delta_z":0,"unit":unit,"point":point,"modifiers":self.modifiers()});
        self.push("wheel", if engine_ui { "engine_ui" } else { "game" }, "browser", row);
    }

    /// `engine_ui`: the game's UI scrolled with it.
    pub(crate) fn key(&mut self, event: &winit::event::KeyEvent, engine_ui: bool) {
        let location = match event.location {
            KeyLocation::Standard => 0,
            KeyLocation::Left => 1,
            KeyLocation::Right => 2,
            KeyLocation::Numpad => 3,
        };
        self.key_edge(key_code(event.physical_key), location, event.state.is_pressed(), event.repeat, engine_ui);
    }
    fn key_edge(&mut self, code: String, location: u8, down: bool, repeat: bool, engine_ui: bool) {
        let key = (code, location);
        if down && !repeat {
            self.keys.insert(key.clone(), if engine_ui { "engine_ui" } else { "game" });
        }
        // A release or repeat of a press this run never saw stays the host's.
        let route = if engine_ui { "engine_ui" } else { self.keys.get(&key).copied().unwrap_or("host_ui") };
        if !down {
            self.keys.remove(&key);
        }
        let row = json!({"code":key.0,"location":location,"state":if down { "down" } else { "up" },"repeat":repeat,
            "is_composing":false,"modifiers":self.modifiers()});
        self.push("key", route, "browser", row);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIEW: View = View { width: 1200, height: 600, scale: 3. };
    fn queue() -> Queue {
        let mut queue = Queue::declared(&json!({"physical_input":PROFILE})).unwrap();
        queue.activate(VIEW);
        queue
    }
    /// The batch as the game reads it, after the engine's own check.
    fn rows(queue: &mut Queue) -> Vec<Value> {
        let batch = queue.lease().unwrap();
        batch.validate().unwrap();
        batch.events.iter().map(|event| serde_json::to_value(event).unwrap()).collect()
    }
    fn brief(rows: &[Value]) -> Vec<String> {
        rows.iter().map(|r| [&r["kind"], &r["phase"], &r["state"], &r["reason"], &r["route"]].iter()
            .filter_map(|v| v.as_str()).collect::<Vec<_>>().join(" ")).collect()
    }

    #[test]
    fn only_a_declared_package_has_a_queue() {
        assert!(Queue::declared(&json!({})).is_none());
        assert_eq!(brief(&rows(&mut queue())), ["reset load control", "viewport control", "focus control"]);
    }
    #[test]
    fn two_fingers_keep_their_ids_and_owners() {
        let mut q = queue();
        rows(&mut q);
        let (a, b) = (Source::Touch(u64::MAX), Source::Touch(7));
        q.down(a, (0, 1), [10., 20.], false);
        q.down(b, (0, 1), [30., 40.], true);
        q.moved(a, [11., 21.]);
        q.moved(b, [1300., 41.]);
        q.up(a, (0, 1), [11., 21.]);
        q.cancel(b);
        let rows = rows(&mut q);
        assert_eq!(brief(&rows), ["pointer down game", "pointer down engine_ui", "pointer move game", "pointer move engine_ui",
            "pointer up game", "pointer cancel engine_ui", "reset pointer_cancel control"]);
        assert_eq!(rows.iter().map(|r| r["pointer_id"].as_u64().unwrap()).collect::<Vec<_>>(), [1, 2, 1, 2, 1, 2, 2]);
        assert_eq!((rows[0]["point"]["x"].as_f64(), rows[0]["point"]["inside"].as_bool()), (Some(10.), Some(true)));
        assert_eq!((rows[3]["point"]["inside"].as_bool(), rows[4]["buttons"].as_u64()), (Some(false), Some(0)));
        assert_eq!(rows[0]["point"]["viewport"]["css_width"].as_f64(), Some(400.));
    }
    #[test]
    fn what_scrolls_a_list_is_not_the_games() {
        let mut q = queue();
        q.moved(Source::Mouse, [1., 1.]);
        rows(&mut q);
        q.wheel(MouseScrollDelta::LineDelta(0., 1.), true);
        q.key_edge("PageDown".into(), 0, true, false, true);
        q.key_edge("PageDown".into(), 0, true, true, true);
        q.key_edge("PageDown".into(), 0, false, false, false);
        q.key_edge("PageDown".into(), 0, true, false, false);
        assert_eq!(brief(&rows(&mut q)), ["wheel engine_ui", "key down engine_ui", "key down engine_ui", "key up engine_ui", "key down game"]);
    }

    #[test]
    fn a_reset_ends_what_is_held_without_inventing_releases() {
        let mut q = queue();
        q.down(Source::Touch(1), (0, 1), [1., 1.], false);
        q.key_edge("KeyA".into(), 0, true, false, false);
        rows(&mut q);
        q.focus(false);
        q.reset("blur");
        q.moved(Source::Touch(1), [2., 2.]);
        q.up(Source::Touch(1), (0, 1), [2., 2.]);
        q.key_edge("KeyA".into(), 0, true, true, false);
        q.key_edge("KeyA".into(), 0, false, false, false);
        q.key_edge("KeyA".into(), 0, true, false, false);
        assert_eq!(brief(&rows(&mut q)), ["focus control", "reset blur control", "pointer move host_ui", "pointer up host_ui",
            "key down host_ui", "key up host_ui", "key down game"]);
    }
    #[test]
    fn mouse_chords_are_moves_and_wheels_point_as_in_browsers() {
        let mut q = queue();
        rows(&mut q);
        q.mouse_moved([5., 6.]);
        q.mouse_button(MouseButton::Left, true, false);
        q.mouse_button(MouseButton::Right, true, false);
        q.mouse_button(MouseButton::Left, false, false);
        q.mouse_button(MouseButton::Right, false, false);
        q.wheel(MouseScrollDelta::LineDelta(0., 1.), false);
        let rows = rows(&mut q);
        assert_eq!(brief(&rows), ["pointer move game", "pointer down game", "pointer move game", "pointer move game", "pointer up game", "wheel game"]);
        assert_eq!(rows[..5].iter().map(|r| r["buttons"].as_u64().unwrap()).collect::<Vec<_>>(), [0, 1, 3, 2, 0]);
        assert_eq!((rows[5]["delta_y"].as_f64(), rows[5]["unit"].as_str()), (Some(-3.), Some("line")));
        assert_eq!(key_code(PhysicalKey::Code(KeyCode::Digit1)), "Digit1");
        assert_eq!(key_code(PhysicalKey::Code(KeyCode::SuperLeft)), "MetaLeft");
    }
    #[test]
    fn a_game_reads_the_rows_across_ticks_and_a_flood_is_an_error() {
        let source = "local n,downs=0,0\nreturn {start=function(api) end,update=function(api,dt) local b=api.input.getPhysicalBatch()\n\
            if b then for _,e in b.events do n+=1;if e.kind=='pointer' and e.phase=='down' then downs+=1 end end end\n\
            api.observation.set('n',n);api.observation.set('downs',downs) end}";
        let mut runtime = unone_engine::EngineRuntime::load_source("physical", "main.luau", source, None).unwrap();
        let mut q = queue();
        for id in 0..300 {
            q.down(Source::Touch(id), (0, 1), [1., 2.], false);
        }
        for _ in 0..3 {
            let input = unone_engine::InputFrame { physical: Some(q.lease().unwrap()), ..Default::default() };
            runtime.tick_with_input(&input).unwrap();
        }
        let seen = serde_json::to_value(runtime.observe()).unwrap();
        assert_eq!((seen["observations"]["n"].as_f64(), seen["observations"]["downs"].as_f64()), (Some(303.), Some(300.)));
        for _ in 0..=MAX_PENDING {
            q.focus(true);
        }
        assert!(q.lease().unwrap_err().contains("QUEUE_FULL"));
    }
}
