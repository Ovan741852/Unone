//! Pointer routing for the native UI: which leaf a pointer captured, button
//! press and release edges, and semantic slider drags.
use std::collections::{BTreeMap, VecDeque};

use unone_engine::{SliderInteraction, SliderPhase, UiNode, UiRect, UiSliderAxis, UiSliderDrag, UiTree};

use super::leaves;

#[derive(Default)]
pub struct PointerRouter {
    captures: BTreeMap<u64, Capture>,
    holds: BTreeMap<String, usize>,
    edges: VecDeque<(String, bool)>,
    slider_events: VecDeque<(String, SliderInteraction)>,
    slider_active: BTreeMap<String, f64>,
    slider_consumed_active: BTreeMap<String, f64>,
    error: Option<String>,
}
enum Capture {
    Action { node: String, action: String, shared: bool },
    Slider { node: String, rect: UiRect, drag: UiSliderDrag, ratio: f64 },
    Suppressed { shared: bool },
}
fn slider_ratio(drag: &UiSliderDrag, x: f64, y: f64) -> f64 {
    let r = drag.track_rect;
    let value = match drag.axis {
        UiSliderAxis::Horizontal => (x - r.x) / r.width,
        UiSliderAxis::Vertical => (y - r.y) / r.height,
    }.clamp(0.0, 1.0);
    if drag.reverse { 1.0 - value } else { value }
}
impl PointerRouter {
    fn queue_slider(&mut self, node: String, phase: SliderPhase, ratio: f64) {
        if phase == SliderPhase::Drag
            && let Some((last_id, last)) = self.slider_events.back_mut()
            && *last_id == node && last.phase == SliderPhase::Drag
        {
            last.ratio = ratio;
            self.slider_active.insert(node, ratio);
            return;
        }
        let new_id = !self.slider_active.contains_key(&node) && !self.slider_consumed_active.contains_key(&node);
        let active_count = self.slider_active.keys().chain(self.slider_consumed_active.keys())
            .collect::<std::collections::BTreeSet<_>>().len();
        if self.slider_events.len() >= 256 || (new_id && active_count >= 256) {
            self.reset_sliders();
            self.error = Some("UI_SLIDER_QUEUE_FULL: release pointers and retry".into());
            return;
        }
        if matches!(phase, SliderPhase::Start | SliderPhase::Drag) { self.slider_active.insert(node.clone(), ratio); }
        else { self.slider_active.remove(&node); }
        self.slider_events.push_back((node, SliderInteraction { phase, ratio }));
    }
    fn reset_sliders(&mut self) {
        let mut active = self.slider_consumed_active.clone();
        active.extend(self.slider_active.iter().map(|(id, ratio)| (id.clone(), *ratio)));
        self.slider_events.clear();
        self.slider_active.clear();
        for (id, ratio) in active { self.slider_events.push_back((id, SliderInteraction { phase: SliderPhase::Cancel, ratio })); }
    }
    pub fn take_error(&mut self) -> Option<String> { self.error.take() }
    pub fn captured(&self, id: u64) -> bool {
        self.captures.contains_key(&id)
    }
    /// Whether the control holding this press lets it move the game's pointer
    /// too (`input_region.share_pointer`), until the press ends.
    pub fn shares(&self, id: u64) -> bool {
        matches!(self.captures.get(&id), Some(Capture::Action { shared: true, .. } | Capture::Suppressed { shared: true }))
    }
    pub fn down(&mut self, tree: Option<&UiTree>, id: u64, x: f64, y: f64) -> bool {
        if self.captures.contains_key(&id) {
            return true;
        }
        let hit = tree.and_then(|t| {
            leaves(t).into_iter().rev().find(|n| {
                let r = match n { UiNode::Slider { drag: Some(drag), .. } => &drag.hit_rect, _ => n.rect() };
                matches!(n, UiNode::InputRegion { .. } | UiNode::Button { .. } | UiNode::ComboBox { .. } | UiNode::Slider { drag: Some(_), .. })
                    && x >= r.x
                    && y >= r.y
                    && x < r.x + r.width
                    && y < r.y + r.height
            })
        });
        let Some(hit) = hit else {
            return false;
        };
        if let UiNode::Slider { id: node, rect, drag: Some(drag), .. } = hit {
            if !drag.enabled || self.captures.values().any(|c| matches!(c, Capture::Slider { node: owner, .. } if owner == node)) {
                self.captures.insert(id, Capture::Suppressed { shared: false });
            } else {
                let ratio = slider_ratio(drag, x, y);
                self.captures.insert(id, Capture::Slider { node: node.clone(), rect: *rect, drag: drag.clone(), ratio });
                self.queue_slider(node.clone(), SliderPhase::Start, ratio);
            }
            return true;
        }
        if let UiNode::InputRegion { id: node, action, .. } | UiNode::Button { id: node, action, .. } | UiNode::ComboBox { id: node, action, .. } = hit {
            let n = self.holds.entry(action.clone()).or_default();
            if *n == 0 {
                self.edges.push_back((action.clone(), true));
            }
            *n += 1;
            let shared = matches!(hit, UiNode::InputRegion { share_pointer: true, .. });
            self.captures.insert(id, Capture::Action { node: node.clone(), action: action.clone(), shared });
        }
        true
    }
    fn release(&mut self, id: u64, phase: SliderPhase) -> bool {
        let Some(value) = self.captures.remove(&id) else {
            return false;
        };
        if let Capture::Slider { node, ratio, .. } = value {
            self.queue_slider(node, phase, ratio);
        } else if let Capture::Action { action: a, .. } = value {
            let n = self.holds.get_mut(&a).unwrap();
            *n -= 1;
            if *n == 0 {
                self.holds.remove(&a);
                self.edges.push_back((a, false));
            }
        }
        true
    }
    pub fn up(&mut self, id: u64) -> bool { self.release(id, SliderPhase::End) }
    pub fn cancel(&mut self, id: u64) -> bool { self.release(id, SliderPhase::Cancel) }
    pub fn move_pointer(&mut self, id: u64, x: f64, y: f64) -> bool {
        if let Some(Capture::Slider { node, drag, ratio, .. }) = self.captures.get_mut(&id) {
            if x.is_finite() && y.is_finite() {
                *ratio = slider_ratio(drag, x, y);
                let event = (node.clone(), *ratio);
                self.queue_slider(event.0, SliderPhase::Drag, event.1);
            }
        }
        self.captured(id)
    }
    pub fn up_at(&mut self, id: u64, x: f64, y: f64) -> bool {
        if x.is_finite() && y.is_finite()
            && let Some(Capture::Slider { drag, ratio, .. }) = self.captures.get_mut(&id)
        { *ratio = slider_ratio(drag, x, y); }
        self.up(id)
    }
    pub fn reconcile(&mut self, tree: Option<&UiTree>) {
        let nodes = tree.map(leaves).unwrap_or_default();
        let removed: Vec<_> = self
            .captures
            .iter()
            .filter_map(|(id, capture)| {
                let valid = match capture {
                    Capture::Action { node, action, .. } => nodes.iter().any(
                        |n| matches!(n,UiNode::InputRegion{id,action:a,..}|UiNode::Button{id,action:a,..}|UiNode::ComboBox{id,action:a,..}if id==node&&a==action)),
                    Capture::Slider { node, rect, drag, .. } => nodes.iter().any(
                        |n| matches!(n,UiNode::Slider{id,rect:r,drag:Some(d),..}if id==node&&r==rect&&d==drag&&d.enabled)),
                    Capture::Suppressed { .. } => true,
                };
                (!valid).then_some(*id)
            })
            .collect();
        for id in removed {
            let shared = self.shares(id);
            self.cancel(id);
            self.captures.insert(id, Capture::Suppressed { shared });
        }
    }
    pub fn release_all(&mut self) {
        for id in self.captures.keys().copied().collect::<Vec<_>>() {
            self.cancel(id);
        }
    }
    /// Drop stale queued presses but deliver cancellation to controls whose
    /// start/drag has already reached the simulation, even after physical up.
    pub fn reset(&mut self) {
        self.slider_events.clear();
        self.release_all();
        self.edges.clear();
        self.holds.clear();
        self.reset_sliders();
    }
    /// At most one transition per control per successful tick. Quick taps
    /// remain Start then End; adjacent Drag events coalesce before this step.
    pub fn drain_sliders(&mut self) -> BTreeMap<String, SliderInteraction> {
        let mut frame = BTreeMap::new();
        let mut remaining = VecDeque::new();
        while let Some((id, event)) = self.slider_events.pop_front() {
            if frame.contains_key(&id) { remaining.push_back((id, event)); continue; }
            if matches!(event.phase, SliderPhase::Start | SliderPhase::Drag) {
                self.slider_consumed_active.insert(id.clone(), event.ratio);
            } else { self.slider_consumed_active.remove(&id); }
            frame.insert(id, event);
        }
        self.slider_events = remaining;
        frame
    }
    pub fn next_edge(&mut self) -> Option<(String, bool)> {
        self.edges.pop_front()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shared_region_shares_its_press_until_the_release() {
        let tree = |id: &str, share: bool| {
            UiTree::from_json(serde_json::json!({"kind": "screen", "id": "s", "node": "n", "children": [
                {"kind": "input_region", "id": id, "action": id, "share_pointer": share, "rect": {"x": 0, "y": 0, "width": 30, "height": 20}}
            ]}))
            .unwrap()
        };
        for share in [false, true] {
            let mut router = PointerRouter::default();
            let card = tree("card", share);
            assert!(!router.shares(1));
            assert!(router.down(Some(&card), 1, 5., 5.));
            assert_eq!(router.shares(1), share);
            // The page changes during the press: the action ends, the shared press does not.
            router.reconcile(Some(&tree("other", share)));
            assert_eq!(router.next_edge(), Some(("card".into(), true)));
            assert_eq!(router.next_edge(), Some(("card".into(), false)));
            assert!(router.move_pointer(1, 80., 80.));
            assert_eq!(router.shares(1), share);
            assert!(router.up(1));
            assert!(!router.shares(1));
        }
    }

    /// Opt-in application snapshots supplied by an integration runner. The
    /// expected point/action pairs are independent of this host's hit testing.
    /// Coordinates use the serialized UiTree's normalized UI coordinate space.
    #[test]
    fn external_pointer_route_fixture() {
        #[derive(serde::Deserialize)]
        struct Fixture {
            tree: serde_json::Value,
            points: Vec<Point>,
        }
        #[derive(serde::Deserialize)]
        struct Point {
            x: f64,
            y: f64,
            action: Option<String>,
        }

        let Some(path) = std::env::var_os("UNONE_UI_ROUTE_FIXTURE") else {
            eprintln!("UNONE_UI_ROUTE_FIXTURE unset; external application snapshots not exercised");
            return;
        };
        let bytes = std::fs::read(&path).expect("read UNONE_UI_ROUTE_FIXTURE");
        let fixtures: Vec<Fixture> = serde_json::from_slice(&bytes)
            .expect("UI route fixture must be [{tree: UiTree, points: [{x, y, action}]}]");
        assert!(!fixtures.is_empty(), "UI route fixture must contain snapshots");
        let mut checked = 0;
        for (snapshot, fixture) in fixtures.into_iter().enumerate() {
            let tree = UiTree::from_json(fixture.tree)
                .unwrap_or_else(|error| panic!("snapshot {snapshot}: invalid UiTree: {error}"));
            assert!(!fixture.points.is_empty(), "snapshot {snapshot}: no expected points");
            for (point, expected) in fixture.points.into_iter().enumerate() {
                assert!(expected.x.is_finite() && expected.y.is_finite(),
                    "snapshot {snapshot} point {point}: non-finite position");
                let mut router = PointerRouter::default();
                let consumed = router.down(Some(&tree), 1, expected.x, expected.y);
                if expected.action.is_some() {
                    assert!(consumed, "snapshot {snapshot} point {point}: expected a captured action");
                }
                assert_eq!(router.next_edge(), expected.action.clone().map(|action| (action, true)),
                    "snapshot {snapshot} point {point}: press at ({}, {})", expected.x, expected.y);
                assert!(router.next_edge().is_none(), "snapshot {snapshot} point {point}: duplicate press");
                // Match the actual host's held pointer/capture/reconcile path;
                // repeated down and movement must not synthesize more presses.
                for _ in 0..8 {
                    assert_eq!(router.down(Some(&tree), 1, expected.x, expected.y), consumed);
                    assert_eq!(router.move_pointer(1, expected.x, expected.y), consumed);
                    router.reconcile(Some(&tree));
                    assert!(router.next_edge().is_none(),
                        "snapshot {snapshot} point {point}: held pointer repeated its action");
                }
                assert_eq!(router.up(1), consumed);
                assert_eq!(router.next_edge(), expected.action.map(|action| (action, false)),
                    "snapshot {snapshot} point {point}: release edge");
                assert!(!router.captured(1));
                assert!(!router.up(1), "snapshot {snapshot} point {point}: repeated release");
                assert!(router.next_edge().is_none(), "snapshot {snapshot} point {point}: duplicate release");
                assert!(router.take_error().is_none());
                checked += 1;
            }
        }
        eprintln!("UNONE_UI_ROUTE_FIXTURE verified {checked} point/action pairs");
    }
    #[test]
    fn pointer_short_press_and_removed_button_releases_but_keeps_capture() {
        let t=UiTree::from_json(serde_json::json!({"kind":"screen","id":"test","node":"test","children":[{"kind":"button","id":"hold","text":"","action":"Hold","rect":{"x":0,"y":0,"width":50,"height":50}}]})).unwrap();
        let mut p = PointerRouter::default();
        assert!(p.down(Some(&t), 1, 10., 10.));
        assert_eq!(p.next_edge(), Some(("Hold".into(), true)));
        p.reconcile(None);
        assert_eq!(p.next_edge(), Some(("Hold".into(), false)));
        assert!(p.up(1));
        assert!(p.next_edge().is_none());
        assert!(p.down(Some(&t), 1, 10., 10.));
        assert!(p.down(Some(&t), 2, 10., 10.));
        assert_eq!(p.next_edge(), Some(("Hold".into(), true)));
        assert!(p.up(1));
        assert!(p.next_edge().is_none());
        assert!(p.captured(2));
        p.release_all();
        assert_eq!(p.next_edge(), Some(("Hold".into(), false)));
        assert!(!p.captured(2));
    }

    fn semantic_slider_tree() -> UiTree {
        UiTree::from_json(serde_json::json!({"kind":"screen","id":"s","node":"s","children":[
            {"kind":"slider","id":"gain","action":"AdjustGain","rect":{"x":10,"y":20,"width":50,"height":10},
             "drag":{"track_rect":{"x":15,"y":24,"width":40,"height":1},"hit_rect":{"x":10,"y":20,"width":50,"height":10}}},
            {"kind":"slider","id":"other","action":"AdjustOther","rect":{"x":10,"y":50,"width":50,"height":10},
             "drag":{"track_rect":{"x":15,"y":54,"width":40,"height":1},"hit_rect":{"x":10,"y":50,"width":50,"height":10}}},
            {"kind":"text","id":"decoration","text":"Gain","rect":{"x":10,"y":20,"width":50,"height":10}}
        ]})).unwrap()
    }

    #[test]
    fn semantic_slider_captures_clamps_and_keeps_start_drag_end_on_separate_ticks() {
        let tree = semantic_slider_tree();
        let mut router = PointerRouter::default();
        assert!(router.down(Some(&tree), 1, 25.0, 25.0));
        assert!(router.move_pointer(1, 35.0, 25.0));
        assert!(router.move_pointer(1, 45.0, 80.0));
        assert!(router.up_at(1, 120.0, -20.0));
        assert!(!router.captured(1));
        for (phase, ratio) in [(SliderPhase::Start, 0.25), (SliderPhase::Drag, 0.75), (SliderPhase::End, 1.0)] {
            assert_eq!(router.drain_sliders().get("gain"), Some(&SliderInteraction { phase, ratio }));
        }
        assert!(router.drain_sliders().is_empty());
        assert!(router.next_edge().is_none(), "semantic sliders never dispatch button actions");
        assert!(!router.move_pointer(1, 20.0, 25.0));
    }

    #[test]
    fn semantic_slider_vertical_reverse_and_final_release_coordinates() {
        let mut value = serde_json::to_value(semantic_slider_tree()).unwrap();
        let drag = &mut value["children"][0]["drag"];
        drag["axis"] = "vertical".into();
        drag["reverse"] = true.into();
        drag["track_rect"] = serde_json::json!({"x":24,"y":20,"width":1,"height":40});
        let tree = UiTree::from_json(value).unwrap();
        let mut router = PointerRouter::default();
        assert!(router.down(Some(&tree), 0, 25.0, 25.0));
        assert_eq!(router.drain_sliders()["gain"].ratio, 0.875);
        assert!(router.up_at(0, 25.0, 80.0));
        assert_eq!(router.drain_sliders()["gain"], SliderInteraction { phase: SliderPhase::End, ratio: 0.0 });
    }

    #[test]
    fn semantic_slider_disabled_and_second_finger_consume_without_replacing_owner() {
        let tree = semantic_slider_tree();
        let mut router = PointerRouter::default();
        router.down(Some(&tree), 1, 25.0, 25.0);
        router.down(Some(&tree), 2, 35.0, 25.0);
        router.move_pointer(2, 55.0, 25.0);
        router.down(Some(&tree), 3, 35.0, 55.0);
        let frame = router.drain_sliders();
        assert_eq!(frame.len(), 2);
        assert_eq!(frame["gain"].ratio, 0.25);
        assert_eq!(frame["other"].ratio, 0.5);
        router.up(1);
        assert!(router.captured(2));
        router.up_at(2, 55.0, 25.0);
        assert_eq!(router.drain_sliders().len(), 1);
        assert!(router.drain_sliders().is_empty());
        let mut value = serde_json::to_value(&tree).unwrap();
        value["children"][0]["drag"]["enabled"] = false.into();
        let disabled = UiTree::from_json(value).unwrap();
        assert!(router.down(Some(&disabled), 4, 25.0, 25.0));
        assert!(router.move_pointer(4, 45.0, 25.0));
        assert!(router.up_at(4, 45.0, 25.0));
        assert!(router.drain_sliders().is_empty());
    }

    #[test]
    fn semantic_slider_reconcile_cancels_geometry_disable_and_removal_without_click_through() {
        let tree = semantic_slider_tree();
        for path in ["track", "hit", "axis", "reverse", "enabled", "rect", "remove"] {
            let mut router = PointerRouter::default();
            router.down(Some(&tree), 1, 25.0, 25.0);
            router.drain_sliders();
            let mut value = serde_json::to_value(&tree).unwrap();
            let node = &mut value["children"][0];
            match path {
                "track" => node["drag"]["track_rect"]["x"] = 16.into(),
                "hit" => node["drag"]["hit_rect"]["width"] = 51.into(),
                "axis" => node["drag"]["axis"] = "vertical".into(),
                "reverse" => node["drag"]["reverse"] = true.into(),
                "enabled" => node["drag"]["enabled"] = false.into(),
                "rect" => node["rect"]["width"] = 51.into(),
                // A screen keeps at least one child (UI_SCREEN_EMPTY); drop only the captured slider.
                "remove" => { value["children"].as_array_mut().unwrap().remove(0); }
                _ => unreachable!(),
            }
            let changed = UiTree::from_json(value).unwrap();
            router.reconcile(Some(&changed));
            assert_eq!(router.drain_sliders()["gain"].phase, SliderPhase::Cancel, "{path}");
            assert!(router.move_pointer(1, 80.0, 80.0), "{path} keeps the abandoned physical stream consumed");
            assert!(router.up_at(1, 80.0, 80.0));
            assert!(router.drain_sliders().is_empty());
        }
    }

    #[test]
    fn semantic_slider_pause_reset_preserves_cancel_after_an_already_consumed_start() {
        let tree = semantic_slider_tree();
        let mut router = PointerRouter::default();
        router.down(Some(&tree), 1, 25.0, 25.0);
        router.drain_sliders();
        router.up_at(1, 55.0, 25.0);
        router.reset();
        assert_eq!(router.drain_sliders()["gain"].phase, SliderPhase::Cancel, "pause does not discard a pending end and leave the Luau control dragging");
        assert!(router.drain_sliders().is_empty());
        router.down(Some(&tree), 1, 25.0, 25.0);
        router.up_at(1, 55.0, 25.0);
        router.reset();
        assert!(router.drain_sliders().is_empty(), "an entirely unconsumed tap is discarded on pause");
        router.down(Some(&tree), 1, 25.0, 25.0);
        router.drain_sliders();
        router.cancel(1);
        assert_eq!(router.drain_sliders()["gain"].phase, SliderPhase::Cancel);
    }

    #[test]
    fn semantic_slider_queue_coalesces_moves_preserves_edges_and_reports_overflow() {
        let mut router = PointerRouter::default();
        router.queue_slider("one".into(), SliderPhase::Start, 0.0);
        for i in 0..1000 { router.queue_slider("one".into(), SliderPhase::Drag, i as f64 / 1000.0); }
        router.queue_slider("one".into(), SliderPhase::End, 1.0);
        assert_eq!(router.slider_events.len(), 3);
        assert_eq!(router.drain_sliders()["one"].phase, SliderPhase::Start);
        assert_eq!(router.drain_sliders()["one"].ratio, 0.999);
        assert_eq!(router.drain_sliders()["one"].phase, SliderPhase::End);
        for _ in 0..128 {
            router.queue_slider("one".into(), SliderPhase::Start, 0.0);
            router.queue_slider("one".into(), SliderPhase::End, 1.0);
        }
        router.queue_slider("one".into(), SliderPhase::Start, 0.0);
        assert!(router.take_error().unwrap().contains("UI_SLIDER_QUEUE_FULL"));
        assert!(router.slider_events.len() <= 256);
        assert!(router.take_error().is_none());
        for i in 0..257 { router.queue_slider(format!("control-{i}"), SliderPhase::Start, 0.0); }
        assert!(router.take_error().unwrap().contains("UI_SLIDER_QUEUE_FULL"));
        assert!(router.drain_sliders().len() <= 256);
    }

    #[test]
    fn legacy_slider_remains_passthrough_and_foreground_button_keeps_action_ownership() {
        let mut value = serde_json::to_value(semantic_slider_tree()).unwrap();
        value["children"][0].as_object_mut().unwrap().remove("drag");
        let legacy = UiTree::from_json(value.clone()).unwrap();
        let mut router = PointerRouter::default();
        assert!(!router.down(Some(&legacy), 1, 25.0, 25.0));
        value["children"].as_array_mut().unwrap().push(serde_json::json!({"kind":"button","id":"overlay","action":"Click","text":"","rect":{"x":10,"y":20,"width":50,"height":10}}));
        let overlay = UiTree::from_json(value).unwrap();
        assert!(router.down(Some(&overlay), 1, 25.0, 25.0));
        assert_eq!(router.next_edge(), Some(("Click".into(), true)));
        assert!(router.up(1));
        assert_eq!(router.next_edge(), Some(("Click".into(), false)));
        assert!(router.drain_sliders().is_empty());
    }
}
