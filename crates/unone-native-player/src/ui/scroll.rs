//! What the player scrolls: how far each scroll view of the page is, the finger or mouse that drags one, and a list that
//! glides on after it was let go. The rules and numbers are the Web's (`createUiScrollHost` in web/shared/ui-scroll.mjs,
//! docs/ui-scroll.md); this host has no bar beside a view and no focus on single rows. It knows nothing of the game's
//! ticks: what it moves is only how the page is shown.
use std::{collections::BTreeMap, time::{Duration, Instant}};

use unone_engine::{UiRect, UiScroll, UiTree};
use winit::keyboard::KeyCode;

use super::page::{Offsets, Page, View, inside};

/// A press that moves no further than this, in CSS pixels, is a tap.
const TAP: f64 = 8.;
/// Hundredths of the stage in a second: the fastest a list is let go, and what counts as standing still.
const FASTEST: f64 = 300.;
const STILL: f64 = 0.5;
/// A finger that rested for longer before it was lifted lets go of a list that stands.
const RESTED: Duration = Duration::from_millis(100);
/// After a frame that took longer nothing glides on.
const STALLED: Duration = Duration::from_millis(250);
/// Touches can arrive in pairs. Two that are closer together say nothing about how fast a finger is.
const PAIR: Duration = Duration::from_millis(4);

/// Rows that a long list (`virtualList`, `virtualGrid`) lacks: the first and the last item, counted from one.
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Rows {
    view: String,
    revision: u32,
    first: usize,
    last: usize,
}

impl Rows {
    /// What `EngineRuntime::ui_request` takes.
    pub(crate) fn request(&self) -> serde_json::Value {
        serde_json::json!({"id": self.view, "revision": self.revision, "first": self.first, "last": self.last})
    }
}

/// What a scroll view was when the page was last looked at.
#[derive(Clone, PartialEq)]
struct Seen {
    id: String,
    shape: Shape,
    wheel: UiRect,
    enabled: bool,
    /// Which rows of a long list it needs, and whether the page lacks some of them.
    rows: Option<(Rows, bool)>,
}

/// What a list glides in. It stops when any of it changes.
#[derive(Clone, PartialEq)]
struct Shape {
    rect: UiRect,
    cut: UiRect,
    most: [f64; 2],
    horizontal: bool,
    inertia: bool,
    deceleration: f64,
    reset_key: String,
    revision: Option<u32>,
}

impl Seen {
    fn new(view: &View) -> Self {
        let UiScroll { axis, inertia, deceleration, reset_key, virtual_items: list, .. } = view.scroll;
        let revision = list.as_ref().map(|list| list.revision);
        let rows = list.as_ref().zip(view.window()).map(|(list, [first, last])| {
            (Rows { view: view.id.to_owned(), revision: list.revision, first, last }, list.first > first || list.last < last)
        });
        let shape = Shape {
            rect: view.rect, cut: view.cut, most: view.most, horizontal: axis == "horizontal", inertia: *inertia, deceleration: *deceleration,
            reset_key: reset_key.clone(), revision,
        };
        Self { id: view.id.to_owned(), shape, wheel: view.wheel_rect(), enabled: view.enabled, rows }
    }
}

/// What stays of a scroll view from one page to the next, besides how far it is scrolled.
#[derive(Default)]
struct Kept {
    reset_key: Option<String>,
    items: Option<Items>,
    /// The rows last asked for: what the game refused is not asked for again.
    asked: Option<Rows>,
}

/// The items a long list had, to stay at the same one when others are put in before it.
struct Items {
    keys: Vec<String>,
    revision: u32,
    pitch: f64,
    columns: usize,
}

/// A button as it was pressed.
#[derive(Clone, PartialEq)]
pub(super) struct Pressed {
    pub(super) node: String,
    pub(super) action: String,
}

/// A pointer that holds a scroll view.
struct Drag {
    pointer: u64,
    view: String,
    from: [f64; 2],
    start: [f64; 2],
    /// The offset when its speed was last taken, and when that was.
    last: [f64; 2],
    time: Instant,
    speed: [f64; 2],
    moved_at: Option<Instant>,
    /// It went too far for a tap.
    drags: bool,
    pressed: Option<Pressed>,
}

/// A list that glides on.
struct Glide {
    view: String,
    speed: [f64; 2],
    time: Instant,
    shape: Shape,
    stage: [f64; 2],
}

pub(super) struct Scrolls {
    offsets: Offsets,
    kept: BTreeMap<String, Kept>,
    views: Vec<Seen>,
    /// In CSS pixels.
    stage: [f64; 2],
    drag: Option<Drag>,
    glide: Option<Glide>,
    /// The view the mouse is over, and the one last used: the keys scroll that.
    hovered: Option<String>,
    used: Option<String>,
}

impl Default for Scrolls {
    fn default() -> Self {
        Self {
            offsets: Offsets::default(), kept: BTreeMap::new(), views: Vec::new(), stage: [1280., 720.], drag: None, glide: None,
            hovered: None, used: None,
        }
    }
}

/// The page under it.
impl Scrolls {
    pub(super) fn offsets(&self) -> &Offsets {
        &self.offsets
    }

    /// The stage's size in CSS pixels.
    pub(super) fn set_stage(&mut self, stage: [f64; 2]) {
        self.stage = stage;
    }

    /// Looks at the page as it is now: a list stays where it was, begins anew when its reset key changed, and never lies
    /// beyond its end.
    pub(super) fn follow(&mut self, tree: Option<&UiTree>) {
        let Some(tree) = tree else {
            self.keep(|_| false);
            self.views.clear();
            return;
        };
        let page = Page::of(tree, &self.offsets);
        if page.views.is_empty() && self.kept.is_empty() {
            self.views.clear();
            return;
        }
        self.keep(|id| page.views.iter().any(|view| view.id == id));
        let before = self.offsets.clone();
        for view in &page.views {
            self.settle(view);
        }
        // Another offset also moves the views inside that one.
        let views = if self.offsets == before { page.views } else { Page::of(tree, &self.offsets).views };
        self.views = views.iter().map(Seen::new).collect();
        if self.glide.as_ref().is_some_and(|glide| self.view(&glide.view).is_none_or(|view| view.shape != glide.shape)) {
            self.glide = None;
        }
    }

    /// Forgets the views that are gone.
    fn keep(&mut self, stays: impl Fn(&str) -> bool) {
        self.kept.retain(|id, _| stays(id));
        self.offsets.keep(&stays);
        self.drag.take_if(|drag| !stays(&drag.view));
        self.glide.take_if(|glide| !stays(&glide.view));
    }

    /// Where a view of the new page is scrolled to.
    fn settle(&mut self, view: &View) {
        let kept = self.kept.entry(view.id.to_owned()).or_default();
        let mut at = self.offsets.of(view.id);
        let anew = kept.reset_key.as_ref() != Some(&view.scroll.reset_key);
        if anew {
            *kept = Kept { reset_key: Some(view.scroll.reset_key.clone()), ..Kept::default() };
            at = [0.; 2];
        }
        if anew || !view.enabled {
            self.drag.take_if(|drag| drag.view == view.id);
        }
        if let Some(list) = &view.scroll.virtual_items {
            let (pitch, columns) = (list.row_height + list.gap_y, list.columns);
            let same = |items: &Items| items.revision == list.revision && items.keys.len() == list.keys.len() && items.keys.first() == list.keys.first();
            if !kept.items.as_ref().is_some_and(same) {
                let before = kept.items.replace(Items { keys: list.keys.clone(), revision: list.revision, pitch, columns });
                at[1] += before.map_or(0., |before| before.moved(at[1], &list.keys, pitch, columns));
            }
        } else {
            kept.items = None;
        }
        self.offsets.set(view.id, [0, 1].map(|axis| at[axis].clamp(0., view.most[axis])));
    }

    /// The rows that long lists need and the page lacks. Each is named once.
    pub(super) fn lacking(&mut self) -> Vec<Rows> {
        let mut lacking = Vec::new();
        for view in self.views.iter().filter(|view| view.enabled) {
            let (Some((rows, true)), Some(kept)) = (&view.rows, self.kept.get_mut(&view.id)) else { continue };
            if kept.asked.as_ref() != Some(rows) {
                kept.asked = Some(rows.clone());
                lacking.push(rows.clone());
            }
        }
        lacking
    }

    fn view(&self, id: &str) -> Option<&Seen> {
        self.views.iter().find(|view| view.id == id && view.enabled)
    }

    /// Scrolls a view to `at`, or as far as it goes.
    fn go(&mut self, id: &str, most: [f64; 2], at: [f64; 2]) -> [f64; 2] {
        let at = [0, 1].map(|axis| at[axis].clamp(0., most[axis]));
        self.offsets.set(id, at);
        at
    }
}

impl Items {
    /// How much further down the item that was the first to be seen stands among `keys`.
    fn moved(&self, at: f64, keys: &[String], pitch: f64, columns: usize) -> f64 {
        if self.pitch != pitch || self.columns != columns {
            return 0.;
        }
        let first = (at / pitch).floor() as usize * columns;
        let now = self.keys.get(first).and_then(|key| keys.iter().position(|other| other == key));
        now.map_or(0., |now| (now / columns) as f64 - (first / columns) as f64) * pitch
    }
}

/// A pointer on a view. Places are in hundredths of the stage, from its bottom left corner.
impl Scrolls {
    pub(super) fn is_dragged(&self) -> bool {
        self.drag.is_some()
    }

    pub(super) fn stop(&mut self) {
        self.glide = None;
    }

    /// The pointer pressed the view `view`, and on it the button `pressed`.
    pub(super) fn press(&mut self, view: &str, pointer: u64, at: [f64; 2], pressed: Option<Pressed>, now: Instant) {
        let start = self.offsets.of(view);
        self.used = Some(view.to_owned());
        self.drag = Some(Drag {
            pointer, view: view.to_owned(), from: at, start, last: start, time: now, speed: [0.; 2], moved_at: None, drags: false, pressed,
        });
    }

    pub(super) fn drag(&mut self, pointer: u64, at: [f64; 2], now: Instant) {
        self.pull(pointer, at, now, false);
    }

    fn pull(&mut self, pointer: u64, at: [f64; 2], now: Instant, last: bool) {
        let Some(mut drag) = self.drag.take_if(|drag| drag.pointer == pointer) else { return };
        let Some(most) = self.view(&drag.view).map(|view| view.shape.most) else { return };
        let moved = [drag.from[0] - at[0], at[1] - drag.from[1]];
        drag.drags |= (moved[0] * self.stage[0]).hypot(moved[1] * self.stage[1]) > TAP * 100.;
        if drag.drags {
            let reached = self.go(&drag.view, most, [drag.start[0] + moved[0], drag.start[1] + moved[1]]);
            drag.time_it(reached, now, last);
        }
        self.drag = Some(drag);
    }

    /// The pointer was lifted over `over`. The action of the button it tapped.
    pub(super) fn release(&mut self, pointer: u64, at: [f64; 2], over: Option<Pressed>, now: Instant) -> Option<String> {
        self.pull(pointer, at, now, true);
        let drag = self.drag.take_if(|drag| drag.pointer == pointer)?;
        if !drag.drags {
            return drag.pressed.filter(|pressed| over.as_ref() == Some(pressed)).map(|pressed| pressed.action);
        }
        let shape = self.view(&drag.view)?.shape.clone();
        let rested = drag.moved_at.is_none_or(|moved| now.saturating_duration_since(moved) > RESTED);
        if shape.inertia && !rested && drag.speed[0].hypot(drag.speed[1]) >= STILL {
            self.glide = Some(Glide { view: drag.view, speed: drag.speed, time: now, shape, stage: self.stage });
        }
        None
    }

    /// The pointer is gone without a release.
    pub(super) fn leave(&mut self, pointer: u64) {
        if self.drag.take_if(|drag| drag.pointer == pointer).is_some() {
            self.glide = None;
        }
    }

    /// Nothing is held and nothing glides on; every list stays where it is.
    pub(super) fn let_go(&mut self) {
        (self.drag, self.glide, self.used, self.hovered) = (None, None, None, None);
    }

    /// Moves the list that glides to where it is `now`. Its speed falls off evenly, whatever time lies between the frames.
    /// Whether it moved.
    pub(super) fn glide(&mut self, now: Instant) -> bool {
        let Some(mut glide) = self.glide.take() else { return false };
        let passed = now.saturating_duration_since(glide.time);
        let Some(Shape { most, deceleration, .. }) = self.view(&glide.view).map(|view| &view.shape) else { return false };
        if passed > STALLED || self.stage != glide.stage {
            return false;
        }
        if passed.is_zero() {
            self.glide = Some(glide);
            return false;
        }
        let seconds = passed.as_secs_f64();
        let (most, fallen) = (*most, deceleration * seconds);
        // exp_m1 also moves a list that hardly slows down.
        let way = seconds * if fallen == 0. { 1. } else { -(-fallen).exp_m1() / fallen };
        let before = self.offsets.of(&glide.view);
        let wanted = [0, 1].map(|axis| before[axis] + glide.speed[axis] * way);
        let reached = self.go(&glide.view, most, wanted);
        glide.speed = [0, 1].map(|axis| if reached[axis] == wanted[axis] { glide.speed[axis] * (-fallen).exp() } else { 0. });
        glide.time = now;
        if glide.speed[0].hypot(glide.speed[1]) >= STILL {
            self.glide = Some(glide);
        }
        reached != before
    }
}

impl Drag {
    /// Takes its speed between the last time and `now`, when it has brought the view to `at`.
    fn time_it(&mut self, at: [f64; 2], now: Instant, last: bool) {
        let passed = now.saturating_duration_since(self.time);
        if passed < PAIR && (self.moved_at.is_some() || !last) {
            return;
        }
        let moved = [at[0] - self.last[0], at[1] - self.last[1]];
        if moved != [0.; 2] && !passed.is_zero() {
            self.speed = moved.map(|way| (way / passed.as_secs_f64()).clamp(-FASTEST, FASTEST));
            self.moved_at = Some(now);
        }
        (self.last, self.time) = (at, now);
    }
}

/// The mouse wheel and the keys.
impl Scrolls {
    /// Where the mouse is; None when it is not over the stage.
    pub(super) fn hover(&mut self, at: Option<[f64; 2]>) {
        self.hovered = at.and_then(|at| self.views.iter().rev().find(|view| view.enabled && inside(&view.shape.cut, at))).map(|view| view.id.clone());
    }

    /// The wheel turned by `by`, to the right and down, in hundredths of the stage. A view at its end leaves it to the one
    /// around it. Whether one took it.
    pub(super) fn wheel(&mut self, at: [f64; 2], by: [f64; 2]) -> bool {
        let under: Vec<_> = self.views.iter().rev().filter(|view| view.enabled && inside(&view.wheel, at)).map(|view| (view.id.clone(), view.shape.most, view.shape.horizontal)).collect();
        for (id, most, horizontal) in under {
            self.glide = None;
            let before = self.offsets.of(&id);
            let across = if horizontal && by[0] == 0. { by[1] } else { by[0] };
            if self.go(&id, most, [before[0] + across, before[1] + by[1]]) != before {
                (self.hovered, self.used) = (Some(id.clone()), Some(id));
                return true;
            }
        }
        false
    }

    /// Whether `key` scrolls the view in use, or the one under the mouse when none is.
    pub(super) fn key(&mut self, key: KeyCode) -> bool {
        let Some(view) = self.used.as_deref().or(self.hovered.as_deref()).and_then(|id| self.view(id)) else { return false };
        let Shape { rect, most, horizontal, .. } = view.shape;
        let id = view.id.clone();
        let at = self.offsets.of(&id);
        let step = |share: f64| [if horizontal { rect.width * 0.15 * share.signum() } else { 0. }, if horizontal { 0. } else { rect.height * share }];
        let by = match key {
            KeyCode::Home => at.map(|at| -at),
            KeyCode::End => [most[0] - at[0], most[1] - at[1]],
            KeyCode::PageDown => step(0.85),
            KeyCode::PageUp => step(-0.85),
            KeyCode::ArrowDown => step(0.15),
            KeyCode::ArrowUp => step(-0.15),
            KeyCode::ArrowRight => [rect.width * 0.15, 0.],
            KeyCode::ArrowLeft => [rect.width * -0.15, 0.],
            _ => return false,
        };
        self.glide = None;
        self.go(&id, most, [at[0] + by[0], at[1] + by[1]]);
        true
    }
}

#[cfg(test)]
mod tests;
