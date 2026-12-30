//! Every node kind the parser knows, chosen by name in `Kind::named`, and in
//! `Kind::spec` what each one accepts, the kind-dependent shared rules, and
//! its parser.
//!
//! To add a key: declare it on `RawUiNode` (its doc comment becomes part of
//! the `ui` schema, so regenerate docs/ui.schema.json; JSON null never reaches
//! it, `refuse_null_fields` refuses a null field first), list it in
//! `kind_specific_keys!` in `raw.rs` (the compiler insists), add its `Fields`
//! member to `accepts` of the kinds that read it, and read it in their
//! parsers into their `UiNode` variants. Every other kind refuses it with its
//! catch-all error, which lists what that kind accepts; add a rule in `parse`
//! only when the key deserves an error of its own.
//!
//! To add a kind:
//! - a `UiNode` variant with its serde name; the compiler then asks for its
//!   arms in the `UiNode` accessors, `check_following_children` and
//!   `layout`. Matches with a `_` arm compile as they are, so review the
//!   other matches on `UiNode` (`usage`, `background`, `layout`,
//!   `input_actions`, the native player) and the hosts that draw it;
//! - a `Kind` variant, its name in `Kind::name` (the compiler asks for it)
//!   and the variant in `Kind::ALL`; nothing checks that it is there (a
//!   variant left out only warns as never constructed);
//! - its arm in `Kind::spec` (the compiler asks for it): `entry(..)`, or for
//!   a kind that needs a stage rect `KindSpec { stage_only, ..entry(..) }`
//!   as image_batch does;
//! - its parser. It runs after the shared rules and placement, and receives
//!   the rect and only keys the kind accepts.
//!
//! The catch-all error and the unsupported-kind error are derived from
//! `accepts` and `Kind::ALL`, so they cannot drift. The shared rules in
//! `parse` name the kinds they allow by hand.
use std::sync::Arc;

use super::super::follow::check_following_children;
use super::super::ids::{ensure_asset_id, ensure_non_empty};
use super::super::placement::Scope;
use super::super::raw::{Fields, RawUiNode};
use super::super::{UiImageFit, UiNode, UiRect};
use super::Parser;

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
    /// How the error for any other kind-specific key begins (`refusal`).
    pub(super) lead: Lead,
    pub(super) parse: Parse,
}

/// The start of a kind's catch-all error; the list of what it accepts follows.
#[derive(Debug, Clone, Copy)]
pub(super) enum Lead {
    /// `<code>: '<id>'`.
    Code(&'static str),
    /// `ui.setRoot <kind> node '<id>'`, for the kinds older than error codes.
    Uncoded,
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
    /// Every kind, in the order the unsupported-kind error lists them.
    pub(super) const ALL: [Self; 11] = [
        Self::Text,
        Self::Button,
        Self::Slider,
        Self::ComboBox,
        Self::Image,
        Self::ImageBatch,
        Self::Panel,
        Self::Component,
        Self::ScrollView,
        Self::InputRegion,
        Self::TextInput,
    ];

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::InputRegion => "input_region",
            Self::TextInput => "text_input",
            Self::Text => "text",
            Self::Button => "button",
            Self::Slider => "slider",
            Self::ComboBox => "combobox",
            Self::Image => "image",
            Self::ImageBatch => "image_batch",
            Self::Panel => "panel",
            Self::Component => "component",
            Self::ScrollView => "scroll_view",
        }
    }

    pub(super) fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.name() == name)
    }

    /// The error for a kind name the engine does not know; it lists every kind.
    pub(super) fn unsupported(id: &str, name: &str) -> String {
        let names: Vec<&str> = Self::ALL.iter().map(|kind| kind.name()).collect();
        format!("ui.setRoot node '{id}' has unsupported kind '{name}'; use {}", listed(&names, "or"))
    }

    /// The catch-all error for a kind-specific key this kind does not read. It
    /// lists exactly `accepts`, then how the kind is placed.
    pub(super) fn refusal(self, spec: &KindSpec, id: &str) -> String {
        let lead = match spec.lead {
            Lead::Code(code) => format!("{code}: '{id}'"),
            Lead::Uncoded => format!("ui.setRoot {} node '{id}'", self.name()),
        };
        let mut accepted = spec.accepts.names();
        accepted.push(if spec.stage_only.is_some() { "rect" } else { "placement" });
        format!("{lead} only accepts {}", listed(&accepted, "and"))
    }

    pub(super) fn spec(self) -> KindSpec {
        fn entry(accepts: Fields, style: StyleRule, lead: Lead, parse: Parse) -> KindSpec {
            KindSpec { accepts, style, stage_only: None, lead, parse }
        }
        use {Fields as F, Lead::*, StyleRule::*};
        match self {
            Self::InputRegion => entry(F::ACTION | F::SHARE_POINTER, Validated, Code("UI_INPUT_REGION_FIELDS"), input_region),
            Self::TextInput => entry(
                F::TEXT | F::STYLE | F::PLACEHOLDER | F::MAX_LENGTH | F::FOCUSED | F::ENABLED,
                NoShadow,
                Code("UI_TEXT_INPUT_FIELDS"),
                text_input,
            ),
            Self::Text => entry(F::TEXT | F::STYLE, Validated, Uncoded, text),
            Self::Button => entry(F::TEXT | F::ACTION | F::STYLE, Validated, Uncoded, button),
            Self::Slider => entry(F::TEXT | F::ACTION | F::STYLE | F::DRAG, Validated, Uncoded, slider),
            Self::ComboBox => entry(F::TEXT | F::ACTION | F::STYLE | F::EXPANDED, Validated, Uncoded, combobox),
            Self::Image => entry(F::ASSET | F::FIT | F::ALT | F::STYLE | F::SLICE | F::BACKGROUND_FOR, NoTypography, Uncoded, image),
            Self::ImageBatch => KindSpec {
                stage_only: Some(StageOnly {
                    anchored: |id| {
                        format!(
                            "UI_IMAGE_BATCH_PLACEMENT: '{id}' requires an explicit stage rect matching its absolute quad coordinates; anchors are not supported"
                        )
                    },
                    in_scroll: |id| format!("UI_IMAGE_BATCH_SPACE: '{id}' requires stage coordinates; scroll content is not supported"),
                }),
                ..entry(
                    F::QUADS | F::CONTENT | F::TRANSFORM | F::PIXEL_SNAP | F::DECORATIVE_OVERLAY | F::BACKGROUND_FOR,
                    Validated,
                    Code("UI_IMAGE_BATCH_FIELDS"),
                    image_batch,
                )
            },
            Self::Panel => entry(F::STYLE | F::BACKGROUND_FOR, NoTypography, Uncoded, panel),
            Self::Component => entry(F::COMPONENT | F::CHILDREN | F::FOLLOW, Refused, Uncoded, component),
            Self::ScrollView => entry(F::CHILDREN | F::SCROLL, Refused, Code("UI_SCROLL_FIELDS"), scroll_view),
        }
    }
}

/// `a`, `a <conjunction> b`, `a, b <conjunction> c`.
pub(super) fn listed(items: &[&str], conjunction: &str) -> String {
    match items.split_last() {
        None => String::new(),
        Some((last, [])) => (*last).to_string(),
        Some((last, rest)) => format!("{} {conjunction} {last}", rest.join(", ")),
    }
}

fn input_region(raw: RawUiNode, rect: UiRect, _: &mut Parser<'_>, _: Scope) -> Result<UiNode, String> {
    let id = raw.id;
    let action = raw.action.ok_or_else(|| format!("UI_INPUT_REGION_ACTION: '{id}' requires an action"))?;
    ensure_non_empty("input_region action", &action)?;
    Ok(UiNode::InputRegion { id, rect, action, share_pointer: raw.share_pointer.unwrap_or(false) })
}

fn text_input(raw: RawUiNode, rect: UiRect, _: &mut Parser<'_>, _: Scope) -> Result<UiNode, String> {
    let id = raw.id;
    let text = raw.text.unwrap_or_default();
    let placeholder = raw.placeholder.unwrap_or_default();
    let max_length = raw.max_length.unwrap_or(1024);
    if id.len() > 1024
        || max_length == 0
        || max_length > 16384
        || text.len() > 65536
        || placeholder.len() > 65536
        || text.contains(['\n', '\r'])
        || placeholder.contains(['\n', '\r'])
    {
        return Err(format!(
            "UI_TEXT_INPUT_VALUE: '{id}' requires single-line text, max_length 1..16384 Unicode scalars and ID <=1024 UTF-8 bytes"
        ));
    }
    // Hosts clamp edits to max_length; an authored value beyond it would
    // be silently truncated by the first edit instead of failing here.
    let length = text.chars().count();
    if length > max_length as usize {
        return Err(format!("UI_TEXT_INPUT_VALUE: '{id}' text has {length} Unicode scalars, more than max_length {max_length}"));
    }
    Ok(UiNode::TextInput {
        id,
        rect,
        text,
        placeholder,
        max_length,
        focused: raw.focused.unwrap_or(false),
        enabled: raw.enabled.unwrap_or(true),
        style: raw.style,
    })
}

fn text(raw: RawUiNode, rect: UiRect, _: &mut Parser<'_>, _: Scope) -> Result<UiNode, String> {
    Ok(UiNode::Text { id: raw.id, rect, text: raw.text.unwrap_or_default(), style: raw.style })
}

fn button(raw: RawUiNode, rect: UiRect, _: &mut Parser<'_>, _: Scope) -> Result<UiNode, String> {
    let id = raw.id;
    let action = raw.action.ok_or_else(|| format!("ui.setRoot button node '{id}' requires a non-empty action"))?;
    ensure_non_empty("button action", &action)?;
    Ok(UiNode::Button { id, rect, text: raw.text.unwrap_or_default(), action, style: raw.style })
}

/// Slider and combobox share their action rule and its wording.
fn widget_action(kind: &str, id: &str, action: Option<String>) -> Result<String, String> {
    let action = action.ok_or_else(|| format!("ui.setRoot {kind} node '{id}' requires a non-empty action"))?;
    ensure_non_empty("widget action", &action)?;
    Ok(action)
}

fn slider(raw: RawUiNode, rect: UiRect, _: &mut Parser<'_>, _: Scope) -> Result<UiNode, String> {
    let id = raw.id;
    let action = widget_action("slider", &id, raw.action)?;
    if raw.drag.is_some() && id.len() > 1024 {
        return Err("UI_SLIDER_ID: interactive slider IDs must be at most 1024 UTF-8 bytes".into());
    }
    Ok(UiNode::Slider { id, rect, text: raw.text.unwrap_or_default(), action, drag: raw.drag, style: raw.style })
}

fn combobox(raw: RawUiNode, rect: UiRect, _: &mut Parser<'_>, _: Scope) -> Result<UiNode, String> {
    let id = raw.id;
    let action = widget_action("combobox", &id, raw.action)?;
    Ok(UiNode::ComboBox { id, rect, text: raw.text.unwrap_or_default(), action, expanded: raw.expanded.unwrap_or(false), style: raw.style })
}

fn image(raw: RawUiNode, rect: UiRect, _: &mut Parser<'_>, _: Scope) -> Result<UiNode, String> {
    let id = raw.id;
    let asset = raw.asset.ok_or_else(|| format!("ui.setRoot image node '{id}' requires an asset id"))?;
    ensure_asset_id(&asset)?;
    if let Some(slice) = raw.slice {
        slice.validate().map_err(|e| format!("{e}; node={id}; asset={asset}"))?;
        if raw.fit.is_some_and(|fit| fit != UiImageFit::Stretch) {
            return Err(format!("UI_SLICE_FIT_CONFLICT: node={id}; slice replaces contain/cover; omit fit or use stretch"));
        }
    }
    Ok(UiNode::Image {
        id,
        rect,
        asset,
        fit: raw.fit.unwrap_or(if raw.slice.is_some() { UiImageFit::Stretch } else { UiImageFit::Contain }),
        slice: raw.slice,
        alt: raw.alt,
        style: raw.style,
        background_for: raw.background_for,
    })
}

/// Either retained `content` placed by an optional transform, or inline quads
/// in absolute stage coordinates.
fn image_batch(raw: RawUiNode, rect: UiRect, parser: &mut Parser<'_>, _: Scope) -> Result<UiNode, String> {
    if let Some(content) = raw.content {
        if raw.quads.is_some() {
            return Err(format!("UI_IMAGE_BATCH_CONTENT: '{}' must choose quads or content, not both", raw.id));
        }
        let resource = parser.resources().get(&content).ok_or_else(|| format!("UI_IMAGE_BATCH_CONTENT: unknown content '{content}'"))?;
        raw.transform.unwrap_or_default().validate(resource.bounds())?;
        if raw.pixel_snap == Some(true)
            && (raw.transform.is_some_and(|t| t.b != 0. || t.c != 0.) || resource.quads().iter().any(|q| q.transform.is_some()))
        {
            return Err("UI_IMAGE_BATCH_SNAP_TRANSFORM: pixel_snap requires an axis-aligned transform (b=c=0) and quads without one".into());
        }
        return Ok(UiNode::ImageBatch {
            id: raw.id,
            rect,
            quads: Vec::new(),
            content: Some(content),
            transform: raw.transform,
            pixel_snap: raw.pixel_snap.unwrap_or(false),
            decorative_overlay: raw.decorative_overlay.unwrap_or(false),
            resource_quad_count: resource.quads().len(),
            background_for: raw.background_for,
        });
    }
    if raw.pixel_snap == Some(true) && raw.quads.iter().flatten().any(|q| q.transform.is_some()) {
        return Err("UI_IMAGE_BATCH_SNAP_TRANSFORM: pixel_snap requires quads without a transform".into());
    }
    if raw.transform.is_some() {
        return Err("UI_IMAGE_BATCH_TRANSFORM: transform requires retained content; inline quads keep absolute stage coordinates".into());
    }
    let quads = raw.quads.ok_or_else(|| format!("UI_IMAGE_BATCH_QUADS: '{}' requires quads or retained content", raw.id))?;
    if quads.is_empty() {
        return Err(format!("UI_IMAGE_BATCH_EMPTY: '{}' requires at least one image quad", raw.id));
    }
    for (index, quad) in quads.iter().enumerate() {
        quad.validate(rect).map_err(|e| format!("{e}; batch={}; quad={index}", raw.id))?;
    }
    Ok(UiNode::ImageBatch {
        id: raw.id,
        rect,
        quads,
        content: None,
        transform: None,
        pixel_snap: raw.pixel_snap.unwrap_or(false),
        decorative_overlay: raw.decorative_overlay.unwrap_or(false),
        resource_quad_count: 0,
        background_for: raw.background_for,
    })
}

fn panel(raw: RawUiNode, rect: UiRect, _: &mut Parser<'_>, _: Scope) -> Result<UiNode, String> {
    Ok(UiNode::Panel { id: raw.id, rect, style: raw.style, background_for: raw.background_for })
}

fn component(raw: RawUiNode, rect: UiRect, parser: &mut Parser<'_>, scope: Scope) -> Result<UiNode, String> {
    let id = raw.id;
    let component = raw.component.ok_or_else(|| format!("ui.setRoot component node '{id}' requires a component name"))?;
    ensure_non_empty("component name", &component)?;
    let follow = raw.follow;
    if let Some(follow) = &follow {
        follow.validate(&id)?;
    }
    let children = parser.nodes(raw.children.unwrap_or_default(), scope.child())?;
    if follow.is_some() {
        check_following_children(&children, &id)?;
    }
    Ok(UiNode::Component { id, rect, component, children: Arc::new(children), follow })
}

fn scroll_view(raw: RawUiNode, rect: UiRect, parser: &mut Parser<'_>, scope: Scope) -> Result<UiNode, String> {
    let id = raw.id;
    let scroll = raw.scroll.ok_or_else(|| format!("UI_SCROLL_SPEC: '{id}' requires scroll"))?;
    scroll.validate(&id, rect, scope.local, raw.children.as_ref().map_or(0, Vec::len))?;
    let children = parser.nodes(raw.children.unwrap_or_default(), scope.scroll_content())?;
    Ok(UiNode::ScrollView { id, rect, scroll, children: Arc::new(children) })
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::ui::UiTree;

    fn rect() -> Value {
        json!({"x": 0, "y": 0, "width": 10, "height": 10})
    }

    /// A well-typed value for every kind-specific key.
    fn sample(key: &str) -> Value {
        match key {
            "component" => json!("card"),
            "children" => json!([]),
            "follow" => json!({"entity": "hero"}),
            "text" | "placeholder" | "action" | "alt" | "content" => json!("x"),
            "max_length" => json!(8),
            "focused" | "share_pointer" | "expanded" | "pixel_snap" | "decorative_overlay" => json!(false),
            "enabled" => json!(true),
            "drag" => json!({"track_rect": rect(), "hit_rect": rect()}),
            "asset" => json!("asset://image"),
            "fit" => json!("stretch"),
            "slice" => json!({"left": 1, "top": 1, "right": 1, "bottom": 1, "pixels_per_unit": 1}),
            "quads" => json!([{"asset": "texture://a", "rect": rect()}]),
            "transform" => json!({"a": 1, "b": 0, "c": 0, "d": 1, "tx": 0, "ty": 0}),
            "scroll" => json!({}),
            "style" => json!({"opacity": 0.5}),
            "background_for" => json!({"screen": true}),
            other => panic!("no sample for '{other}'"),
        }
    }

    /// The smallest node of `kind` that parses.
    fn node(kind: Kind) -> Value {
        let mut node = json!({"kind": kind.name(), "id": "n", "rect": rect()});
        let required: &[&str] = match kind {
            Kind::InputRegion | Kind::Button | Kind::Slider | Kind::ComboBox => &["action"],
            Kind::Image => &["asset"],
            Kind::ImageBatch => &["quads"],
            Kind::Component => &["component", "children"],
            Kind::ScrollView => &["scroll", "children"],
            Kind::TextInput | Kind::Text | Kind::Panel => &[],
        };
        for key in required {
            node[*key] = sample(key);
        }
        node
    }

    fn screen(node: Value) -> Value {
        json!({"kind": "screen", "id": "s", "node": "s", "children": [node]})
    }

    /// The words of an English list: `a, b and c` gives a, b, c.
    fn words<'a>(list: &'a str, conjunction: &str) -> Vec<&'a str> {
        list.split([',', ' ']).filter(|word| !word.is_empty() && *word != conjunction).collect()
    }

    #[test]
    fn every_kind_refuses_with_a_list_of_exactly_the_keys_it_accepts() {
        for kind in Kind::ALL {
            let name = kind.name();
            assert_eq!(Kind::named(name), Some(kind));
            UiTree::from_json(screen(node(kind))).unwrap_or_else(|error| panic!("{name}: {error}"));
            let spec = kind.spec();
            let refusal = kind.refusal(&spec, "n");
            let listed = words(refusal.split_once(" only accepts ").unwrap().1, "and");
            let placement = if spec.stage_only.is_some() { "rect" } else { "placement" };
            assert_eq!(listed.last(), Some(&placement), "{refusal}");
            assert_eq!(listed.len(), spec.accepts.names().len() + 1, "{refusal}");
            let mut caught = false;
            for &(field, key) in Fields::KEYS {
                let mut value = node(kind);
                value[key] = sample(key);
                let raw: RawUiNode = serde_json::from_value(value.clone()).unwrap();
                assert_eq!(raw.fields() & field, field, "the {key} sample is well typed");
                let accepted = !(spec.accepts & field).is_empty();
                assert_eq!(listed.contains(&key), accepted, "{name} lists {key} exactly when it accepts it: {refusal}");
                match UiTree::from_json(screen(value)) {
                    Err(error) if accepted => assert_ne!(error, refusal, "{name} refuses {key}, which it accepts"),
                    Err(error) => caught |= error == refusal,
                    Ok(_) => assert!(accepted, "{name} accepted {key}, which its spec does not"),
                }
            }
            assert!(caught, "no key reaches the catch-all of {name}");
        }
    }

    #[test]
    fn an_unknown_kind_lists_every_kind() {
        let error = UiTree::from_json(screen(json!({"kind": "label", "id": "n", "rect": rect()}))).unwrap_err();
        assert!(error.contains("has unsupported kind 'label'"), "{error}");
        let names: Vec<&str> = Kind::ALL.iter().map(|kind| kind.name()).collect();
        assert_eq!(words(error.split_once("; use ").unwrap().1, "or"), names);
        assert!(names.contains(&"input_region") && names.contains(&"text_input"));
    }

    #[test]
    fn lists_read_as_english() {
        assert_eq!(listed(&[], "and"), "");
        assert_eq!(listed(&["rect"], "and"), "rect");
        assert_eq!(listed(&["text", "placement"], "and"), "text and placement");
        assert_eq!(listed(&["a", "b", "c"], "or"), "a, b or c");
    }
}
