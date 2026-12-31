//! The published tree, and its construction from a script's JSON value: the
//! null and capacity guards, typed deserialization, then node parsing and the
//! checks that span the whole tree.
use std::collections::BTreeMap;

use serde::Serialize;

use super::background::validate_background_scopes;
use super::capacity::{check_capacity, requested_node_limit};
use super::ids::ensure_non_empty;
use super::parse::Parser;
use super::placement::Scope;
use super::raw::{RawUiTree, refuse_null_fields};
use super::{UI_REFERENCE_ASPECT, UiBudget, UiFollow, UiImageBatchResource, UiNode, UiPublishError, UiRepair, UiUsage};
use super::{follow, image_batch, usage};

#[derive(Debug, Clone, Serialize)]
pub struct UiTree {
    #[serde(skip)]
    pub(crate) viewport_aspect: f64,
    #[serde(skip)]
    pub(crate) string_bytes: usize,
    /// Which `setRoot` publication built this tree, or 0 when anything else
    /// built or edited it. Not part of the tree's value.
    #[serde(skip)]
    pub(crate) publication: u64,
    pub kind: String,
    pub id: String,
    pub node: String,
    pub children: Vec<UiNode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub budget: Option<UiBudget>,
}

impl PartialEq for UiTree {
    fn eq(&self, other: &Self) -> bool {
        self.viewport_aspect == other.viewport_aspect
            && self.kind == other.kind
            && self.id == other.id
            && self.node == other.node
            && self.children == other.children
            && self.budget == other.budget
    }
}

impl UiTree {
    /// Validate the UI representation the engine understands.
    ///
    /// Ordinary stage nodes use the design-space contract. Components preserve
    /// their containing coordinate space and introduce no layout. ScrollView is
    /// the explicit exception: its content uses non-negative local top-left
    /// coordinates, while its viewport uses the containing space.
    pub fn from_json(value: serde_json::Value) -> Result<Self, String> {
        Self::from_json_for_viewport(value, UI_REFERENCE_ASPECT)
    }

    /// The tree with every following component moved to where `point` projects its
    /// followed point (stage units, y up), or left out when `point` returns None.
    pub fn resolve_follow(&self, point: impl Fn(&UiFollow) -> Option<(f64, f64)>) -> Self {
        Self { children: follow::resolve(&self.children, point), ..self.clone() }
    }

    /// Whether any component follows an entity.
    pub fn has_follow(&self) -> bool {
        follow::any_follow(&self.children)
    }

    pub fn references_image_batch(&self, id: &str) -> bool {
        image_batch::references(&self.children, id)
    }

    pub(crate) fn validate_image_batch_resources(&self, resources: &image_batch::Resources) -> Result<(), UiPublishError> {
        image_batch::validate_resources(&self.children, self.string_bytes, self.budget, resources)
    }

    pub(crate) fn refresh_image_batch_counts(&mut self, resources: &image_batch::Resources) {
        image_batch::refresh_counts(&mut self.children, resources);
    }

    pub fn usage(&self) -> UiUsage {
        usage::of(&self.children, self.budget)
    }

    /// Validate a UI tree against the viewport the host actually has.
    ///
    /// Absolute rects are unchanged. Anchored nodes are resolved here, in the
    /// engine, so every host receives the same plain rects and layout has one
    /// implementation that tests can pin.
    pub fn from_json_for_viewport(value: serde_json::Value, viewport_aspect: f64) -> Result<Self, String> {
        Self::from_json_for_viewport_with_resources(value, viewport_aspect, &BTreeMap::new())
    }

    pub fn from_json_for_viewport_with_resources(
        value: serde_json::Value,
        viewport_aspect: f64,
        resources: &BTreeMap<String, UiImageBatchResource>,
    ) -> Result<Self, String> {
        Self::try_from_json_for_viewport_with_resources(value, viewport_aspect, resources).map_err(String::from)
    }

    /// Like `from_json_for_viewport_with_resources`, but keeps a capacity
    /// rejection apart from a malformed tree so a publisher can decide whether
    /// to keep its previous screen.
    pub fn try_from_json_for_viewport_with_resources(
        value: serde_json::Value,
        viewport_aspect: f64,
        resources: &BTreeMap<String, UiImageBatchResource>,
    ) -> Result<Self, UiPublishError> {
        Self::built(value, viewport_aspect, resources, false).map(|(tree, _)| tree)
    }

    /// Like `try_from_json_for_viewport_with_resources`, but a node that cannot
    /// be accepted is mended or left out and named, and the rest is published.
    /// A screen of which nothing is left is refused as before.
    pub fn mended_from_json(
        value: serde_json::Value,
        viewport_aspect: f64,
        resources: &BTreeMap<String, UiImageBatchResource>,
    ) -> Result<(Self, Vec<UiRepair>), UiPublishError> {
        Self::built(value, viewport_aspect, resources, true)
    }

    fn built(
        value: serde_json::Value,
        viewport_aspect: f64,
        resources: &BTreeMap<String, UiImageBatchResource>,
        mend: bool,
    ) -> Result<(Self, Vec<UiRepair>), UiPublishError> {
        let aspect = checked_aspect(viewport_aspect)?;
        refuse_empty_screen(&value)?;
        refuse_null_fields(&value)?;
        let limit = requested_node_limit(&value)?;
        let bytes = check_capacity(&value, limit)?;
        let raw: RawUiTree =
            serde_json::from_value(value).map_err(|error| format!("ui.setRoot expects a valid UI tree object: {error}"))?;
        if raw.kind != "screen" {
            return Err(format!("ui.setRoot root kind must be 'screen', got '{}'", raw.kind).into());
        }
        ensure_non_empty("root id", &raw.id)?;
        ensure_non_empty("root node", &raw.node)?;
        let mut parser = if mend { Parser::mending(aspect, resources) } else { Parser::new(aspect, resources) };
        let children = parser.nodes(raw.children, Scope::TOP)?;
        let mut repairs = parser.into_repairs();
        if children.is_empty() && !repairs.is_empty() {
            return Err(repairs.swap_remove(0).message.into());
        }
        validate_background_scopes(&children, &mut Vec::new(), false)?;

        let tree = Self {
            viewport_aspect: aspect,
            string_bytes: bytes,
            publication: 0,
            kind: raw.kind,
            id: raw.id,
            node: raw.node,
            children,
            budget: raw.budget,
        };
        tree.validate_image_batch_resources(resources)?;
        Ok((tree, repairs))
    }
}

pub(super) fn checked_aspect(viewport_aspect: f64) -> Result<f64, String> {
    if viewport_aspect.is_finite() && viewport_aspect > 0.0 {
        Ok(viewport_aspect)
    } else {
        Err(format!("viewport aspect must be a positive finite ratio, got {viewport_aspect}"))
    }
}

/// A screen is itself a node that holds the page; one without children
/// is refused on purpose, not a blank page to support. Name the rule
/// before serde reports an empty Luau table as "invalid type: map".
fn refuse_empty_screen(value: &serde_json::Value) -> Result<(), String> {
    if value.get("children").is_some_and(|children| {
        children.as_array().is_some_and(Vec::is_empty) || children.as_object().is_some_and(serde_json::Map::is_empty)
    }) {
        return Err(format!(
            "UI_SCREEN_EMPTY: screen '{}' has no children; a screen is itself a node that holds the page, so give it at least one child node (for example a title text or a background panel)",
            value["id"].as_str().unwrap_or("?"),
        ));
    }
    Ok(())
}
