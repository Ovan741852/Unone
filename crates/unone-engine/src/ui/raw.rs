//! The wire shape of a UI tree as scripts write it. Serde refuses unknown keys
//! and the `ui` schema is generated from these types, so their names, fields
//! and doc comments are part of the contract.
use std::ops::{BitAnd, BitOr};

use serde::Deserialize;

use super::placement::{RawOffset, RawSize, UiViewport};
use super::{
    UiAnchor, UiBackgroundScope, UiBudget, UiFollow, UiImageFit, UiImageQuad, UiImageTransform,
    UiRect, UiScroll, UiSlice, UiSliderDrag, UiStyle,
};

/// Reads a bool key so that an explicit JSON null is refused: with
/// `#[serde(default)]` alone, an `Option` reads null as an absent key.
fn present_bool<'de,D:serde::Deserializer<'de>>(deserializer:D)->Result<Option<bool>,D::Error> {
    bool::deserialize(deserializer).map(Some)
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

#[derive(Debug, Deserialize)]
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
    pub(super) asset: Option<String>,
    #[serde(default)]
    pub(super) quads: Option<Vec<UiImageQuad>>,
    #[serde(default)]
    pub(super) content: Option<String>,
    #[serde(default)]
    pub(super) transform: Option<UiImageTransform>,
    #[serde(default,deserialize_with="present_bool")]
    #[cfg_attr(feature = "dev-tools", schemars(with = "bool"))]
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
    #[serde(default, deserialize_with = "present_bool")]
    #[cfg_attr(feature="dev-tools", schemars(with="bool"))]
    pub(super) decorative_overlay: Option<bool>,
}

impl RawUiNode {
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
        }

        impl RawUiNode {
            /// Which kind-specific keys this node carries.
            pub(super) fn fields(&self) -> Fields {
                let Self { kind: _, id: _, rect: _, viewport: _, anchor: _, pivot: _, offset: _, size: _, $($field),+ } = self;
                Fields::NONE $(| Fields::$name.when($field.is_some()))+
            }
        }
    };
}

kind_specific_keys! {
    follow: FOLLOW,
    text: TEXT,
    placeholder: PLACEHOLDER,
    max_length: MAX_LENGTH,
    focused: FOCUSED,
    enabled: ENABLED,
    action: ACTION,
    asset: ASSET,
    quads: QUADS,
    content: CONTENT,
    transform: TRANSFORM,
    pixel_snap: PIXEL_SNAP,
    fit: FIT,
    slice: SLICE,
    alt: ALT,
    component: COMPONENT,
    children: CHILDREN,
    expanded: EXPANDED,
    drag: DRAG,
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
