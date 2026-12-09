//! Every node kind the parser knows, chosen by name in `Kind::named`, and in
//! `Kind::spec` what each one accepts, the kind-dependent shared rules, and
//! its parser.
//!
//! To add a key: declare it on `RawUiNode` (its doc comment becomes part of
//! the `ui` schema, so regenerate docs/ui.schema.json; an `Option` reads JSON
//! null as absent unless it uses `present_bool`), list it in
//! `kind_specific_keys!` in `raw.rs` (the compiler insists), add its `Fields`
//! member to `accepts` of the kinds that read it and to the wording of their
//! `refuse`, and read it in their parsers into their `UiNode` variants. Every
//! other kind refuses it with its catch-all error; add a rule in `parse` only
//! when the key deserves an error of its own.
//!
//! To add a kind:
//! - a `UiNode` variant with its serde name; the compiler then asks for its
//!   arms in the `UiNode` accessors, `check_following_children` and
//!   `layout`. Matches with a `_` arm compile as they are, so review the
//!   other matches on `UiNode` (`usage`, `background`, `layout`,
//!   `input_actions`, the native player) and the hosts that draw it;
//! - a `Kind` variant and its name in `Kind::named`; nothing checks that the
//!   name is there (a variant never named only warns as never constructed);
//! - its arm in `Kind::spec` (the compiler asks for it): `entry(..)`, or for
//!   a kind that needs a stage rect `KindSpec { stage_only, ..entry(..) }`
//!   as image_batch does;
//! - its parser. It runs after the shared rules and placement, and receives
//!   the rect and only keys the kind accepts.
//!
//! Error wording is hand-written and is not derived from `accepts`: the
//! shared rules in `parse` name the kinds they allow, and so does the
//! unsupported-kind error.
use super::follow::check_following_children;
use super::parse::{Parser, Scope, ensure_asset_id, ensure_non_empty};
use super::raw::{Fields, RawUiNode};
use super::{UiImageFit, UiNode, UiRect};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    InputRegion,
    TextInput,
    Text,
    Button,
    Slider,
    ComboBox,
    Image,
    ImageBatch,
    Panel,
    Component,
    ScrollView,
}

/// Reads a node of one kind; placement is already resolved into the rect.
type Parse = fn(RawUiNode, UiRect, &mut Parser<'_>, Scope) -> Result<UiNode, String>;

pub(super) struct KindSpec {
    /// The kind-specific keys this kind reads.
    pub(super) accepts: Fields,
    /// What a `style` on this kind must satisfy beyond `UiStyle::validate`.
    pub(super) style: StyleRule,
    /// For a kind that needs an explicit stage rect, the errors for the
    /// placements it refuses; None for a kind placed any way, anywhere.
    pub(super) stage_only: Option<StageOnly>,
    /// The error for any other kind-specific key, given the node id.
    pub(super) refuse: fn(&str) -> String,
    pub(super) parse: Parse,
}

/// The rule for a `style`, checked between placement and the kind's parser.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StyleRule {
    /// A container takes no style, refused before the style is validated.
    Refused,
    /// A kind that draws no text refuses typography fields (its error says
    /// the node has no text).
    NoTypography,
    /// Editable text cannot draw a shadow.
    NoShadow,
    /// Nothing beyond validation. A kind that does not accept style at all
    /// still refuses it afterwards, with its catch-all error.
    Validated,
}

/// The errors of a kind that needs an explicit stage rect, given the node id.
pub(super) struct StageOnly {
    /// For anchor, pivot, offset or size, checked before placement.
    pub(super) anchored: fn(&str) -> String,
    /// For a node inside scroll content, checked after placement.
    pub(super) in_scroll: fn(&str) -> String,
}

impl Kind {
    pub(super) fn named(name: &str) -> Option<Self> {
        Some(match name {
            "input_region" => Self::InputRegion,
            "text_input" => Self::TextInput,
            "text" => Self::Text,
            "button" => Self::Button,
            "slider" => Self::Slider,
            "combobox" => Self::ComboBox,
            "image" => Self::Image,
            "image_batch" => Self::ImageBatch,
            "panel" => Self::Panel,
            "component" => Self::Component,
            "scroll_view" => Self::ScrollView,
            _ => return None,
        })
    }

    pub(super) fn spec(self) -> KindSpec {
        fn entry(accepts: Fields, style: StyleRule, refuse: fn(&str) -> String, parse: Parse) -> KindSpec {
            KindSpec { accepts, style, stage_only: None, refuse, parse }
        }
        use {Fields as F, StyleRule::*};
        match self {
            Self::InputRegion => entry(F::ACTION, Validated,
                |id| format!("UI_INPUT_REGION_FIELDS: '{id}' accepts action and placement only"), input_region),
            Self::TextInput => entry(F::TEXT | F::STYLE | F::PLACEHOLDER | F::MAX_LENGTH | F::FOCUSED | F::ENABLED, NoShadow,
                |id| format!("UI_TEXT_INPUT_FIELDS: '{id}' accepts text, placeholder, max_length, focused, enabled, style and placement"), text_input),
            Self::Text => entry(F::TEXT | F::STYLE, Validated,
                |id| format!("ui.setRoot text node '{id}' only accepts text, optional style and placement"), text),
            Self::Button => entry(F::TEXT | F::ACTION | F::STYLE, Validated,
                |id| format!("ui.setRoot button node '{id}' only accepts text, action, optional style and placement"), button),
            Self::Slider => entry(F::TEXT | F::ACTION | F::STYLE | F::DRAG, Validated,
                |id| format!("ui.setRoot slider node '{id}' only accepts text, action, optional style, placement and combobox expanded"), slider),
            Self::ComboBox => entry(F::TEXT | F::ACTION | F::STYLE | F::EXPANDED, Validated,
                |id| format!("ui.setRoot combobox node '{id}' only accepts text, action, optional style, placement and combobox expanded"), combobox),
            Self::Image => entry(F::ASSET | F::FIT | F::ALT | F::STYLE | F::SLICE | F::BACKGROUND_FOR, NoTypography,
                |id| format!("ui.setRoot image node '{id}' only accepts asset, fit, alt, optional style, background_for and placement"), image),
            Self::ImageBatch => KindSpec {
                stage_only: Some(StageOnly {
                    anchored: |id| format!("UI_IMAGE_BATCH_PLACEMENT: '{id}' requires an explicit stage rect matching its absolute quad coordinates; anchors are not supported"),
                    in_scroll: |id| format!("UI_IMAGE_BATCH_SPACE: '{id}' requires stage coordinates; scroll content is not supported"),
                }),
                ..entry(F::QUADS | F::CONTENT | F::TRANSFORM | F::PIXEL_SNAP | F::DECORATIVE_OVERLAY | F::BACKGROUND_FOR, Validated,
                    |id| format!("UI_IMAGE_BATCH_FIELDS: '{id}' accepts rect, either quads or content, optional transform, pixel_snap and background_for only"), image_batch)
            },
            Self::Panel => entry(F::STYLE | F::BACKGROUND_FOR, NoTypography,
                |id| format!("ui.setRoot panel node '{id}' only accepts style, background_for and placement"), panel),
            Self::Component => entry(F::COMPONENT | F::CHILDREN | F::FOLLOW, Refused,
                |id| format!("ui.setRoot component node '{id}' only accepts component, children and placement"), component),
            Self::ScrollView => entry(F::CHILDREN | F::SCROLL, Refused,
                |id| format!("UI_SCROLL_FIELDS: '{id}' accepts placement, scroll and children only"), scroll_view),
        }
    }
}

fn input_region(raw: RawUiNode, rect: UiRect, _: &mut Parser<'_>, _: Scope) -> Result<UiNode, String> {
    let id = raw.id;
    let action=raw.action.ok_or_else(||format!("UI_INPUT_REGION_ACTION: '{id}' requires an action"))?;
    ensure_non_empty("input_region action", &action)?;
    Ok(UiNode::InputRegion{id,rect,action})
}

fn text_input(raw: RawUiNode, rect: UiRect, _: &mut Parser<'_>, _: Scope) -> Result<UiNode, String> {
    let id = raw.id;
    let text=raw.text.unwrap_or_default();
    let placeholder=raw.placeholder.unwrap_or_default();
    let max_length=raw.max_length.unwrap_or(1024);
    if id.len()>1024 || max_length==0 || max_length>16384 || text.len()>65536
        || placeholder.len()>65536 || text.contains(['\n','\r']) || placeholder.contains(['\n','\r']) {
        return Err(format!("UI_TEXT_INPUT_VALUE: '{id}' requires single-line text, max_length 1..16384 Unicode scalars and ID <=1024 UTF-8 bytes"));
    }
    // Hosts clamp edits to max_length; an authored value beyond it would
    // be silently truncated by the first edit instead of failing here.
    let length=text.chars().count();
    if length>max_length as usize {
        return Err(format!("UI_TEXT_INPUT_VALUE: '{id}' text has {length} Unicode scalars, more than max_length {max_length}"));
    }
    Ok(UiNode::TextInput {id,rect,text,placeholder,max_length,
        focused:raw.focused.unwrap_or(false),enabled:raw.enabled.unwrap_or(true),style:raw.style})
}

fn text(raw: RawUiNode, rect: UiRect, _: &mut Parser<'_>, _: Scope) -> Result<UiNode, String> {
    Ok(UiNode::Text {
        id: raw.id,
        rect,
        text: raw.text.unwrap_or_default(),
        style: raw.style,
    })
}

fn button(raw: RawUiNode, rect: UiRect, _: &mut Parser<'_>, _: Scope) -> Result<UiNode, String> {
    let id = raw.id;
    let action = raw.action.ok_or_else(|| {
        format!("ui.setRoot button node '{id}' requires a non-empty action")
    })?;
    ensure_non_empty("button action", &action)?;
    Ok(UiNode::Button {
        id,
        rect,
        text: raw.text.unwrap_or_default(),
        action,
        style: raw.style,
    })
}

/// Slider and combobox share their action rule and its wording.
fn widget_action(kind: &str, id: &str, action: Option<String>) -> Result<String, String> {
    let action = action.ok_or_else(|| {
        format!("ui.setRoot {kind} node '{id}' requires a non-empty action")
    })?;
    ensure_non_empty("widget action", &action)?;
    Ok(action)
}

fn slider(raw: RawUiNode, rect: UiRect, _: &mut Parser<'_>, _: Scope) -> Result<UiNode, String> {
    let id = raw.id;
    let action = widget_action("slider", &id, raw.action)?;
    if raw.drag.is_some() && id.len() > 1024 {
        return Err("UI_SLIDER_ID: interactive slider IDs must be at most 1024 UTF-8 bytes".into());
    }
    Ok(UiNode::Slider {
        id,
        rect,
        text: raw.text.unwrap_or_default(),
        action,
        drag: raw.drag,
        style: raw.style,
    })
}

fn combobox(raw: RawUiNode, rect: UiRect, _: &mut Parser<'_>, _: Scope) -> Result<UiNode, String> {
    let id = raw.id;
    let action = widget_action("combobox", &id, raw.action)?;
    Ok(UiNode::ComboBox {
        id,
        rect,
        text: raw.text.unwrap_or_default(),
        action,
        expanded: raw.expanded.unwrap_or(false),
        style: raw.style,
    })
}

fn image(raw: RawUiNode, rect: UiRect, _: &mut Parser<'_>, _: Scope) -> Result<UiNode, String> {
    let id = raw.id;
    let asset = raw
        .asset
        .ok_or_else(|| format!("ui.setRoot image node '{id}' requires an asset id"))?;
    ensure_asset_id(&asset)?;
    if let Some(slice) = raw.slice {
        slice
            .validate()
            .map_err(|e| format!("{e}; node={id}; asset={asset}"))?;
        if raw.fit.is_some_and(|fit| fit != UiImageFit::Stretch) {
            return Err(format!(
                "UI_SLICE_FIT_CONFLICT: node={id}; slice replaces contain/cover; omit fit or use stretch"
            ));
        }
    }
    Ok(UiNode::Image {
        id,
        rect,
        asset,
        fit: raw.fit.unwrap_or(if raw.slice.is_some() {
            UiImageFit::Stretch
        } else {
            UiImageFit::Contain
        }),
        slice: raw.slice,
        alt: raw.alt,
        style: raw.style,
        background_for: raw.background_for,
    })
}

/// Either retained `content` placed by an optional transform, or inline quads
/// in absolute stage coordinates.
fn image_batch(raw: RawUiNode, rect: UiRect, parser: &mut Parser<'_>, _: Scope) -> Result<UiNode, String> {
    if let Some(content)=raw.content {
        if raw.quads.is_some() { return Err(format!("UI_IMAGE_BATCH_CONTENT: '{}' must choose quads or content, not both",raw.id)); }
        let resource=parser.resources().get(&content).ok_or_else(||format!("UI_IMAGE_BATCH_CONTENT: unknown content '{content}'"))?;
        raw.transform.unwrap_or_default().validate(resource.bounds())?;
        if raw.pixel_snap==Some(true) && raw.transform.is_some_and(|t|t.b!=0. || t.c!=0.) {
            return Err("UI_IMAGE_BATCH_SNAP_TRANSFORM: pixel_snap requires an axis-aligned transform (b=c=0)".into());
        }
        return Ok(UiNode::ImageBatch {id:raw.id,rect,quads:Vec::new(),content:Some(content),transform:raw.transform,
            pixel_snap:raw.pixel_snap.unwrap_or(false),decorative_overlay:raw.decorative_overlay.unwrap_or(false),resource_quad_count:resource.quads().len(),background_for:raw.background_for});
    }
    if raw.transform.is_some() { return Err("UI_IMAGE_BATCH_TRANSFORM: transform requires retained content; inline quads keep absolute stage coordinates".into()); }
    let quads = raw.quads.ok_or_else(|| format!("UI_IMAGE_BATCH_QUADS: '{}' requires quads or retained content", raw.id))?;
    if quads.is_empty() {
        return Err(format!("UI_IMAGE_BATCH_EMPTY: '{}' requires at least one image quad", raw.id));
    }
    for (index, quad) in quads.iter().enumerate() {
        quad.validate(rect).map_err(|e| format!("{e}; batch={}; quad={index}", raw.id))?;
    }
    Ok(UiNode::ImageBatch { id: raw.id, rect, quads, content:None, transform:None, pixel_snap:raw.pixel_snap.unwrap_or(false),decorative_overlay:raw.decorative_overlay.unwrap_or(false),resource_quad_count:0, background_for: raw.background_for })
}

fn panel(raw: RawUiNode, rect: UiRect, _: &mut Parser<'_>, _: Scope) -> Result<UiNode, String> {
    Ok(UiNode::Panel { id: raw.id, rect, style: raw.style, background_for: raw.background_for })
}

fn component(raw: RawUiNode, rect: UiRect, parser: &mut Parser<'_>, scope: Scope) -> Result<UiNode, String> {
    let id = raw.id;
    let component = raw.component.ok_or_else(|| {
        format!("ui.setRoot component node '{id}' requires a component name")
    })?;
    ensure_non_empty("component name", &component)?;
    let follow = raw.follow;
    if let Some(follow) = &follow { follow.validate(&id)?; }
    let children = parser.nodes(raw.children.unwrap_or_default(), scope.child())?;
    if follow.is_some() {
        check_following_children(&children, &id)?;
    }
    Ok(UiNode::Component {
        id,
        rect,
        component,
        children,
        follow,
    })
}

fn scroll_view(raw: RawUiNode, rect: UiRect, parser: &mut Parser<'_>, scope: Scope) -> Result<UiNode, String> {
    let id = raw.id;
    let scroll = raw.scroll.ok_or_else(|| format!("UI_SCROLL_SPEC: '{id}' requires scroll"))?;
    scroll.validate(&id, rect, scope.local, raw.children.as_ref().map_or(0, Vec::len))?;
    let children = parser.nodes(raw.children.unwrap_or_default(), scope.scroll_content())?;
    Ok(UiNode::ScrollView { id, rect, scroll, children })
}
