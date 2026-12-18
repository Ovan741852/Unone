//! Raw nodes to `UiNode`s. Every node goes through the same steps, in an
//! order that decides which error a node with several problems reports:
//!
//! 1. identity: component nesting depth, a non-empty id, no duplicate id;
//! 2. shared rules that run before placement (`SharedRules::before_placement`);
//! 3. placement: the node's rect in its containing space (`placement`);
//! 4. shared rules that run after placement (`SharedRules::after_placement`);
//! 5. the kind: an unknown kind is refused only now; then any kind-specific
//!    key the kind does not accept is refused with the kind's own error, and
//!    the kind's parser reads the rest (`kinds`).
//!
//! A key that only some kinds read is a `Fields` member, accepted by those
//! kinds' specs. Elsewhere it is refused by the kind's catch-all error in step
//! 5, or earlier by a shared rule of its own that names the key. Shared rules
//! that depend on the kind read it from the kind's spec; an unknown kind
//! accepts no kind-specific key and has no other rule.
use std::collections::BTreeSet;

use super::image_batch::Resources;
use super::kinds::{Kind, KindSpec, StyleRule, listed};
use super::placement::node_rect;
use super::raw::{Fields, RawUiNode};
use super::{UiNode, ui_contract};

/// Parses the nodes of one tree; ids are unique across the whole tree.
pub(super) struct Parser<'a> {
    aspect: f64,
    resources: &'a Resources,
    /// None when the caller proves ids unique itself (`reuse`).
    ids: Option<BTreeSet<String>>,
}

/// Where a node sits: its nesting depth (top-level nodes are 1) and whether
/// its coordinates are scroll content (local, top-left, y-down) or the stage.
#[derive(Debug, Clone, Copy)]
pub(super) struct Scope {
    pub(super) depth: usize,
    pub(super) local: bool,
}

impl Scope {
    pub(super) const TOP: Self = Self { depth: 1, local: false };

    /// A child of a component: one level deeper, in the same space.
    pub(super) fn child(self) -> Self {
        Self { depth: self.depth + 1, local: self.local }
    }

    /// A child of a scroll view: one level deeper, in local content space.
    pub(super) fn scroll_content(self) -> Self {
        Self { depth: self.depth + 1, local: true }
    }
}

impl<'a> Parser<'a> {
    pub(super) fn new(aspect: f64, resources: &'a Resources) -> Self {
        Self { aspect, resources, ids: Some(BTreeSet::new()) }
    }

    /// A parser for a tree that holds reused subtrees (`reuse`), which checks
    /// the uniqueness of ids across the tree itself.
    #[cfg(feature = "ui")]
    pub(super) fn reusing(aspect: f64, resources: &'a Resources) -> Self {
        Self { aspect, resources, ids: None }
    }

    /// Retained image batch contents, by id.
    pub(super) fn resources(&self) -> &'a Resources {
        self.resources
    }

    /// Parses sibling nodes in order; the first error wins.
    pub(super) fn nodes(&mut self, raws: Vec<RawUiNode>, scope: Scope) -> Result<Vec<UiNode>, String> {
        let mut nodes = Vec::with_capacity(raws.len());
        for raw in raws {
            nodes.push(self.node(raw, scope)?);
        }
        Ok(nodes)
    }

    fn node(&mut self, raw: RawUiNode, scope: Scope) -> Result<UiNode, String> {
        #[cfg(feature = "ui")]
        if let Some(checked) = &raw.reused {
            return checked.node_at(self.aspect, scope).cloned().ok_or_else(|| "a reused subtree does not fit its place".to_owned());
        }
        let kind = Kind::named(&raw.kind);
        let spec = kind.map(Kind::spec);
        self.claim_id(&raw, kind, scope.depth)?;
        let present = raw.fields();
        let rules = SharedRules { raw: &raw, present, spec: spec.as_ref() };
        rules.before_placement(scope.local)?;
        let rect = node_rect(&raw, kind == Some(Kind::ScrollView), self.aspect, scope.local)?;
        rules.after_placement(scope.local)?;
        let (Some(kind), Some(spec)) = (kind, spec) else {
            return Err(Kind::unsupported(&raw.id, &raw.kind));
        };
        if !present.without(spec.accepts).is_empty() {
            return Err(kind.refusal(&spec, &raw.id));
        }
        (spec.parse)(raw, rect, self, scope)
    }

    /// A component within the nesting limit, and an id that is non-empty and
    /// not yet used anywhere in the tree.
    fn claim_id(&mut self, raw: &RawUiNode, kind: Option<Kind>, depth: usize) -> Result<(), String> {
        if kind == Some(Kind::Component) && depth > ui_contract().max_component_depth {
            return Err(format!(
                "ui.setRoot node '{}' exceeds the maximum component nesting depth of {}",
                raw.id,
                ui_contract().max_component_depth
            ));
        }
        ensure_non_empty("node id", &raw.id)?;
        if let Some(ids) = &mut self.ids
            && !ids.insert(raw.id.clone())
        {
            return Err(format!("ui.setRoot node id '{}' is duplicated", raw.id));
        }
        Ok(())
    }
}

/// The rules every node passes before its kind's parser, for one node.
/// `spec` is None for a kind name the engine does not know.
struct SharedRules<'a> {
    raw: &'a RawUiNode,
    present: Fields,
    spec: Option<&'a KindSpec>,
}

impl SharedRules<'_> {
    /// Refuses any of `fields` present on a node whose kind does not accept it.
    fn only_where_accepted(&self, fields: Fields, error: impl FnOnce() -> String) -> Result<(), String> {
        let accepted = self.spec.map_or(Fields::NONE, |spec| spec.accepts);
        if (self.present & fields).without(accepted).is_empty() { Ok(()) } else { Err(error()) }
    }

    /// Each rule outranks the rules after it.
    fn before_placement(&self, local: bool) -> Result<(), String> {
        let raw = self.raw;
        let id = &raw.id;
        let batch_keys = Fields::QUADS | Fields::CONTENT | Fields::TRANSFORM | Fields::PIXEL_SNAP;
        self.only_where_accepted(batch_keys, || {
            format!(
                "UI_IMAGE_BATCH_KIND: '{id}' has kind '{}'; only image_batch nodes accept {}",
                raw.kind,
                listed(&batch_keys.names(), "and")
            )
        })?;
        if let Some(stage_only) = self.spec.and_then(|spec| spec.stage_only.as_ref())
            && raw.uses_anchor_placement()
        {
            return Err((stage_only.anchored)(id));
        }
        self.only_where_accepted(Fields::EXPANDED, || format!("ui.setRoot node '{id}' only supports expanded on combobox"))?;
        self.only_where_accepted(Fields::FOLLOW, || format!("UI_FOLLOW_KIND: '{id}' only a component can follow an entity"))?;
        self.only_where_accepted(Fields::DRAG, || format!("UI_SLIDER_DRAG_KIND: '{id}' only accepts drag on slider"))?;
        // Drag geometry is validated here, ahead of the rules below, rather
        // than in the slider parser: that is how its error has always ranked.
        if let Some(drag) = &raw.drag {
            drag.validate(local).map_err(|error| format!("{error}; node={id}"))?;
        }
        self.only_where_accepted(Fields::SLICE, || format!("UI_SLICE_INVALID: node '{id}' is not an image"))?;
        self.only_where_accepted(Fields::DECORATIVE_OVERLAY, || {
            format!("UI_OVERLAY_KIND: node '{id}' only supports decorative_overlay on non-interactive image_batch")
        })?;
        if raw.decorative_overlay == Some(true) && raw.background_for.is_some() {
            return Err(format!("UI_OVERLAY_CONFLICT: node '{id}' cannot declare both decorative_overlay and background_for"));
        }
        self.only_where_accepted(Fields::BACKGROUND_FOR, || {
            format!("UI_BACKGROUND_KIND: node '{id}' only supports background_for on image, image_batch or panel")
        })
    }

    /// Each rule outranks the rules after it.
    fn after_placement(&self, local: bool) -> Result<(), String> {
        let id = &self.raw.id;
        self.only_where_accepted(Fields::SCROLL, || format!("UI_SCROLL_KIND: '{id}' only accepts scroll on scroll_view"))?;
        self.style()?;
        self.only_where_accepted(Fields::PLACEHOLDER | Fields::MAX_LENGTH | Fields::FOCUSED | Fields::ENABLED, || {
            format!("UI_TEXT_INPUT_KIND: '{id}' accepts editing fields only on text_input")
        })?;
        if let Some(stage_only) = self.spec.and_then(|spec| spec.stage_only.as_ref())
            && local
        {
            return Err((stage_only.in_scroll)(id));
        }
        Ok(())
    }

    /// Styles are local to one leaf; see `StyleRule`. The style is validated
    /// here for every kind, ahead of the text-input rule.
    fn style(&self) -> Result<(), String> {
        let Some(style) = &self.raw.style else { return Ok(()) };
        let id = &self.raw.id;
        let rule = self.spec.map_or(StyleRule::Validated, |spec| spec.style);
        if rule == StyleRule::Refused {
            return Err(format!("UI_STYLE_INVALID: '{id}' is a container; apply style to its leaves or a panel (styles do not inherit)"));
        }
        style.validate().map_err(|error| format!("{error}; node={id}"))?;
        if rule == StyleRule::NoShadow && style.text_shadow.is_some() {
            return Err(format!("UI_TEXT_SHADOW_KIND: '{id}' is editable; shadow currently requires text, button, slider or combobox"));
        }
        if rule == StyleRule::NoTypography && style.has_text_fields() {
            return Err(format!("UI_STYLE_INVALID: '{id}' has no text; typography fields require text, button, slider or combobox"));
        }
        Ok(())
    }
}

pub(super) fn ensure_non_empty(label: &str, value: &str) -> Result<(), String> {
    if value.trim().is_empty() {
        return Err(format!("ui.setRoot {label} must not be empty"));
    }
    Ok(())
}

pub(super) fn ensure_asset_id(value: &str) -> Result<(), String> {
    ensure_non_empty("image asset", value)?;
    let Some((scheme, path)) = value.split_once("://") else {
        return Err("ui.setRoot image asset must be a stable id such as asset://ui/logo, not a project path or URL".to_string());
    };
    if scheme.is_empty()
        || !scheme.chars().all(|character| character.is_ascii_alphanumeric() || matches!(character, '+' | '-' | '.'))
        || path.trim().is_empty()
        || matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https" | "file" | "data")
    {
        return Err("ui.setRoot image asset must be a stable non-URL id such as asset://ui/logo".to_string());
    }
    Ok(())
}
