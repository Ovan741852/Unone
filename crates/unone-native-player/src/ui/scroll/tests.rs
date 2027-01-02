//! The Web's tests (web/shared/ui-scroll-host.test.mjs) for this host: the same gestures end at the same places.
use serde_json::{Value, json};
use unone_engine::UiTree;

use super::{*, super::page::tests::{button, list, long_list, screen}};

const STAGE: [f64; 2] = [1000., 1000.];

/// One list, and a clock that only the test moves.
struct Hand {
    scrolls: Scrolls,
    tree: Option<UiTree>,
    now: Instant,
}

impl Hand {
    fn new(children: Value) -> Self {
        let mut hand = Self { scrolls: Scrolls::default(), tree: None, now: Instant::now() };
        hand.scrolls.set_stage(STAGE);
        hand.show(children);
        hand
    }

    fn show(&mut self, children: Value) {
        self.turn_to(screen(children));
    }

    fn turn_to(&mut self, tree: UiTree) {
        self.tree = Some(tree);
        self.look();
    }

    fn look(&mut self) {
        self.scrolls.follow(self.tree.as_ref());
    }

    fn at(&self, view: &str) -> [f64; 2] {
        self.scrolls.offsets().of(view)
    }

    fn wait(&mut self, millis: u64) {
        self.now += Duration::from_millis(millis);
    }

    /// A frame after so many milliseconds. Whether the list still glides.
    fn frame(&mut self, millis: u64) -> bool {
        self.wait(millis);
        if self.scrolls.glide(self.now) {
            self.look();
        }
        self.scrolls.glide.is_some()
    }

    fn press(&mut self, view: &str, at: [f64; 2]) {
        self.scrolls.stop();
        self.scrolls.press(view, 1, at, None, self.now);
    }

    fn release(&mut self, at: [f64; 2]) {
        assert_eq!(self.scrolls.release(1, at, None, self.now), None);
    }

    /// Up by a tenth of the stage in 100 ms, and let go: 100 a second.
    fn fling(&mut self, view: &str) {
        self.press(view, [15., 65.]);
        self.wait(100);
        self.scrolls.drag(1, [15., 75.], self.now);
        self.wait(10);
        self.release([15., 75.]);
    }
}

const PLACE: [f64; 4] = [10., 10., 30., 70.];

fn rows(height: f64, scroll: Value) -> Value {
    json!([list("rows", PLACE, json!([button("tail", [0., height - 10., 20., 10.])]), scroll)])
}

fn gliding(reset: &str) -> Value {
    json!({"inertia": true, "deceleration": 8, "reset_key": reset})
}

#[test]
fn a_list_glides_on_only_when_it_is_told_to_and_the_same_way_at_every_frame_rate() {
    let mut hand = Hand::new(rows(510., json!({})));
    hand.fling("rows");
    assert_eq!((hand.at("rows"), hand.frame(16)), ([0., 10.], false));
    for (frames, millis) in [(1, 240), (6, 40), (12, 20), (24, 10)] {
        hand.show(rows(510., gliding(&format!("{frames}"))));
        assert_eq!(hand.at("rows"), [0., 0.], "another reset key begins anew");
        hand.fling("rows");
        for _ in 0..frames { hand.frame(millis); }
        let way = 10. + 100. * (1. - (-8. * 0.24_f64).exp()) / 8.;
        assert!((hand.at("rows")[1] - way).abs() < 1e-9, "{frames}: {:?} {way}", hand.at("rows"));
    }
    assert!((0..80).any(|_| !hand.frame(16)), "it comes to rest");
}

#[test]
fn a_list_that_hardly_slows_down_still_moves_and_ends_at_the_edge() {
    let mut hand = Hand::new(rows(510., json!({"inertia": true, "deceleration": f64::MIN_POSITIVE})));
    hand.fling("rows");
    assert!(hand.frame(100));
    assert!((hand.at("rows")[1] - 20.).abs() < 1e-9);
    hand.show(rows(110., json!({"inertia": true, "deceleration": 1, "reset_key": "fast"})));
    hand.press("rows", [15., 65.]);
    hand.wait(1);
    hand.release([15., 75.]);
    hand.frame(100);
    let way = 10. + 300. * (1. - (-0.1_f64).exp());
    assert!((hand.at("rows")[1] - way.min(40.)).abs() < 1e-9, "no faster than 300 a second: {:?}", hand.at("rows"));
    for _ in 0..20 { hand.frame(100); }
    assert_eq!((hand.at("rows"), hand.frame(16)), ([0., 40.], false));
}

#[test]
fn a_finger_that_rests_and_a_frame_that_halts_end_the_glide() {
    let mut hand = Hand::new(rows(510., gliding("")));
    hand.press("rows", [15., 65.]);
    hand.wait(100);
    hand.scrolls.drag(1, [15., 75.], hand.now);
    hand.wait(101);
    hand.release([15., 75.]);
    assert!(!hand.frame(0));
    hand.fling("rows");
    assert!(hand.frame(0));
    let before = hand.at("rows");
    assert_eq!((hand.frame(251), hand.at("rows")), (false, before));
}

#[test]
fn touches_that_arrive_in_pairs_do_not_make_a_list_fly() {
    let mut hand = Hand::new(rows(5010., gliding("")));
    hand.press("rows", [15., 15.]);
    for step in 1..=10 {
        hand.wait(16);
        hand.scrolls.drag(1, [15., 15. + f64::from(step) - 0.5], hand.now);
        hand.now += Duration::from_micros(200);
        hand.scrolls.drag(1, [15., 15. + f64::from(step)], hand.now);
    }
    hand.now += Duration::from_micros(100);
    hand.release([15., 25.]);
    let speed = hand.scrolls.glide.as_ref().unwrap().speed[1];
    assert!((speed - 62.).abs() < 2., "1 in 16 ms is 62 a second: {speed}");
}

#[test]
fn whatever_else_happens_to_a_list_stops_its_glide() {
    type Change = fn(&mut Hand);
    let changes: [Change; 10] = [
        |hand| hand.scrolls.let_go(),
        |hand| hand.scrolls.stop(),
        |hand| assert!(hand.scrolls.wheel([15., 30.], [0., 1.])),
        |hand| assert!(hand.scrolls.key(KeyCode::End)),
        |hand| hand.show(rows(510., json!({"enabled": false, "inertia": true, "deceleration": 8}))),
        |hand| hand.show(rows(510., json!({"deceleration": 8}))),
        |hand| hand.show(rows(510., json!({"inertia": true, "deceleration": 12}))),
        |hand| hand.show(rows(410., json!({"inertia": true, "deceleration": 8}))),
        |hand| hand.show(json!([button("other", PLACE)])),
        |hand| hand.scrolls.set_stage([500., 1000.]),
    ];
    for (case, change) in changes.iter().enumerate() {
        let mut hand = Hand::new(rows(510., json!({"inertia": true, "deceleration": 8})));
        hand.fling("rows");
        assert!(hand.scrolls.glide.is_some());
        change(&mut hand);
        let before = hand.at("rows");
        assert_eq!((hand.frame(16), hand.at("rows")), (false, before), "case {case}");
    }
}

#[test]
fn a_list_follows_the_pointer_in_its_own_direction() {
    let inner = list("inner", [2., 5., 20., 30.], json!([button("tail", [500., 500., 10., 10.])]), json!({"axis": "both", "inertia": true}));
    let mut hand = Hand::new(json!([list("outer", PLACE, json!([inner, button("end", [500., 500., 10., 10.])]), json!({"axis": "horizontal"}))]));
    for (view, moved) in [("inner", [10., 20.]), ("outer", [10., 0.])] {
        hand.press(view, [25., 50.]);
        hand.scrolls.drag(1, [15., 70.], hand.now);
        assert_eq!(hand.at(view), moved);
        hand.release([15., 70.]);
    }
    // Taken up again, it goes on from where it is.
    hand.press("outer", [25., 50.]);
    hand.release([20., 50.]);
    assert_eq!(hand.at("outer"), [15., 0.]);
}

#[test]
fn less_than_eight_pixels_are_a_tap_on_the_button_that_was_pressed() {
    let mut hand = Hand::new(rows(510., json!({})));
    let tail = |action: &str| Some(Pressed { node: "tail".into(), action: action.into() });
    let mut tap = |to: [f64; 2], over| {
        hand.scrolls.press("rows", 1, [15., 50.], tail("open"), hand.now);
        hand.scrolls.release(1, to, over, hand.now)
    };
    assert_eq!(tap([15., 50.7], tail("open")), Some("open".into()));
    assert_eq!(tap([15., 50.9], tail("open")), None, "nine pixels scroll");
    assert_eq!(tap([15., 50.], tail("close")), None, "another button by now");
    assert_eq!(tap([15., 50.], None), None);
    assert!((hand.at("rows")[1] - 0.9).abs() < 1e-9);
}

#[test]
fn the_wheel_goes_to_the_list_around_when_one_ends_and_the_keys_to_the_one_in_use() {
    let inner = list("inner", [5., 5., 20., 30.], json!([button("tail", [0., 40., 10., 10.])]), json!({}));
    let mut hand = Hand::new(json!([list("outer", PLACE, json!([inner, button("end", [0., 160., 10., 10.])]), json!({}))]));
    let spot = [20., 60.];
    assert!(hand.scrolls.wheel(spot, [0., 15.]));
    assert!(hand.scrolls.wheel(spot, [0., 15.]));
    assert_eq!((hand.at("inner"), hand.at("outer")), ([0., 20.], [0., 0.]));
    assert!(hand.scrolls.wheel(spot, [0., 15.]));
    assert_eq!(hand.at("outer"), [0., 15.]);
    assert!(!hand.scrolls.wheel([90., 50.], [0., 15.]), "nothing there scrolls");
    for (key, at) in [(KeyCode::Home, 0.), (KeyCode::PageDown, 59.5), (KeyCode::ArrowDown, 70.), (KeyCode::ArrowUp, 59.5), (KeyCode::End, 100.), (KeyCode::PageUp, 40.5)] {
        assert!(hand.scrolls.key(key));
        assert!((hand.at("outer")[1] - at).abs() < 1e-9, "{key:?}: {:?}", hand.at("outer"));
    }
    assert!(!hand.scrolls.key(KeyCode::KeyA));
    hand.scrolls.let_go();
    assert!(!hand.scrolls.key(KeyCode::End), "the mouse is nowhere");
    hand.scrolls.hover(Some([38., 50.]));
    assert!(hand.scrolls.key(KeyCode::End));
    assert_eq!(hand.at("outer"), [0., 100.]);
}

#[test]
fn a_sideways_list_takes_the_wheel_that_turns_up_and_down() {
    let mut hand = Hand::new(json!([list("row", PLACE, json!([button("tail", [100., 0., 10., 10.])]), json!({"axis": "horizontal"}))]));
    assert!(hand.scrolls.wheel([15., 30.], [0., 12.]));
    assert_eq!(hand.at("row"), [12., 0.]);
    assert!(hand.scrolls.wheel([15., 30.], [-5., 12.]));
    assert_eq!(hand.at("row"), [7., 0.]);
    assert!(hand.scrolls.key(KeyCode::PageDown));
    assert!((hand.at("row")[0] - 11.5).abs() < 1e-9);
}

/// A long list of these items whose rows `first` to `last` are on the page.
fn long(keys: &[String], revision: u32, [first, last]: [usize; 2]) -> UiTree {
    let items = json!({"keys": keys, "columns": 2, "column_width": 10, "row_height": 9, "gap_x": 1, "gap_y": 1, "revision": revision, "first": first, "last": last});
    long_list("long", PLACE, items)
}

fn keys(from: usize, to: usize) -> Vec<String> {
    (from..to).map(|i| format!("k{i}")).collect()
}

#[test]
fn a_long_list_names_the_rows_it_lacks_once() {
    let mut hand = Hand::new(rows(510., json!({})));
    hand.turn_to(long(&keys(0, 1000), 1, [1, 16]));
    assert!(hand.scrolls.lacking().is_empty(), "it has the first eight rows");
    assert!(hand.scrolls.wheel([15., 30.], [0., 203.]));
    hand.look();
    let lacking = hand.scrolls.lacking();
    assert_eq!(lacking.iter().map(Rows::request).collect::<Vec<_>>(), [json!({"id": "long", "revision": 1, "first": 39, "last": 58})]);
    hand.look();
    assert!(hand.scrolls.lacking().is_empty(), "asked for already");
    hand.turn_to(long(&keys(0, 1000), 1, [39, 58]));
    assert!(hand.scrolls.lacking().is_empty(), "there by now");
    hand.turn_to(long(&keys(0, 1000), 2, [1, 16]));
    assert_eq!(hand.scrolls.lacking().len(), 1, "another edition of the list");
}

#[test]
fn a_long_list_stays_at_its_row_when_others_come_before_it() {
    let mut hand = Hand::new(rows(510., json!({})));
    hand.turn_to(long(&keys(100, 200), 1, [1, 20]));
    hand.scrolls.wheel([15., 30.], [0., 103.]);
    hand.turn_to(long(&keys(90, 200), 2, [1, 20]));
    assert_eq!(hand.at("long"), [0., 153.], "five rows more above it");
    hand.turn_to(long(&keys(150, 200), 3, [1, 20]));
    assert_eq!(hand.at("long"), [0., 153.], "its row is gone");
    hand.turn_to(long(&keys(150, 170), 4, [1, 20]));
    assert_eq!(hand.at("long"), [0., 29.], "never beyond the end");
}
