//! Where the leaves of a page lie, and what the pixels of one depend on. A leaf that only moves or fades keeps the
//! pixels it has: the GPU puts them where it is, as strong as it shows.
use std::collections::BTreeMap;

use unone_engine::{UiNode, UiRect};

pub(super) struct Live<'a> {
    /// Names the leaf's tile: its id, counted when ids repeat.
    pub(super) slot: String,
    pub(super) index: usize,
    pub(super) node: &'a UiNode,
    pub(super) origin: [i32; 2],
    pub(super) size: [u32; 2],
    /// The leaf's corner in surface pixels.
    pub(super) corner: [f64; 2],
    /// Cut off by the surface's edge, a leaf's pixels depend on where it lies. One in a list is painted beyond the edge
    /// too, as it is about to come in or has just gone out.
    whole: bool,
}

impl Live<'_> {
    /// Where the leaf's corner lies in its window.
    pub(super) fn inset(&self) -> [f64; 2] {
        [self.corner[0] - f64::from(self.origin[0]), self.corner[1] - f64::from(self.origin[1])]
    }

    /// The pixel a window goes to in which the leaf's corner lies at `inset`.
    pub(super) fn pixel(&self, inset: [f64; 2]) -> [f64; 2] {
        [(self.corner[0] - inset[0]).round(), (self.corner[1] - inset[1]).round()]
    }
}

/// A leaf the GPU has no picture of, how it looks, and how strongly it shows.
pub(super) struct Tiled<'a> {
    pub(super) leaf: Live<'a>,
    pub(super) look: Look,
    pub(super) strength: f64,
}

/// The leaves that cover pixels, in leaf order, with their windows in the surface. Each comes with whether it is in a list.
pub(super) fn live_leaves(leaves: Vec<(&UiNode, bool)>, [width, height]: [u32; 2]) -> Vec<Live<'_>> {
    let (fw, fh) = (f64::from(width), f64::from(height));
    let mut live = Vec::with_capacity(leaves.len());
    let mut seen: BTreeMap<&str, u32> = BTreeMap::new();
    for (index, (node, listed)) in leaves.into_iter().enumerate() {
        if matches!(node, UiNode::InputRegion { .. }) {
            continue;
        }
        let r = node.rect();
        let all = [r.x * fw / 100., (100. - r.y - r.height) * fh / 100., (r.x + r.width) * fw / 100., (100. - r.y) * fh / 100.];
        let all = [all[0].floor(), all[1].floor(), all[2].ceil(), all[3].ceil()];
        let seen_part = [all[0].clamp(0., fw), all[1].clamp(0., fh), all[2].clamp(0., fw), all[3].clamp(0., fh)];
        if seen_part[2] <= seen_part[0] || seen_part[3] <= seen_part[1] {
            continue;
        }
        let beyond = listed && !matches!(node, UiNode::ImageBatch { .. }) && all[2] - all[0] <= fw && all[3] - all[1] <= fh;
        let [x0, y0, x1, y1] = if beyond { all } else { seen_part };
        let n = seen.entry(node.id()).or_insert(0);
        *n += 1;
        let slot = if *n == 1 { node.id().to_string() } else { format!("{}\u{0}{n}", node.id()) };
        let corner = [r.x * fw / 100., (100. - r.y - r.height) * fh / 100.];
        let whole = beyond || corner[0] >= 0. && corner[1] >= 0. && corner[0] + r.width * fw / 100. <= fw && corner[1] + r.height * fh / 100. <= fh;
        live.push(Live { slot, index, node, origin: [x0 as i32, y0 as i32], size: [(x1 - x0) as u32, (y1 - y0) as u32], corner, whole });
    }
    live
}

/// What a leaf's pixels depend on: the leaf at full strength, without its place when it lies wholly on the surface, and
/// the surface's size.
#[derive(Clone, PartialEq)]
pub(super) struct Look {
    node: UiNode,
    surface: [u32; 2],
}

impl Look {
    /// The leaf's look, and how strongly it shows.
    pub(super) fn of(leaf: &Live, surface: [u32; 2]) -> (Self, f64) {
        let (mut node, strength) = at_full_strength(leaf.node);
        // A batch places its quads on the surface, not in its own box.
        if leaf.whole && !matches!(node, UiNode::ImageBatch { .. }) {
            let rect = node.rect_mut();
            // Moving a box leaves rounding dust in its size.
            *rect = UiRect { x: 0., y: 0., width: (rect.width * 1e6).round(), height: (rect.height * 1e6).round() };
        }
        (Self { node, surface }, strength)
    }

    /// Whether these are the words of `before` in another size.
    pub(super) fn is_resized(&self, before: &Look) -> bool {
        let [now, then] = [self, before].map(|look| match &look.node {
            UiNode::Text { text, style, .. } | UiNode::Button { text, style, .. } => Some((text, style.as_ref()?.font_size)),
            _ => None,
        });
        now.zip(then).is_some_and(|((text, size), (words, was))| text == words && size != was)
    }

    /// Whether it shows the picture `id`.
    pub(super) fn shows(&self, id: &str) -> bool {
        shows(&self.node, id)
    }
}

/// Whether the node shows the picture `id`.
pub(super) fn shows(node: &UiNode, id: &str) -> bool {
    match node {
        UiNode::Image { asset, .. } => asset == id,
        UiNode::ImageBatch { quads, .. } => quads.iter().any(|quad| quad.asset == id),
        _ => false,
    }
}

/// Whether a leaf is words, and at most their shadow, with no box behind or around them.
pub(super) fn bare_words(node: &UiNode) -> bool {
    matches!(node, UiNode::Text { .. } | UiNode::Button { .. }) && node.style().is_some_and(|style| {
        style.background.is_none_or(|colour| colour[3] == 0.) && style.border_width.is_none_or(|width| width == 0.)
    })
}

/// Whether a leaf is words with nothing behind or around them.
fn stands_alone(node: &UiNode) -> bool {
    bare_words(node) && node.style().is_some_and(|style| style.text_shadow.is_none())
}

/// `node` as it looks when it does not fade, and how strongly it shows. Words that stand alone fade with their colour
/// as well.
pub(super) fn at_full_strength(node: &UiNode) -> (UiNode, f64) {
    let mut node = node.clone();
    let alone = stands_alone(&node);
    let Some(style) = node.style_mut() else { return (node, 1.) };
    let mut strength = style.opacity.take().unwrap_or(1.);
    if alone && let Some(colour) = &mut style.color {
        strength *= std::mem::replace(&mut colour[3], 1.);
    }
    (node, strength)
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn look(leaf: Value) -> (Look, f64) {
        let tree = unone_engine::UiTree::from_json(json!({"kind": "screen", "id": "s", "node": "s", "children": [leaf]})).unwrap();
        let live = live_leaves(tree.children.iter().map(|node| (node, false)).collect(), [1000, 500]);
        Look::of(&live[0], [1000, 500])
    }

    #[test]
    fn a_row_at_the_edge_of_the_surface_is_painted_whole_and_one_larger_than_it_is_not() {
        let row = |y: f64, height: f64| {
            let leaf = json!({"kind": "panel", "id": "row", "rect": {"x": 0, "y": y, "width": 50, "height": height}, "style": {"background": [1, 1, 1, 1]}});
            unone_engine::UiTree::from_json(json!({"kind": "screen", "id": "s", "node": "s", "children": [leaf]})).unwrap()
        };
        let sees = |tree: &unone_engine::UiTree, listed| {
            let live = live_leaves(vec![(&tree.children[0], listed)], [1000, 500]);
            live.first().map(|leaf| (leaf.origin, leaf.size, Look::of(leaf, [1000, 500]).0))
        };
        let (inside, leaving) = (row(10., 20.), row(-15., 20.));
        let (at, size, look) = sees(&leaving, true).unwrap();
        assert_eq!((at, size), ([0, 475], [500, 100]));
        assert!(look == sees(&inside, true).unwrap().2);
        let (at, size, cut) = sees(&leaving, false).unwrap();
        assert_eq!((at, size), ([0, 475], [500, 25]));
        assert!(cut != look);
        assert_eq!(sees(&row(-15., 120.), true).unwrap().1, [500, 500], "no more than can be seen");
        assert!(sees(&row(-20., 20.), true).is_none());
    }

    fn words(x: f64, style: Value) -> (Look, f64) {
        look(json!({"kind": "text", "id": "w", "text": "12", "rect": {"x": x, "y": 10, "width": 10, "height": 10}, "style": style}))
    }

    #[test]
    fn words_that_move_or_fade_look_the_same_until_something_else_of_them_changes() {
        let (still, strength) = words(10., json!({"color": [1, 0.5, 0, 1], "font_size": 3}));
        assert_eq!(strength, 1.);
        let (faded, strength) = words(33.1, json!({"color": [1, 0.5, 0, 0.5], "font_size": 3, "opacity": 0.5}));
        assert!(still == faded);
        assert_eq!(strength, 0.25);
        for other in [json!({"color": [1, 0.6, 0, 1], "font_size": 3}), json!({"color": [1, 0.5, 0, 1], "font_size": 4})] {
            assert!(words(10., other).0 != still);
        }
        assert!(words(95., json!({"color": [1, 0.5, 0, 1], "font_size": 3})).0 != still, "cut off by the edge");
    }

    #[test]
    fn what_stands_behind_words_does_not_fade_with_their_colour() {
        for around in [json!({"background": [0, 0, 0, 1]}), json!({"border_width": 1}), json!({"text_shadow": {"offset_x": 0, "offset_y": 0.1, "color": [0, 0, 0, 1]}})] {
            let mut faded = around.clone();
            faded["color"] = json!([1, 1, 1, 0.5]);
            let mut full = around;
            full["color"] = json!([1, 1, 1, 1]);
            let ((faded, strength), (full, _)) = (words(10., faded), words(10., full));
            assert!(faded != full);
            assert_eq!(strength, 1.);
        }
    }

    #[test]
    fn a_look_knows_its_pictures() {
        let (image, _) = look(json!({"kind": "image", "id": "i", "asset": "asset://a", "fit": "stretch", "rect": {"x": 0, "y": 0, "width": 9, "height": 9}}));
        assert!(image.shows("asset://a") && !image.shows("asset://b"));
    }
}
