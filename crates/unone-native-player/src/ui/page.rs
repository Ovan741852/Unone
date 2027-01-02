//! A page as it lies on the stage: its leaves in stage units, and its scroll views. What stands in a scroll view is moved
//! by how far the view is scrolled and cut at the view's edges. Painting, pressing and scrolling all ask here, so a button
//! is pressed where it is seen. The Web's rules (`projectScrollTree` in web/shared/ui-scroll.mjs).
use std::{borrow::Cow, collections::BTreeMap};

use unone_engine::{UiNode, UiRect, UiScroll, UiTree};

/// The left, top, right and bottom edge of what a scroll view leaves to see, in whole pixels of a surface.
pub(super) type Cut = [f64; 4];

/// How far each scroll view is scrolled, to the right and down, in hundredths of the stage.
#[derive(Clone, Default, PartialEq, Debug)]
pub(crate) struct Offsets(BTreeMap<String, [f64; 2]>);

impl Offsets {
    pub(super) fn of(&self, view: &str) -> [f64; 2] {
        self.0.get(view).copied().unwrap_or_default()
    }

    pub(super) fn set(&mut self, view: &str, at: [f64; 2]) {
        if let Some(offset) = self.0.get_mut(view) {
            *offset = at;
        } else {
            self.0.insert(view.to_owned(), at);
        }
    }

    pub(super) fn keep(&mut self, stays: impl Fn(&str) -> bool) {
        self.0.retain(|view, _| stays(view));
    }

    /// Whether a view that was there before is somewhere else now.
    pub(super) fn moved_from(&self, before: &Self) -> bool {
        self.0.iter().any(|(view, offset)| before.0.get(view).is_some_and(|was| was != offset))
    }

    /// The same in whole pixels of a surface. Boxes, pictures and words then move alike, and none of them shimmers.
    pub(super) fn on_pixels(&self, surface: [u32; 2]) -> Self {
        let whole = |offset: &[f64; 2]| {
            [0, 1].map(|axis| {
                let pixels = f64::from(surface[axis]) / 100.;
                (offset[axis] * pixels).round() / pixels
            })
        };
        Self(self.0.iter().map(|(view, offset)| (view.clone(), whole(offset))).collect())
    }
}

/// A leaf where it lies on the stage.
pub(super) struct Leaf<'a> {
    pub(super) node: Cow<'a, UiNode>,
    /// What shows of it lies in here; None outside every scroll view.
    pub(super) cut: Option<UiRect>,
    /// The scroll view it stands in.
    pub(super) view: Option<&'a str>,
    /// False in a scroll view that is switched off: seen, not pressed.
    pub(super) acts: bool,
}

/// A scroll view where it lies on the stage.
pub(super) struct View<'a> {
    pub(super) id: &'a str,
    pub(super) scroll: &'a UiScroll,
    pub(super) rect: UiRect,
    /// What the views around it leave to see of it.
    pub(super) cut: UiRect,
    /// How far it can be scrolled, and how far it is.
    pub(super) most: [f64; 2],
    pub(super) at: [f64; 2],
    pub(super) enabled: bool,
}

pub(super) struct Page<'a> {
    pub(super) leaves: Vec<Leaf<'a>>,
    /// An inner one comes after the one around it.
    pub(super) views: Vec<View<'a>>,
}

/// Where the content of a scroll view begins: how far from the left, and how far from the top.
#[derive(Clone, Copy)]
struct Start {
    left: f64,
    top: f64,
}

impl Start {
    fn place(self, rect: &UiRect) -> UiRect {
        UiRect { x: self.left + rect.x, y: 100. - self.top - rect.y - rect.height, width: rect.width, height: rect.height }
    }
}

/// What a node inherits from the scroll views around it.
#[derive(Clone, Copy)]
struct Around<'a> {
    start: Option<Start>,
    cut: Option<UiRect>,
    view: Option<&'a str>,
    acts: bool,
}

impl<'a> Page<'a> {
    pub(super) fn of(tree: &'a UiTree, offsets: &Offsets) -> Self {
        let mut page = Self { leaves: Vec::new(), views: Vec::new() };
        page.walk(&tree.children, offsets, Around { start: None, cut: None, view: None, acts: true });
        page
    }

    fn walk(&mut self, nodes: &'a [UiNode], offsets: &Offsets, around: Around<'a>) {
        for node in nodes {
            match node {
                UiNode::Component { children, .. } => self.walk(children, offsets, around),
                UiNode::ScrollView { id, rect, scroll, children } => {
                    let view = View::new((id, rect, scroll, children), offsets, around);
                    let start = Start { left: view.rect.x - view.at[0], top: top(&view.rect) - view.at[1] };
                    let inside = Around { start: Some(start), cut: Some(view.cut), view: Some(id), acts: view.enabled };
                    self.views.push(view);
                    self.walk(children, offsets, inside);
                }
                leaf => self.leaves.extend(Leaf::new(leaf, around)),
            }
        }
    }

    /// The control under a point of the stage: the one painted last has it.
    pub(super) fn control(&self, at: [f64; 2]) -> Option<&Leaf<'a>> {
        self.leaves.iter().rev().find(|leaf| leaf.is_control() && leaf.is_under(at))
    }

    /// The scroll view that a press scrolls, unless a control keeps the press for itself: a slider and a field of choices
    /// follow it, and a button that stands elsewhere does not move with what is scrolled.
    pub(super) fn scrolled_by(&self, at: [f64; 2]) -> Option<&View<'a>> {
        let view = self.views.iter().rev().find(|view| view.enabled && inside(&view.cut, at))?;
        let seen = |leaf: &&Leaf| !matches!(*leaf.node, UiNode::Panel { .. } | UiNode::ImageBatch { .. }) && leaf.is_under(at);
        let leaf = self.control(at).or_else(|| self.leaves.iter().rev().find(seen));
        let kept = leaf.is_some_and(|leaf| match *leaf.node {
            UiNode::Slider { .. } | UiNode::ComboBox { .. } => leaf.acts,
            UiNode::Button { .. } => leaf.acts && leaf.view != Some(view.id),
            _ => false,
        });
        (!kept).then_some(view)
    }
}

impl<'a> Leaf<'a> {
    /// None for what neither shows nor acts.
    fn new(node: &'a UiNode, Around { start, cut, view, acts }: Around<'a>) -> Option<Self> {
        let gone = cut.is_some_and(|cut| cut.width <= 0. || cut.height <= 0.) || !acts && matches!(node, UiNode::InputRegion { .. });
        let node = start.map_or(Cow::Borrowed(node), |start| Cow::Owned(placed(node, start)));
        (!gone).then_some(Self { node, cut, view, acts })
    }

    /// Whether any of it shows.
    pub(super) fn shows(&self) -> bool {
        self.cut.is_none_or(|cut| {
            let seen = overlap(&cut, self.node.rect());
            seen.width > 0. && seen.height > 0.
        })
    }

    /// Where it is cut on a surface of this size.
    pub(super) fn cut_on(&self, [width, height]: [u32; 2]) -> Option<Cut> {
        let (width, height) = (f64::from(width) / 100., f64::from(height) / 100.);
        self.cut.map(|cut| [cut.x * width, top(&cut) * height, (cut.x + cut.width) * width, (100. - cut.y) * height].map(f64::round))
    }

    fn is_control(&self) -> bool {
        self.acts && matches!(*self.node, UiNode::InputRegion { .. } | UiNode::Button { .. } | UiNode::ComboBox { .. } | UiNode::Slider { drag: Some(_), .. })
    }

    fn is_under(&self, at: [f64; 2]) -> bool {
        let rect = match &*self.node {
            UiNode::Slider { drag: Some(drag), .. } => &drag.hit_rect,
            node => node.rect(),
        };
        inside(rect, at) && self.cut.is_none_or(|cut| inside(&cut, at))
    }
}

impl<'a> View<'a> {
    fn new((id, rect, scroll, children): (&'a str, &UiRect, &'a UiScroll, &[UiNode]), offsets: &Offsets, around: Around) -> Self {
        let rect = around.start.map_or(*rect, |start| start.place(rect));
        let extent = extent(scroll, children);
        let beyond = |axis: &str, content: f64, seen: f64| if scroll.axis == axis { 0. } else { (content - seen).max(0.) };
        let most = [beyond("vertical", extent[0], rect.width), beyond("horizontal", extent[1], rect.height)];
        let at = offsets.of(id);
        Self {
            id, scroll, rect, most,
            cut: around.cut.map_or(rect, |cut| overlap(&cut, &rect)),
            at: [0, 1].map(|axis| at[axis].clamp(0., most[axis])),
            enabled: around.acts && scroll.enabled,
        }
    }

    /// Where the wheel scrolls it.
    pub(super) fn wheel_rect(&self) -> UiRect {
        self.scroll.wheel_rect.unwrap_or(self.cut)
    }

    /// The rows of a long list that it needs now, one more at each end: the first and the last item, counted from one. None
    /// when it is no such list or has no items.
    pub(super) fn window(&self) -> Option<[usize; 2]> {
        let list = self.scroll.virtual_items.as_ref().filter(|list| !list.keys.is_empty())?;
        let (pitch, rows) = (list.row_height + list.gap_y, list.keys.len().div_ceil(list.columns));
        let first = ((self.at[1] / pitch).floor() - 1.).max(0.) as usize;
        let last = ((((self.at[1] + self.rect.height) / pitch).ceil() + 1.) as usize).min(rows);
        Some([first * list.columns + 1, (last * list.columns).min(list.keys.len())])
    }
}

/// How far the content reaches to the right and down.
fn extent(scroll: &UiScroll, children: &[UiNode]) -> [f64; 2] {
    fn reach(nodes: &[UiNode], most: [f64; 2]) -> [f64; 2] {
        nodes.iter().fold(most, |[width, height], node| {
            let rect = node.rect();
            let most = [width.max(rect.x + rect.width), height.max(rect.y + rect.height)];
            if let UiNode::Component { children, .. } = node { reach(children, most) } else { most }
        })
    }
    let Some(list) = &scroll.virtual_items else { return reach(children, [0.; 2]) };
    let (columns, rows) = (list.columns as f64, list.keys.len().div_ceil(list.columns) as f64);
    let height = if rows > 0. { rows * list.row_height + (rows - 1.) * list.gap_y } else { 0. };
    [columns * list.column_width + (columns - 1.) * list.gap_x, height]
}

/// A leaf of a scroll view's content, on the stage.
fn placed(node: &UiNode, start: Start) -> UiNode {
    let mut node = node.clone();
    *node.rect_mut() = start.place(node.rect());
    if let UiNode::Slider { drag: Some(drag), .. } = &mut node {
        (drag.track_rect, drag.hit_rect) = (start.place(&drag.track_rect), start.place(&drag.hit_rect));
    }
    node
}

/// How far the top edge is from the stage's.
fn top(rect: &UiRect) -> f64 {
    100. - rect.y - rect.height
}

pub(super) fn inside(rect: &UiRect, [x, y]: [f64; 2]) -> bool {
    x >= rect.x && y >= rect.y && x < rect.x + rect.width && y < rect.y + rect.height
}

fn overlap(a: &UiRect, b: &UiRect) -> UiRect {
    let (x, y) = (a.x.max(b.x), a.y.max(b.y));
    UiRect { x, y, width: ((a.x + a.width).min(b.x + b.width) - x).max(0.), height: ((a.y + a.height).min(b.y + b.height) - y).max(0.) }
}

#[cfg(test)]
pub(super) mod tests {
    use serde_json::{Value, json};

    use super::*;

    pub(in crate::ui) fn button(id: &str, [x, y, width, height]: [f64; 4]) -> Value {
        json!({"kind": "button", "id": id, "action": id, "text": id, "rect": {"x": x, "y": y, "width": width, "height": height}})
    }

    /// A scroll view; `scroll` is added to a plain vertical one.
    pub(in crate::ui) fn list(id: &str, [x, y, width, height]: [f64; 4], children: Value, scroll: Value) -> Value {
        let mut all = json!({"axis": "vertical", "enabled": true, "reset_key": ""});
        all.as_object_mut().unwrap().extend(scroll.as_object().unwrap().clone());
        json!({"kind": "scroll_view", "id": id, "rect": {"x": x, "y": y, "width": width, "height": height}, "children": children, "scroll": all})
    }

    pub(in crate::ui) fn screen(children: Value) -> UiTree {
        UiTree::from_json(json!({"kind": "screen", "id": "s", "node": "s", "children": children})).unwrap()
    }

    /// A page that is a long list of `items`, with none of its rows on it.
    pub(in crate::ui) fn long_list(id: &str, place: [f64; 4], items: Value) -> UiTree {
        let mut tree = screen(json!([list(id, place, json!([]), json!({}))]));
        let UiNode::ScrollView { scroll, .. } = &mut tree.children[0] else { unreachable!() };
        scroll.virtual_items = Some(serde_json::from_value(items).unwrap());
        tree
    }

    fn offsets<const N: usize>(list: [(&str, [f64; 2]); N]) -> Offsets {
        Offsets(list.map(|(id, at)| (id.to_owned(), at)).into())
    }

    fn rect(x: f64, y: f64, width: f64, height: f64) -> UiRect {
        UiRect { x, y, width, height }
    }

    fn leaf<'a, 'b>(page: &'b Page<'a>, id: &str) -> &'b Leaf<'a> {
        page.leaves.iter().find(|leaf| leaf.node.id() == id).unwrap()
    }

    #[test]
    fn content_is_measured_moved_and_pressed_only_where_it_shows() {
        let tree = screen(json!([list("rows", [10., 10., 30., 60.], json!([button("a", [0., 0., 20., 10.]), button("b", [0., 100., 20., 30.])]), json!({}))]));
        let page = Page::of(&tree, &offsets([("rows", [0., 70.])]));
        assert_eq!((page.views[0].most, page.views[0].at), ([0., 70.], [0., 70.]));
        let b = leaf(&page, "b");
        assert_eq!((b.node.rect(), b.cut, b.view), (&rect(10., 10., 20., 30.), Some(rect(10., 10., 30., 60.)), Some("rows")));
        assert!(b.shows() && !leaf(&page, "a").shows());
        assert_eq!(page.control([15., 15.]).unwrap().node.id(), "b");
        assert!(page.control([15., 9.]).is_none());
        // Cut off at the upper edge, a button is not pressed above it.
        let page = Page::of(&tree, &offsets([("rows", [0., 5.])]));
        assert_eq!(page.control([15., 69.]).unwrap().node.id(), "a");
        assert!(page.control([15., 71.]).is_none());
    }

    #[test]
    fn a_view_in_a_view_shows_what_both_leave_and_one_that_is_off_is_seen_but_not_pressed() {
        let page_with = |enabled: bool| {
            let inner = list("inner", [5., 45., 20., 30.], json!([button("item", [0., 0., 20., 30.]), {"kind": "input_region", "id": "all", "action": "all", "rect": {"x": 0, "y": 0, "width": 20, "height": 30}}]), json!({}));
            screen(json!([list("outer", [10., 10., 40., 60.], json!([inner]), json!({"enabled": enabled}))]))
        };
        let (on, off) = (page_with(true), page_with(false));
        let page = Page::of(&on, &Offsets::default());
        let item = leaf(&page, "item");
        assert_eq!((item.node.rect(), item.cut), (&rect(15., -5., 20., 30.), Some(rect(15., 10., 20., 15.))));
        assert_eq!(page.control([16., 15.]).unwrap().node.id(), "all");
        assert_eq!(page.scrolled_by([16., 15.]).unwrap().id, "inner");
        let page = Page::of(&off, &Offsets::default());
        assert!(leaf(&page, "item").shows() && page.leaves.len() == 1);
        assert!(page.control([16., 15.]).is_none() && page.scrolled_by([16., 15.]).is_none());
    }

    #[test]
    fn a_slider_moves_with_its_track() {
        let slider = json!({"kind": "slider", "id": "gain", "action": "gain", "rect": {"x": 2, "y": 12, "width": 15, "height": 6},
            "drag": {"track_rect": {"x": 3, "y": 14, "width": 13, "height": 1}, "hit_rect": {"x": 2, "y": 12, "width": 15, "height": 6}}});
        let inner = list("inner", [5., 10., 20., 30.], json!([slider, button("tail", [0., 100., 10., 10.])]), json!({}));
        let tree = screen(json!([list("outer", [10., 10., 40., 60.], json!([inner, button("outer_tail", [0., 100., 10., 10.])]), json!({}))]));
        let page = Page::of(&tree, &offsets([("outer", [0., 5.]), ("inner", [0., 8.])]));
        let gain = leaf(&page, "gain");
        let UiNode::Slider { rect: place, drag: Some(drag), .. } = &*gain.node else { panic!() };
        assert_eq!((*place, drag.track_rect, drag.hit_rect), (rect(17., 55., 15., 6.), rect(18., 58., 13., 1.), *place));
        assert_eq!(gain.cut, Some(rect(15., 35., 20., 30.)));
        assert!(page.scrolled_by([20., 58.]).is_none(), "the slider keeps its press");
    }

    #[test]
    fn each_axis_ends_where_the_content_does() {
        let at = |axis: &str, children: Value, to: [f64; 2]| {
            let tree = screen(json!([list("l", [0., 0., 50., 50.], children, json!({"axis": axis}))]));
            Page::of(&tree, &offsets([("l", to)])).views[0].at
        };
        let item = || json!([button("i", [0., 0., 120., 80.])]);
        assert_eq!(at("both", item(), [900., 900.]), [70., 30.]);
        assert_eq!(at("horizontal", item(), [5., 30.]), [5., 0.]);
        assert_eq!(at("vertical", item(), [5., 20.]), [0., 20.]);
        assert_eq!(at("both", json!([]), [5., 5.]), [0., 0.]);
    }

    #[test]
    fn a_long_list_asks_for_the_rows_around_what_shows() {
        let window = |count: usize, to: f64| {
            let keys: Vec<_> = (0..count).map(|i| format!("key{i}")).collect();
            let items = json!({"keys": keys, "columns": 8, "column_width": 9, "row_height": 12, "gap_x": 1, "gap_y": 1, "revision": 1, "first": 0, "last": 0});
            let tree = long_list("grid", [10., 10., 80., 70.], items);
            let page = Page::of(&tree, &offsets([("grid", [0., to])]));
            (page.views[0].window(), page.views[0].most[1])
        };
        assert_eq!(window(10_000, 0.), (Some([1, 56]), 1250. * 13. - 1. - 70.));
        for to in [21., 5000., 1e9] {
            let (Some([first, last]), _) = window(10_000, to) else { panic!() };
            assert!(first >= 1 && last <= 10_000 && last - first < 72, "{first} to {last}");
        }
        assert_eq!(window(10_000, 1e9).0.unwrap()[1], 10_000);
        assert_eq!(window(0, 0.), (None, 0.));
    }

    #[test]
    fn a_surface_is_scrolled_and_cut_by_whole_pixels() {
        let tree = screen(json!([list("rows", [10.1, 10.1, 30., 60.], json!([button("a", [0., 0., 20., 100.])]), json!({}))]));
        let whole = offsets([("rows", [0., 3.3333])]).on_pixels([1000, 501]);
        assert!((whole.of("rows")[1] * 5.01 - 17.).abs() < 1e-9);
        let cut = leaf(&Page::of(&tree, &whole), "a").cut_on([1000, 501]).unwrap();
        assert_eq!(cut, [101., 150., 401., 450.]);
    }

    #[test]
    fn only_a_view_that_was_there_before_moves() {
        let [none, still, moved] = [offsets([]), offsets([("l", [0., 0.])]), offsets([("l", [0., 1.])])];
        assert!(moved.moved_from(&still) && !still.moved_from(&still) && !moved.moved_from(&none) && !none.moved_from(&moved));
    }
}
