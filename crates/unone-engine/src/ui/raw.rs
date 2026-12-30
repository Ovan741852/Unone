//! The wire shape of a UI tree as scripts write it. Serde refuses unknown keys,
//! `refuse_null_fields` refuses null, and the `ui` schema is generated from
//! these types, so their names, fields and doc comments are part of the
//! contract.
use std::ops::{BitAnd, BitOr};

use serde::Deserialize;
use serde_json::Value;

use super::placement::{RawOffset, RawSize, UiViewport};
use super::{
    UiAnchor, UiBackgroundScope, UiBudget, UiFollow, UiImageFit, UiImageQuad, UiImageTransform, UiRect, UiScroll, UiSlice, UiSliderDrag,
    UiStyle,
};
#[cfg(feature = "ui")]
use super::{UiNode, placement::Scope};

/// Refuses a field set to null anywhere in the tree. Typed parsing would read
/// null as absent for an `Option` field and refuse it for any other, so this
/// runs first and treats every field alike: a field left out is unset. Nothing
/// legitimately writes a null field: a Luau table cannot hold nil, and the
/// engine serializes none. A null array item is left to the typed parse, which
/// refuses it.
pub(super) fn refuse_null_fields(value: &Value) -> Result<(), String> {
    if !has_null_field(value) {
        return Ok(());
    }
    Err(format!("UI_FIELD_NULL: {} is null; omit the field to leave it unset", null_field_path(value)))
}

/// Whether any object member, at any depth, is null. It keeps an explicit
/// stack because the tree's depth is only checked after it.
fn has_null_field(value: &Value) -> bool {
    let mut stack = vec![value];
    while let Some(value) = stack.pop() {
        match value {
            Value::Object(fields) => {
                for field in fields.values() {
                    if field.is_null() {
                        return true;
                    }
                    if field.is_object() || field.is_array() {
                        stack.push(field);
                    }
                }
            }
            Value::Array(items) => stack.extend(items.iter().filter(|item| item.is_object() || item.is_array())),
            _ => {}
        }
    }
    false
}

/// The first null field, depth first in the value's own key order, written
/// like capacity paths: `root.children[0].style.font_size`. Only runs once one
/// is known to exist.
fn null_field_path(root: &Value) -> String {
    enum Step<'a> {
        Root,
        Key(&'a str),
        Index(usize),
    }
    // Every value reached, with the entry of the value that holds it.
    let mut steps = vec![(0, Step::Root, root)];
    let mut stack = vec![0];
    while let Some(at) = stack.pop() {
        let value = steps[at].2;
        if value.is_null() && matches!(steps[at].1, Step::Key(_)) {
            let mut path = Vec::new();
            let mut entry = at;
            while entry != 0 {
                path.push(match steps[entry].1 {
                    Step::Key(key) => format!(".{key}"),
                    Step::Index(index) => format!("[{index}]"),
                    Step::Root => String::new(),
                });
                entry = steps[entry].0;
            }
            path.push("root".into());
            path.reverse();
            return path.concat();
        }
        let first = steps.len();
        match value {
            Value::Object(fields) => steps.extend(fields.iter().map(|(key, field)| (at, Step::Key(key), field))),
            Value::Array(items) => steps.extend(items.iter().enumerate().map(|(index, item)| (at, Step::Index(index), item))),
            _ => {}
        }
        stack.extend((first..steps.len()).rev());
    }
    "root".into()
}

#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub(crate) struct RawUiTree {
    pub(super) kind: String,
    pub(super) id: String,
    pub(super) node: String,
    pub(super) children: Vec<RawUiNode>,
    #[serde(default)]
    pub(super) budget: Option<UiBudget>,
}

#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub(super) struct RawUiNode {
    pub(super) kind: String,
    pub(super) id: String,
    /// Absolute placement in the design space. Use it when the layout is not
    /// edge relative, such as a ring laid out with trigonometry.
    #[serde(default)]
    pub(super) rect: Option<UiRect>,
    #[serde(default)]
    pub(super) viewport: Option<UiViewport>,
    /// Edge-relative placement, resolved by the engine against the host's real
    /// viewport shape so a screen keeps its proportions on any aspect.
    #[serde(default)]
    pub(super) anchor: Option<UiAnchor>,
    #[serde(default)]
    pub(super) follow: Option<UiFollow>,
    #[serde(default)]
    pub(super) pivot: Option<UiAnchor>,
    #[serde(default)]
    pub(super) offset: Option<RawOffset>,
    #[serde(default)]
    pub(super) size: Option<RawSize>,
    #[serde(default)]
    pub(super) text: Option<String>,
    #[serde(default)]
    pub(super) placeholder: Option<String>,
    #[serde(default)]
    pub(super) max_length: Option<u32>,
    #[serde(default)]
    pub(super) focused: Option<bool>,
    #[serde(default)]
    pub(super) enabled: Option<bool>,
    #[serde(default)]
    pub(super) action: Option<String>,
    #[serde(default)]
    pub(super) share_pointer: Option<bool>,
    #[serde(default)]
    pub(super) asset: Option<String>,
    #[serde(default)]
    pub(super) quads: Option<Vec<UiImageQuad>>,
    #[serde(default)]
    pub(super) content: Option<String>,
    #[serde(default)]
    pub(super) transform: Option<UiImageTransform>,
    #[serde(default)]
    pub(super) pixel_snap: Option<bool>,
    #[serde(default)]
    pub(super) fit: Option<UiImageFit>,
    #[serde(default)]
    pub(super) slice: Option<UiSlice>,
    #[serde(default)]
    pub(super) alt: Option<String>,
    #[serde(default)]
    pub(super) component: Option<String>,
    #[serde(default)]
    pub(super) children: Option<Vec<RawUiNode>>,
    #[serde(default)]
    pub(super) expanded: Option<bool>,
    #[serde(default)]
    pub(super) drag: Option<UiSliderDrag>,
    #[serde(default)]
    pub(super) scroll: Option<UiScroll>,
    #[serde(default)]
    pub(super) style: Option<UiStyle>,
    #[serde(default)]
    pub(super) background_for: Option<UiBackgroundScope>,
    #[serde(default)]
    pub(super) decorative_overlay: Option<bool>,
    /// A subtree an earlier publication checked, standing in for this node
    /// (`reuse`). Never read from a script's tree.
    #[cfg(feature = "ui")]
    #[serde(skip)]
    #[cfg_attr(feature = "dev-tools", schemars(skip))]
    pub(super) reused: Option<std::rc::Rc<dyn Standin>>,
}

/// A subtree that was checked before and stands in for its node.
#[cfg(feature = "ui")]
pub(super) trait Standin: std::fmt::Debug {
    /// The node, when it was checked for this aspect and place.
    fn node_at(&self, aspect: f64, scope: Scope) -> Option<&UiNode>;
}

impl RawUiNode {
    /// The stand-in for a reused subtree.
    #[cfg(feature = "ui")]
    pub(super) fn reused(checked: std::rc::Rc<dyn Standin>) -> Self {
        Self { reused: Some(checked), ..Self::default() }
    }

    /// Whether the node declares any part of an anchored placement.
    pub(super) fn uses_anchor_placement(&self) -> bool {
        self.anchor.is_some() || self.pivot.is_some() || self.offset.is_some() || self.size.is_some()
    }
}

/// A set of the node keys that only some kinds read. Each kind lists the ones
/// it reads in its `KindSpec::accepts`, and refuses any other one present.
/// Kind, id and the placement keys (rect, viewport, anchor, pivot, offset,
/// size) are not in it: every kind is placed (see `placement`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Fields(u32);

/// Declares the kind-specific keys in one list: each `field: NAME` pair is a
/// `Fields` member with a bit of its own and a term of `RawUiNode::fields`.
/// That destructure names every `RawUiNode` field without `..`, so a new key
/// does not compile until it is listed here (or among the placement keys).
macro_rules! kind_specific_keys {
    ($($field:ident: $name:ident),+ $(,)?) => {
        #[allow(non_camel_case_types, clippy::upper_case_acronyms)]
        #[repr(u32)]
        enum Bit { $($name),+ }
        const _: () = assert!([$(Bit::$name),+].len() <= u32::BITS as usize);

        impl Fields {
            $(pub(super) const $name: Self = Self(1 << Bit::$name as u32);)+

            /// Every member and its key, in the order of the list.
            pub(super) const KEYS: &'static [(Self, &'static str)] = &[$((Self::$name, stringify!($field))),+];
        }

        impl RawUiNode {
            /// Which kind-specific keys this node carries.
            pub(super) fn fields(&self) -> Fields {
                let Self {
                    kind: _, id: _, rect: _, viewport: _, anchor: _, pivot: _, offset: _, size: _,
                    #[cfg(feature = "ui")]
                    reused: _,
                    $($field),+
                } = self;
                Fields::NONE $(| Fields::$name.when($field.is_some()))+
            }
        }
    };
}

// The order is the order a kind's catch-all error lists the keys it accepts.
kind_specific_keys! {
    component: COMPONENT,
    children: CHILDREN,
    follow: FOLLOW,
    text: TEXT,
    placeholder: PLACEHOLDER,
    max_length: MAX_LENGTH,
    focused: FOCUSED,
    enabled: ENABLED,
    action: ACTION,
    share_pointer: SHARE_POINTER,
    expanded: EXPANDED,
    drag: DRAG,
    asset: ASSET,
    fit: FIT,
    slice: SLICE,
    alt: ALT,
    quads: QUADS,
    content: CONTENT,
    transform: TRANSFORM,
    pixel_snap: PIXEL_SNAP,
    scroll: SCROLL,
    style: STYLE,
    background_for: BACKGROUND_FOR,
    decorative_overlay: DECORATIVE_OVERLAY,
}

impl Fields {
    pub(super) const NONE: Self = Self(0);

    const fn when(self, present: bool) -> Self {
        if present { self } else { Self::NONE }
    }

    /// The keys of `self` that are not in `other`.
    pub(super) const fn without(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }

    pub(super) const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// The keys of the members of `self`, in the order of the list.
    pub(super) fn names(self) -> Vec<&'static str> {
        Self::KEYS.iter().filter(|(field, _)| !(*field & self).is_empty()).map(|(_, key)| *key).collect()
    }
}

impl BitOr for Fields {
    type Output = Self;
    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

impl BitAnd for Fields {
    type Output = Self;
    fn bitand(self, other: Self) -> Self {
        Self(self.0 & other.0)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::refuse_null_fields;
    use crate::ui::UiTree;

    fn screen(children: serde_json::Value) -> serde_json::Value {
        json!({"kind": "screen", "id": "s", "node": "s", "children": children})
    }

    fn text(id: &str) -> serde_json::Value {
        json!({"kind": "text", "id": id, "rect": {"x": 0, "y": 0, "width": 10, "height": 10}, "text": id})
    }

    #[test]
    fn a_null_field_is_refused_at_any_depth_and_named_by_its_path() {
        let refusal = |path: &str| format!("UI_FIELD_NULL: {path} is null; omit the field to leave it unset");
        let mut tree = screen(json!([text("a"), text("b")]));
        tree["children"][1]["style"] = json!(null);
        assert_eq!(UiTree::from_json(tree.clone()).unwrap_err(), refusal("root.children[1].style"));
        tree["children"][0]["style"] = json!({"font_size": null});
        assert_eq!(UiTree::from_json(tree).unwrap_err(), refusal("root.children[0].style.font_size"), "the first one is named");
        let mut tree = screen(json!([text("a")]));
        tree["budget"] = json!(null);
        assert_eq!(UiTree::from_json(tree).unwrap_err(), refusal("root.budget"));
        let quad = json!({"asset": "texture://a", "rect": {"x": 0, "y": 0, "width": 10, "height": 10}, "opacity": null});
        let batch = json!({"kind": "image_batch", "id": "art", "rect": {"x": 0, "y": 0, "width": 10, "height": 10}, "quads": [quad]});
        assert_eq!(UiTree::from_json(screen(json!([batch]))).unwrap_err(), refusal("root.children[0].quads[0].opacity"));
        // Every kind-specific key is refused the same way, those that once read null as absent included.
        for key in ["text", "action", "pixel_snap", "decorative_overlay", "children", "follow"] {
            let mut tree = screen(json!([text("a")]));
            tree["children"][0][key] = json!(null);
            assert_eq!(UiTree::from_json(tree).unwrap_err(), refusal(&format!("root.children[0].{key}")));
        }
    }

    #[test]
    fn null_items_are_left_to_their_field_and_paths_cross_arrays() {
        assert_eq!(refuse_null_fields(&json!({"tint": [1, null, 1], "keys": [null]})), Ok(()));
        let mut deep = json!({"a": null});
        // Parsed JSON nests at most 128 deep; dropping a deeper `Value` recurses.
        for _ in 0..100 {
            deep = json!({"a": [deep]});
        }
        let error = refuse_null_fields(&json!({"a": deep})).unwrap_err();
        assert!(error.starts_with("UI_FIELD_NULL: root.a.a[0].a[0]") && error.ends_with(".a is null; omit the field to leave it unset"));
    }
}
