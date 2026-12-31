//! The node types of a published tree and their accessors.
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::{UiImageQuad, UiImageTransform, UiRect, UiScroll, UiSlice, UiSliderDrag, UiStyle};

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(tag = "kind")]
pub enum UiNode {
    /// Nonvisual action/capture leaf using ordinary button boundaries and lifetime.
    #[serde(rename = "input_region")]
    InputRegion {
        id: String,
        rect: UiRect,
        action: String,
        /// The press that this leaf captures also moves the game's pointer.
        #[serde(skip_serializing_if = "is_false")]
        share_pointer: bool,
    },
    #[serde(rename = "text_input")]
    TextInput {
        id: String,
        rect: UiRect,
        text: String,
        placeholder: String,
        max_length: u32,
        focused: bool,
        enabled: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        style: Option<UiStyle>,
    },
    #[serde(rename = "text")]
    Text {
        id: String,
        rect: UiRect,
        text: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        style: Option<UiStyle>,
    },
    #[serde(rename = "button")]
    Button {
        id: String,
        rect: UiRect,
        text: String,
        action: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        style: Option<UiStyle>,
    },
    /// A host-rendered texture. The asset field is a stable asset id, not a
    /// project-relative path; the host resolves the id through the verified
    /// asset bundle and decides whether SVG is decoded directly or via a
    /// derived texture.
    #[serde(rename = "image")]
    Image {
        id: String,
        rect: UiRect,
        asset: String,
        fit: UiImageFit,
        #[serde(skip_serializing_if = "Option::is_none")]
        slice: Option<UiSlice>,
        /// Optional accessibility/inspection text. Hosts may use it as the
        /// image alt text; Core does not interpret or localize it.
        #[serde(skip_serializing_if = "Option::is_none")]
        alt: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        style: Option<UiStyle>,
        #[serde(skip_serializing_if = "Option::is_none")]
        background_for: Option<UiBackgroundScope>,
    },
    /// Ordered, non-interactive artwork in stage coordinates. Quads are budgeted
    /// individually, while layout inspects this explicit composite's bounds.
    #[serde(rename = "image_batch")]
    ImageBatch {
        id: String,
        rect: UiRect,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        quads: Vec<UiImageQuad>,
        #[serde(skip_serializing_if = "Option::is_none")]
        content: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        transform: Option<UiImageTransform>,
        /// Presentation-only edge rounding in physical framebuffer pixels.
        #[serde(skip_serializing_if = "is_false")]
        pixel_snap: bool,
        /// Explicit non-interactive transient artwork; preserves authored draw order.
        #[serde(skip_serializing_if = "is_false")]
        decorative_overlay: bool,
        #[serde(skip)]
        resource_quad_count: usize,
        #[serde(skip_serializing_if = "Option::is_none")]
        background_for: Option<UiBackgroundScope>,
    },
    /// A semantic slider input. Official models declare `drag` geometry so
    /// hosts capture gestures and report normalized ratios through input.
    /// Leaves without drag retain the legacy project-owned pointer path.
    /// Artwork and value formatting remain reusable component concerns.
    #[serde(rename = "slider")]
    Slider {
        id: String,
        rect: UiRect,
        text: String,
        action: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        drag: Option<UiSliderDrag>,
        #[serde(skip_serializing_if = "Option::is_none")]
        style: Option<UiStyle>,
    },
    /// A skinnable selection field. Hosts route the whole rect to `action`;
    /// selected text and expanded state remain controlled by the UI author.
    /// Put field/value/arrow/popup visuals beside it in a reusable component.
    #[serde(rename = "combobox")]
    ComboBox {
        id: String,
        rect: UiRect,
        text: String,
        action: String,
        expanded: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        style: Option<UiStyle>,
    },
    /// A decorative box with no input, text, image, or child ownership.
    #[serde(rename = "panel")]
    Panel {
        id: String,
        rect: UiRect,
        #[serde(skip_serializing_if = "Option::is_none")]
        style: Option<UiStyle>,
        #[serde(skip_serializing_if = "Option::is_none")]
        background_for: Option<UiBackgroundScope>,
    },
    /// A reusable semantic component instance. Core owns the tree boundary and
    /// validates its children, while the host decides how the component is
    /// styled. Children retain the same screen design space as the existing
    /// flat nodes, so adding nesting does not introduce a second layout system.
    /// Children are shared: a publication that reuses an unchanged subtree
    /// holds the same allocation, and an edit copies only what it changes.
    #[serde(rename = "component")]
    Component {
        id: String,
        rect: UiRect,
        component: String,
        children: Arc<Vec<UiNode>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        follow: Option<UiFollow>,
    },
    #[serde(rename = "scroll_view")]
    ScrollView { id: String, rect: UiRect, scroll: UiScroll, children: Arc<Vec<UiNode>> },
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum UiImageFit {
    #[default]
    Contain,
    Cover,
    Stretch,
}

impl UiNode {
    pub fn id(&self) -> &str {
        match self {
            Self::InputRegion { id, .. }
            | Self::TextInput { id, .. }
            | Self::Text { id, .. }
            | Self::Button { id, .. }
            | Self::Image { id, .. }
            | Self::ImageBatch { id, .. }
            | Self::Slider { id, .. }
            | Self::ComboBox { id, .. }
            | Self::Panel { id, .. }
            | Self::Component { id, .. }
            | Self::ScrollView { id, .. } => id,
        }
    }

    pub fn rect(&self) -> &UiRect {
        match self {
            Self::InputRegion { rect, .. }
            | Self::TextInput { rect, .. }
            | Self::Text { rect, .. }
            | Self::Button { rect, .. }
            | Self::Image { rect, .. }
            | Self::ImageBatch { rect, .. }
            | Self::Slider { rect, .. }
            | Self::ComboBox { rect, .. }
            | Self::Panel { rect, .. }
            | Self::Component { rect, .. }
            | Self::ScrollView { rect, .. } => rect,
        }
    }

    pub fn rect_mut(&mut self) -> &mut UiRect {
        match self {
            Self::InputRegion { rect, .. }
            | Self::TextInput { rect, .. }
            | Self::Text { rect, .. }
            | Self::Button { rect, .. }
            | Self::Image { rect, .. }
            | Self::ImageBatch { rect, .. }
            | Self::Slider { rect, .. }
            | Self::ComboBox { rect, .. }
            | Self::Panel { rect, .. }
            | Self::Component { rect, .. }
            | Self::ScrollView { rect, .. } => rect,
        }
    }

    pub fn text_mut(&mut self) -> Option<&mut String> {
        match self {
            Self::TextInput { text, .. }
            | Self::Text { text, .. }
            | Self::Button { text, .. }
            | Self::Slider { text, .. }
            | Self::ComboBox { text, .. } => Some(text),
            Self::InputRegion { .. }
            | Self::Image { .. }
            | Self::ImageBatch { .. }
            | Self::Panel { .. }
            | Self::Component { .. }
            | Self::ScrollView { .. } => None,
        }
    }

    pub fn style(&self) -> Option<&UiStyle> {
        match self {
            Self::TextInput { style, .. }
            | Self::Text { style, .. }
            | Self::Button { style, .. }
            | Self::Image { style, .. }
            | Self::Slider { style, .. }
            | Self::ComboBox { style, .. }
            | Self::Panel { style, .. } => style.as_ref(),
            Self::InputRegion { .. } | Self::ImageBatch { .. } | Self::Component { .. } | Self::ScrollView { .. } => None,
        }
    }

    pub fn style_mut(&mut self) -> Option<&mut UiStyle> {
        match self {
            Self::TextInput { style, .. }
            | Self::Text { style, .. }
            | Self::Button { style, .. }
            | Self::Image { style, .. }
            | Self::Slider { style, .. }
            | Self::ComboBox { style, .. }
            | Self::Panel { style, .. } => style.as_mut(),
            Self::InputRegion { .. } | Self::ImageBatch { .. } | Self::Component { .. } | Self::ScrollView { .. } => None,
        }
    }

    pub fn decorative_overlay(&self) -> bool {
        matches!(self, Self::ImageBatch { decorative_overlay: true, .. })
    }

    pub fn background_for(&self) -> Option<&UiBackgroundScope> {
        match self {
            Self::Image { background_for, .. } | Self::ImageBatch { background_for, .. } | Self::Panel { background_for, .. } => {
                background_for.as_ref()
            }
            _ => None,
        }
    }

    pub fn children(&self) -> &[UiNode] {
        match self {
            Self::Component { children, .. } | Self::ScrollView { children, .. } => children.as_slice(),
            _ => &[],
        }
    }

    /// Whether this node carries the same content as `other`, its children
    /// left out: they are compared on their own.
    pub fn same_own_content(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::Component { id, rect, component, follow, children: _ },
                Self::Component { id: other_id, rect: other_rect, component: other_component, follow: other_follow, children: _ },
            ) => id == other_id && rect == other_rect && component == other_component && follow == other_follow,
            (
                Self::ScrollView { id, rect, scroll, children: _ },
                Self::ScrollView { id: other_id, rect: other_rect, scroll: other_scroll, children: _ },
            ) => id == other_id && rect == other_rect && scroll == other_scroll,
            (Self::Component { .. } | Self::ScrollView { .. }, _) | (_, Self::Component { .. } | Self::ScrollView { .. }) => false,
            // Every other kind is a leaf.
            _ => self == other,
        }
    }

    /// The node with `id` here or below, for an edit. Only the children on
    /// the way to it are copied out of a shared subtree.
    pub fn find_mut(&mut self, id: &str) -> Option<&mut Self> {
        if self.id() == id {
            return Some(self);
        }
        if let Self::Component { children, .. } | Self::ScrollView { children, .. } = self {
            let index = children.iter().position(|child| child.contains(id))?;
            return Arc::make_mut(children)[index].find_mut(id);
        }
        None
    }

    /// Whether this node or one below it has `id`.
    pub fn contains(&self, id: &str) -> bool {
        self.id() == id || self.children().iter().any(|child| child.contains(id))
    }

    pub fn leaf_nodes<'a>(&'a self, output: &mut Vec<&'a Self>) {
        match self {
            Self::Component { children, .. } => {
                for child in children.iter() {
                    child.leaf_nodes(output);
                }
            }
            // Legacy render/layout backends must not mistake local content for
            // stage coordinates. The scroll viewport is an explicit capability.
            Self::ScrollView { .. } => output.push(self),
            _ => output.push(self),
        }
    }
}

impl UiNode {
    /// Moves this node and everything it draws by (dx, dy) stage units: its rect,
    /// an image batch's quads and retained transform, and every descendant.
    pub fn translate(&mut self, dx: f64, dy: f64) {
        match self {
            Self::InputRegion { rect, .. }
            | Self::TextInput { rect, .. }
            | Self::Text { rect, .. }
            | Self::Button { rect, .. }
            | Self::Image { rect, .. }
            | Self::Slider { rect, .. }
            | Self::ComboBox { rect, .. }
            | Self::Panel { rect, .. }
            | Self::ScrollView { rect, .. } => {
                rect.x += dx;
                rect.y += dy;
            }
            Self::ImageBatch { rect, quads, transform, .. } => {
                rect.x += dx;
                rect.y += dy;
                for quad in quads {
                    if let Some(transform) = &mut quad.transform {
                        transform.tx += dx;
                        transform.ty += dy;
                    } else {
                        quad.rect.x += dx;
                        quad.rect.y += dy;
                    }
                }
                if let Some(transform) = transform {
                    transform.tx += dx;
                    transform.ty += dy;
                }
            }
            Self::Component { rect, children, .. } => {
                rect.x += dx;
                rect.y += dy;
                for child in Arc::make_mut(children) {
                    child.translate(dx, dy);
                }
            }
        }
    }
}

/// Explicit decorative ownership for overlap diagnostics. This declares intent;
/// it does not change coordinates, paint order, input or component styles.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(untagged, deny_unknown_fields)]
pub enum UiBackgroundScope {
    Screen {
        #[serde(deserialize_with = "background_screen_true", serialize_with = "serialize_background_screen")]
        #[cfg_attr(feature = "dev-tools", schemars(schema_with = "background_screen_schema"))]
        screen: bool,
    },
    Component {
        component: String,
    },
}

fn background_screen_true<'de, D: serde::Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    if bool::deserialize(d)? { Ok(true) } else { Err(serde::de::Error::custom("background_for.screen must be true")) }
}

fn serialize_background_screen<S: serde::Serializer>(value: &bool, serializer: S) -> Result<S::Ok, S::Error> {
    if *value { serializer.serialize_bool(true) } else { Err(serde::ser::Error::custom("background_for.screen must be true")) }
}

#[cfg(feature = "dev-tools")]
fn background_screen_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({"type": "boolean", "const": true})
}

/// A component that follows an entity, such as a name plate over a walking person.
/// The component and its descendants are authored as if the followed point (the
/// entity's position plus `x`, `y` world units) were at the stage centre (50, 50);
/// hosts move the whole subtree by the point's projected offset from the centre
/// each frame, so the game republishes nothing while the entity or camera moves.
/// A missing entity hides the subtree. It cannot hold interactive nodes or another
/// follow. Previews and checks inspect it where it is drawn
/// (`WorldSnapshot::presented_ui`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct UiFollow {
    pub entity: String,
    #[serde(default)]
    pub x: f64,
    #[serde(default)]
    pub y: f64,
}

impl UiFollow {
    pub(super) fn validate(&self, id: &str) -> Result<(), String> {
        if self.entity.is_empty() || self.entity.len() > 256 {
            return Err(format!("UI_FOLLOW_ENTITY: '{id}' needs an entity id of 1..256 bytes"));
        }
        if !self.x.is_finite() || !self.y.is_finite() {
            return Err(format!("UI_FOLLOW_OFFSET: '{id}' needs finite x and y"));
        }
        Ok(())
    }
}
