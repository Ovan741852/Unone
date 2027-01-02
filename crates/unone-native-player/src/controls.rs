//! What the player does: their devices, the game's UI and the app around it,
//! gathered from window events into one input frame a tick. A replay brings
//! its own frames and has no use for this.
use std::{collections::{BTreeMap, VecDeque}, time::Instant};

use unone_engine::{EscapeBehavior, InputFrame, PointerInput, UiTree, Vec2, WorldSnapshot};
use winit::{event::{KeyEvent, MouseButton, MouseScrollDelta, Touch, TouchPhase, WindowEvent}, keyboard::PhysicalKey};

use crate::{
    R, away::Away, gamepad,
    keyboard::{self, key_action},
    mouse, physical, render::Renderer, ui,
};

/// CSS pixels in a line of the wheel, as on the Web.
const LINE: f64 = 24.;
/// The mouse among the pointers; fingers count from 1.
const MOUSE: u64 = 0;

/// What the player sees while they act: the last frame the game published,
/// and the window it is in (none in a headless run).
#[derive(Clone, Copy)]
pub(crate) struct Sight<'a> {
    pub snapshot: &'a WorldSnapshot,
    pub window: Option<physical::View>,
}

impl Sight<'_> {
    fn view(&self) -> physical::View {
        self.window.expect("pointers move in a window")
    }

    fn ui(&self) -> Option<&UiTree> {
        self.snapshot.ui.as_deref()
    }

    /// Window pixels as percent of the stage, y up.
    fn percent(&self, [x, y]: [f64; 2]) -> [f64; 2] {
        let view = self.view();
        [x / view.width.max(1) as f64 * 100., 100. - y / view.height.max(1) as f64 * 100.]
    }

    // Same Camera2D mapping as the Web host; gameplay owns any 3D raycast policy.
    fn aim(&self, [x, y]: [f64; 2], down: bool) -> PointerInput {
        let (camera, view) = (&self.snapshot.camera, self.view());
        let height = camera.visible_height();
        PointerInput {
            position: Vec2 {
                x: camera.position.x + (x - 50.) / 100. * height * view.width as f64 / view.height.max(1) as f64,
                y: camera.position.y + (y - 50.) / 100. * height,
            },
            down,
            screen_position: Some(Vec2 { x, y }),
        }
    }
}

pub(crate) struct Controls {
    /// What the next frame holds down before any device is asked: UI actions and the world pointer.
    held: InputFrame,
    host_data: BTreeMap<String, String>,
    away: Away,
    #[cfg(embedded)]
    host_pads: gamepad::EmbeddedPads,
    /// Whether this machine's controllers play too.
    reads_pads: bool,
    /// Live controllers, created on the first interactive tick.
    pads: Option<gamepad::Gamepads>,
    keyboard: keyboard::ActionQueue,
    mouse_right: mouse::ScreenButtonQueue,
    mouse_middle: mouse::ScreenButtonQueue,
    /// The pointer that presses the world, and its presses and releases not yet in a frame.
    world_owner: Option<u64>,
    world_edges: VecDeque<PointerInput>,
    /// Ordered input rows, when the package declares physical_input.
    physical: Option<physical::Queue>,
    ui: ui::PointerRouter,
    /// The mouse, in percent of the stage.
    cursor: [f64; 2],
    /// The mouse in pixels while it is over the window in use; None once a finger plays.
    mouse: Option<[f64; 2]>,
}

impl Controls {
    pub(crate) fn new(physical: Option<physical::Queue>, reads_pads: bool) -> Self {
        Self {
            held: Default::default(),
            host_data: Default::default(),
            away: Default::default(),
            #[cfg(embedded)]
            host_pads: Default::default(),
            reads_pads,
            pads: None,
            keyboard: Default::default(),
            mouse_right: Default::default(),
            mouse_middle: Default::default(),
            world_owner: None,
            world_edges: Default::default(),
            physical,
            ui: Default::default(),
            cursor: [0., 0.],
            mouse: None,
        }
    }

    /// The input of the next tick.
    pub(crate) fn frame(&mut self, sight: Sight) -> R<InputFrame> {
        self.ui.reconcile(sight.ui());
        if let Some(error) = self.ui.take_error() {
            return Err(error);
        }
        if let Some((action, down)) = self.ui.next_edge() {
            self.held.actions.insert(action, down);
        }
        let mut input = self.held.clone();
        input.host_data = std::mem::take(&mut self.host_data);
        input.visibility = self.away.take();
        #[cfg(embedded)]
        self.host_pads.apply(&mut input);
        // Independent held sources with the same action name combine by OR.
        for action in self.keyboard.tick_actions() {
            input.actions.insert(action.into(), true);
        }
        input.ui_sliders = self.ui.drain_sliders();
        let world_edge = self.world_edges.pop_front();
        let (right, middle, secondary_at) = mouse::tick_secondary(world_edge.is_some(), &mut self.mouse_right, &mut self.mouse_middle);
        for (action, down) in [("MouseRight", right), ("MouseMiddle", middle)] {
            if down {
                input.actions.insert(action.into(), true);
            }
        }
        if self.reads_pads {
            let pads = self.pads.get_or_insert_with(gamepad::Gamepads::new).poll();
            gamepad::apply(&pads, &mut input);
        }
        if let Some(pointer) = world_edge {
            input.pointer = Some(pointer);
        } else if let Some(at) = secondary_at {
            // Secondary buttons expose coordinates without changing the
            // primary (left mouse/touch) pointer's down/pressed semantics.
            let down = input.pointer.as_ref().is_some_and(|pointer| pointer.down);
            input.pointer = Some(sight.aim(at, down));
        }
        input.physical = self.physical.as_mut().map(physical::Queue::lease).transpose()?;
        Ok(input)
    }

    /// The mouse in pixels while it is over the window; None once a finger plays.
    pub(crate) fn mouse(&self) -> Option<[f64; 2]> {
        self.mouse
    }

    /// Tells the renderer what the player does to the picture: how far the lists are scrolled, and where a pointer of the
    /// game's own is drawn.
    pub(crate) fn show(&self, renderer: &mut Renderer) {
        renderer.follow_player(self.mouse(), self.ui.offsets());
    }

    /// Lets go of everything held.
    fn release_all(&mut self) {
        self.mouse = None;
        self.ui.reset();
        self.keyboard.reset();
        self.mouse_right.reset();
        self.mouse_middle.reset();
        self.held = Default::default();
        self.world_edges.clear();
        self.world_owner = None;
    }
}

/// What the player scrolls. The game is not asked: a list moves between its ticks too, and while it stands still.
impl Controls {
    /// A frame comes: a list that was let go glides on.
    pub(crate) fn scroll(&mut self, sight: Sight, now: Instant) {
        let Some(view) = sight.window else { return };
        let mouse = self.mouse.map(|at| sight.percent(at));
        self.ui.scroll(sight.ui(), view.css(), mouse, now);
    }

    /// The rows that long lists need and the page lacks. Each is named once.
    pub(crate) fn lacking_rows(&mut self) -> Vec<ui::Rows> {
        self.ui.lacking_rows()
    }

    fn wheel(&mut self, delta: MouseScrollDelta, sight: Sight) {
        let Some(view) = sight.window else { return };
        let (way, unit) = physical::turned(delta, view.scale);
        let line = if unit == "line" { LINE } else { 1. };
        let stage = view.css();
        let scrolls = self.ui.wheel(self.cursor, [0, 1].map(|axis| way[axis] * line / stage[axis] * 100.));
        if let Some(rows) = self.rows(sight) {
            rows.wheel(delta, scrolls);
        }
    }
}

/// What the app around the player hands to the game.
impl Controls {
    /// Data for `channel` in the next tick, in place of what waits there.
    #[cfg(any(embedded, test))]
    pub(crate) fn set_host_data(&mut self, channel: &str, value: &str) -> bool {
        use unone_engine::{HOST_DATA_MAX_BYTES, HOST_DATA_MAX_CHANNELS, valid_host_data_channel};
        let fits = self.host_data.contains_key(channel) || self.host_data.len() < HOST_DATA_MAX_CHANNELS;
        let valid = valid_host_data_channel(channel)
            && value.len() <= HOST_DATA_MAX_BYTES
            && fits
            && serde_json::from_str::<serde_json::Value>(value).is_ok();
        if valid {
            self.host_data.insert(channel.to_owned(), value.to_owned());
        }
        valid
    }

    #[cfg(embedded)]
    pub(crate) fn set_host_pad(&mut self, slot: u8, connected: bool, state: gamepad::XInputGamepad) {
        self.host_pads.update(slot, connected, state);
    }
}

/// What happens to the window.
impl Controls {
    /// The window is there: at the start and after each return from the background.
    pub(crate) fn shown(&mut self, view: physical::View) {
        self.away.back();
        if let Some(rows) = &mut self.physical {
            rows.activate(view);
        }
    }

    /// The window goes away with the app.
    pub(crate) fn hidden(&mut self, sight: Sight) {
        self.release_all();
        if let Some(rows) = self.rows(sight) {
            rows.focus(false);
            rows.reset("hidden");
        }
    }

    /// The player put the game away, which the next tick tells it.
    pub(crate) fn put_away(&mut self) {
        self.away.leave();
    }

    /// A window event; what is not input is left alone.
    pub(crate) fn event(&mut self, event: WindowEvent, sight: Sight) {
        match event {
            WindowEvent::KeyboardInput { event, .. } => self.key(&event, sight),
            WindowEvent::CursorMoved { position, .. } => self.cursor_moved([position.x, position.y], sight),
            WindowEvent::CursorLeft { .. } => self.mouse = None,
            WindowEvent::MouseInput { button, state, .. } => self.mouse_button(button, state.is_pressed(), sight),
            WindowEvent::MouseWheel { delta, .. } => self.wheel(delta, sight),
            WindowEvent::ModifiersChanged(now) => {
                if let Some(rows) = self.rows(sight) {
                    rows.set_modifiers(now.state());
                }
            }
            WindowEvent::Touch(touch) => {
                self.mouse = None;
                self.touch(touch, sight);
            }
            WindowEvent::Focused(focused) => self.focused(focused, sight),
            _ => {}
        }
    }

    fn focused(&mut self, focused: bool, sight: Sight) {
        if !focused {
            self.release_all();
        }
        if let Some(rows) = self.rows(sight) {
            rows.focus(focused);
            if !focused {
                rows.reset("blur");
            }
        }
    }

    /// The declared input rows with the window as it is now; None without a declaration or a window.
    fn rows(&mut self, sight: Sight) -> Option<&mut physical::Queue> {
        let view = sight.window?;
        let rows = self.physical.as_mut()?;
        rows.viewport(view);
        Some(rows)
    }

    fn key(&mut self, event: &KeyEvent, sight: Sight) {
        let pressed = event.state.is_pressed();
        let scrolls = pressed && matches!(event.physical_key, PhysicalKey::Code(key) if self.ui.key(key));
        if let Some(rows) = self.rows(sight) {
            rows.key(event, scrolls);
        }
        if scrolls {
            return;
        }
        if let Some(action) = key_action(event.physical_key) {
            // Always accept a release, including an Escape held while
            // the game switches back to the legacy quit policy.
            let escape_acts = sight.snapshot.application.escape_behavior == EscapeBehavior::Action;
            if action != "Escape" || escape_acts || !pressed {
                self.keyboard.event(action, pressed);
            }
        }
    }
}

/// The mouse and fingers: the UI's when they hit a control, else the world's.
impl Controls {
    fn cursor_moved(&mut self, at: [f64; 2], sight: Sight) {
        if let Some(rows) = self.rows(sight) {
            rows.mouse_moved(at);
        }
        self.mouse = Some(at);
        self.cursor = sight.percent(at);
        self.drag(MOUSE, self.cursor, true, sight);
    }

    fn mouse_button(&mut self, button: MouseButton, pressed: bool, sight: Sight) {
        let mut captured = false;
        match button {
            MouseButton::Left if pressed => captured = self.press(MOUSE, self.cursor, sight),
            MouseButton::Left => self.release(MOUSE, self.cursor, false, sight),
            // Do not send secondary clicks through the primary UI router.
            MouseButton::Right => self.mouse_right.event(pressed, self.cursor),
            MouseButton::Middle => self.mouse_middle.event(pressed, self.cursor),
            _ => {}
        }
        if let Some(rows) = self.rows(sight) {
            rows.mouse_button(button, pressed, captured);
        }
    }

    fn touch(&mut self, touch: Touch, sight: Sight) {
        let id = touch.id.wrapping_add(1);
        let (finger, pixels) = (physical::Source::Touch(touch.id), [touch.location.x, touch.location.y]);
        let at = sight.percent(pixels);
        let mut captured = false;
        match touch.phase {
            TouchPhase::Started => captured = self.press(id, at, sight),
            TouchPhase::Moved => self.drag(id, at, false, sight),
            TouchPhase::Ended => self.release(id, at, false, sight),
            TouchPhase::Cancelled => self.release(id, at, true, sight),
        }
        let Some(rows) = self.rows(sight) else { return };
        match touch.phase {
            TouchPhase::Started => rows.down(finger, (0, 1), pixels, captured),
            TouchPhase::Moved => rows.moved(finger, pixels),
            TouchPhase::Ended => rows.up(finger, (0, 1), pixels),
            TouchPhase::Cancelled => rows.cancel(finger),
        }
    }

    /// Whether the UI took the press. The world gets it too where the UI shares it.
    fn press(&mut self, id: u64, at: [f64; 2], sight: Sight) -> bool {
        let captured = self.ui.down(sight.ui(), id, at[0], at[1]);
        if (!captured || self.ui.shares(id)) && self.world_owner.is_none() {
            self.world_owner = Some(id);
            self.point_world(sight.aim(at, true), true);
        }
        captured
    }

    fn release(&mut self, id: u64, at: [f64; 2], cancelled: bool, sight: Sight) {
        let shared = self.ui.shares(id);
        let captured = if cancelled { self.ui.cancel(id) } else { self.ui.up_at(sight.ui(), id, at[0], at[1]) };
        if (!captured || shared) && self.world_owner == Some(id) {
            self.world_owner = None;
            self.point_world(sight.aim(at, false), true);
        }
    }

    /// `hovers`: this pointer aims at the world without pressing it too.
    fn drag(&mut self, id: u64, at: [f64; 2], hovers: bool, sight: Sight) {
        let captured = self.ui.move_pointer(id, at[0], at[1]);
        let presses = self.world_owner == Some(id);
        if (!captured || self.ui.shares(id)) && (presses || (hovers && self.world_owner.is_none())) {
            self.point_world(sight.aim(at, presses), false);
        }
    }

    /// An `edge`, a press or a release, gets a tick of its own.
    fn point_world(&mut self, pointer: PointerInput, edge: bool) {
        self.held.pointer = Some(pointer.clone());
        if edge {
            self.world_edges.push_back(pointer);
        }
    }
}
