//! Retained UI images in the world, and the budget of all.

use std::sync::Arc;

use super::World;
use crate::ui::{
    MAX_ENCODED_REGISTRY_BYTES, MAX_ENCODED_RESOURCE_BYTES, UiImageBatchDefinition, UiImageBatchResource, UiTree, ui_contract,
};

impl World {
    pub(crate) fn define_ui_image_batch(
        &mut self,
        id: String,
        definition: UiImageBatchDefinition,
        tree: Option<&mut Arc<UiTree>>,
    ) -> Result<(), String> {
        if id.trim().is_empty() || id.len() > 1024 {
            return Err("UI_IMAGE_BATCH_ID: resource id must contain 1..1024 bytes and non-whitespace text".into());
        }
        definition.validate()?;
        if self.ui_image_batches.get(&id).is_some_and(|r| r.definition() == &definition) {
            return Ok(());
        }
        let revision = self
            .ui_image_batch_revision
            .checked_add(1)
            .filter(|v| *v <= 9_007_199_254_740_991)
            .ok_or("UI_IMAGE_BATCH_REVISION: generation exhausted")?;
        let resource = UiImageBatchResource::new(revision, definition);
        let encoded_bytes = resource.encoded_json().get().len();
        if encoded_bytes > MAX_ENCODED_RESOURCE_BYTES {
            return Err(format!(
                "UI_IMAGE_BATCH_ENCODED_LIMIT: resource JSON uses {encoded_bytes} bytes, limit={MAX_ENCODED_RESOURCE_BYTES}; escaped strings count at their encoded size"
            ));
        }
        let mut candidate = self.ui_image_batches.clone();
        candidate.insert(id, resource);
        if candidate.len() > 256 || candidate.values().map(|r| r.quads().len()).sum::<usize>() > ui_contract().host_max_nodes {
            return Err("UI_IMAGE_BATCH_RESOURCE_LIMIT: registry allows at most 256 resources and host_max_nodes total quads".into());
        }
        let bytes = candidate.iter().map(|(id, r)| id.len() + r.asset_string_bytes()).sum::<usize>();
        if bytes > ui_contract().max_string_bytes {
            return Err("UI_STRING_LIMIT: retained image registry exceeds string budget".into());
        }
        let encoded_bytes = candidate.values().map(|r| r.encoded_json().get().len()).sum::<usize>();
        if encoded_bytes > MAX_ENCODED_REGISTRY_BYTES {
            return Err(format!(
                "UI_IMAGE_BATCH_ENCODED_LIMIT: registry JSON definitions use {encoded_bytes} bytes, limit={MAX_ENCODED_REGISTRY_BYTES}"
            ));
        }
        if let Some(tree) = tree {
            tree.validate_image_batch_resources(&candidate)?;
            Arc::make_mut(tree).refresh_image_batch_counts(&candidate);
        }
        self.ui_image_batches = candidate;
        self.ui_image_batch_revision = revision;
        Ok(())
    }

    pub(crate) fn remove_ui_image_batch(&mut self, id: &str, tree: Option<&UiTree>) -> Result<bool, String> {
        if tree.is_some_and(|tree| tree.references_image_batch(id)) {
            return Err(format!("UI_IMAGE_BATCH_IN_USE: '{id}' is referenced by the published UI; replace the tree before removal"));
        }
        Ok(self.ui_image_batches.remove(id).is_some())
    }
}
