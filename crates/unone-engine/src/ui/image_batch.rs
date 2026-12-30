//! Immutable logical artwork resources. GPU batching and object lifetime belong
//! to the host; gameplay never receives a GPU buffer or material handle.
use super::image_quad::validate_local_rect;
use super::{UiBudget, UiImageQuad, UiNode, UiPublishError, UiRect, UiRejection, ui_contract};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    sync::{Arc, OnceLock},
};

/// The JSON of one resource, and of all a world keeps: what hosts receive.
pub(crate) const MAX_ENCODED_RESOURCE_BYTES: usize = 16 * 1024 * 1024;
pub(crate) const MAX_ENCODED_REGISTRY_BYTES: usize = 32 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct UiImageBatchDefinition {
    pub bounds: UiRect,
    pub quads: Vec<UiImageQuad>,
}

impl UiImageBatchDefinition {
    pub fn validate(&self) -> Result<(), String> {
        validate_local_rect(self.bounds)?;
        if self.quads.is_empty() {
            return Err("UI_IMAGE_BATCH_EMPTY: content requires at least one quad".into());
        }
        if self.quads.len() > ui_contract().host_max_nodes {
            return Err("UI_IMAGE_BATCH_RESOURCE_LIMIT: content exceeds the host quad budget".into());
        }
        if self.quads.iter().map(|q| q.asset.len()).sum::<usize>() > ui_contract().max_string_bytes {
            return Err("UI_STRING_LIMIT: image batch content exceeds the host string budget".into());
        }
        for (index, quad) in self.quads.iter().enumerate() {
            quad.validate_local(self.bounds).map_err(|e| format!("{e}; quad={index}"))?;
        }
        Ok(())
    }
}

#[derive(Debug)]
struct Generation {
    revision: u64,
    definition: UiImageBatchDefinition,
    asset_string_bytes: usize,
    encoded: OnceLock<Box<serde_json::value::RawValue>>,
}

/// Cheaply cloned, immutable Core-owned generation. Canonical snapshots retain
/// complete content even after replacement/removal in the live registry.
#[derive(Debug, Clone)]
pub struct UiImageBatchResource(Arc<Generation>);

impl UiImageBatchResource {
    /// To see in a test when the last holder of this generation lets go of it.
    #[cfg(test)]
    pub(crate) fn downgrade(&self) -> std::sync::Weak<impl Sized + use<>> {
        Arc::downgrade(&self.0)
    }

    /// Generation `revision` of a validated definition.
    pub(crate) fn new(revision: u64, definition: UiImageBatchDefinition) -> Self {
        let asset_string_bytes = definition.quads.iter().map(|q| q.asset.len()).sum();
        Self(Arc::new(Generation { revision, definition, asset_string_bytes, encoded: OnceLock::new() }))
    }
    pub fn revision(&self) -> u64 {
        self.0.revision
    }
    pub fn bounds(&self) -> UiRect {
        self.0.definition.bounds
    }
    pub fn quads(&self) -> &[UiImageQuad] {
        &self.0.definition.quads
    }
    pub fn encoded_json(&self) -> &serde_json::value::RawValue {
        #[derive(Serialize)]
        struct Wire<'a> {
            revision: u64,
            bounds: UiRect,
            quads: &'a [UiImageQuad],
        }
        self.0.encoded.get_or_init(|| {
            serde_json::value::to_raw_value(&Wire { revision: self.revision(), bounds: self.bounds(), quads: self.quads() })
                .expect("validated finite UI artwork")
        })
    }
    pub(crate) fn definition(&self) -> &UiImageBatchDefinition {
        &self.0.definition
    }
    pub(crate) fn asset_string_bytes(&self) -> usize {
        self.0.asset_string_bytes
    }
}

impl PartialEq for UiImageBatchResource {
    fn eq(&self, other: &Self) -> bool {
        self.revision() == other.revision() && self.0.definition == other.0.definition
    }
}

impl Serialize for UiImageBatchResource {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.encoded_json().serialize(s)
    }
}

pub(crate) type Resources = BTreeMap<String, UiImageBatchResource>;

pub(super) fn references(nodes: &[UiNode], id: &str) -> bool {
    nodes.iter().any(|n| matches!(n,UiNode::ImageBatch {content:Some(content),..} if content==id) || references(n.children(), id))
}

/// Whether `children`, whose strings take `string_bytes`, stay within the budget with what they show of `resources`.
/// Counts saturate like the capacity guard's: every instance adds its
/// content's quads and bytes again, which can exceed `usize` on 32-bit hosts.
pub(super) fn validate_resources(
    children: &[UiNode],
    string_bytes: usize,
    budget: Option<UiBudget>,
    resources: &Resources,
) -> Result<(), UiPublishError> {
    fn visit(nodes: &[UiNode], resources: &Resources, count: &mut usize, bytes: &mut usize) -> Result<(), String> {
        for node in nodes {
            *count = count.saturating_add(1);
            if let UiNode::ImageBatch { quads, content, transform, .. } = node {
                if let Some(id) = content {
                    let resource = resources.get(id).ok_or_else(|| format!("UI_IMAGE_BATCH_CONTENT: unknown content '{id}'"))?;
                    transform.unwrap_or_default().validate(resource.bounds())?;
                    *count = count.saturating_add(resource.quads().len());
                    *bytes = bytes.saturating_add(resource.asset_string_bytes());
                } else {
                    *count = count.saturating_add(quads.len());
                }
            }
            visit(node.children(), resources, count, bytes)?;
        }
        Ok(())
    }
    let (mut count, mut bytes) = (0, string_bytes);
    visit(children, resources, &mut count, &mut bytes)?;
    let limit = budget.map_or(ui_contract().default_max_nodes, |b| b.max_nodes);
    let rejection = |code, used, limit, message| UiRejection {
        code,
        frame: None,
        path: None,
        node: None,
        used: Some(used),
        limit: Some(limit),
        message,
    };
    if count > limit {
        return Err(rejection(
            "UI_NODE_LIMIT",
            count,
            limit,
            format!("UI_NODE_LIMIT: used={count}, limit={limit}; retained image quads count for every instance"),
        )
        .into());
    }
    if bytes > ui_contract().max_string_bytes {
        return Err(rejection(
            "UI_STRING_LIMIT",
            bytes,
            ui_contract().max_string_bytes,
            "UI_STRING_LIMIT: retained image instances exceed string budget".into(),
        )
        .into());
    }
    Ok(())
}

/// Shared children are copied only on the way to a count that changes.
pub(super) fn refresh_counts(children: &mut [UiNode], resources: &Resources) {
    fn stale(nodes: &[UiNode], resources: &Resources) -> bool {
        nodes.iter().any(|node| match node {
            UiNode::ImageBatch { content: Some(id), resource_quad_count, .. } => *resource_quad_count != resources[id].quads().len(),
            _ => stale(node.children(), resources),
        })
    }
    fn visit(nodes: &mut [UiNode], resources: &Resources) {
        for node in nodes {
            match node {
                UiNode::ImageBatch { content: Some(id), resource_quad_count, .. } => *resource_quad_count = resources[id].quads().len(),
                UiNode::Component { children, .. } | UiNode::ScrollView { children, .. } if stale(children, resources) => {
                    visit(Arc::<Vec<UiNode>>::make_mut(children), resources)
                }
                _ => {}
            }
        }
    }
    visit(children, resources);
}
