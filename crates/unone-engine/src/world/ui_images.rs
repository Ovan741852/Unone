//! Retained UI images in the world, and the budget of all.

use std::{collections::BTreeMap, sync::Arc};

use crate::ui::{
    MAX_ENCODED_REGISTRY_BYTES, MAX_ENCODED_RESOURCE_BYTES, UiImageBatchDefinition, UiImageBatchResource, UiTree, ui_contract,
};

#[derive(Debug, Clone, Default)]
pub(crate) struct UiImages {
    batches: BTreeMap<String, UiImageBatchResource>,
    revision: u64,
}

impl UiImages {
    /// What a UI tree's image nodes may name.
    pub(crate) fn all(&self) -> &BTreeMap<String, UiImageBatchResource> {
        &self.batches
    }

    pub(super) fn clear(&mut self) {
        self.batches.clear();
    }

    /// Adds or replaces a batch; the published `tree` must still be valid with it.
    pub(crate) fn define(&mut self, id: String, definition: UiImageBatchDefinition, tree: Option<&mut Arc<UiTree>>) -> Result<(), String> {
        if id.trim().is_empty() || id.len() > 1024 {
            return Err("UI_IMAGE_BATCH_ID: resource id must contain 1..1024 bytes and non-whitespace text".into());
        }
        definition.validate()?;
        if self.batches.get(&id).is_some_and(|r| r.definition() == &definition) {
            return Ok(());
        }
        let revision =
            self.revision.checked_add(1).filter(|v| *v <= 9_007_199_254_740_991).ok_or("UI_IMAGE_BATCH_REVISION: generation exhausted")?;
        let resource = UiImageBatchResource::new(revision, definition);
        let encoded_bytes = resource.encoded_json().get().len();
        if encoded_bytes > MAX_ENCODED_RESOURCE_BYTES {
            return Err(format!(
                "UI_IMAGE_BATCH_ENCODED_LIMIT: resource JSON uses {encoded_bytes} bytes, limit={MAX_ENCODED_RESOURCE_BYTES}; escaped strings count at their encoded size"
            ));
        }
        let mut candidate = self.batches.clone();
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
        self.batches = candidate;
        self.revision = revision;
        Ok(())
    }

    pub(crate) fn remove(&mut self, id: &str, tree: Option<&UiTree>) -> Result<bool, String> {
        if tree.is_some_and(|tree| tree.references_image_batch(id)) {
            return Err(format!("UI_IMAGE_BATCH_IN_USE: '{id}' is referenced by the published UI; replace the tree before removal"));
        }
        Ok(self.batches.remove(id).is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{UiImageQuad, UiRect, world::World};

    fn definition(count: usize) -> UiImageBatchDefinition {
        let bounds = UiRect { x: -5., y: -5., width: 10., height: 10. };
        UiImageBatchDefinition {
            bounds,
            quads: vec![
                UiImageQuad {
                    asset: "texture://tile".into(),
                    rect: bounds,
                    source: None,
                    opacity: None,
                    tint: None,
                    transform: None
                };
                count
            ],
        }
    }

    #[test]
    fn retired_generation_is_released_after_last_snapshot_and_scene_reset_keeps_revision_monotonic() {
        let mut world = World::default();
        world.ui_images.define("art".into(), definition(1), None).unwrap();
        let snapshot = world.snapshot();
        let weak = snapshot.ui_image_batches["art"].downgrade();
        let revision = snapshot.ui_image_batches["art"].revision();
        world.ui_images.remove("art", None).unwrap();
        assert!(weak.upgrade().is_some());
        drop(snapshot);
        assert!(weak.upgrade().is_none(), "Core retains no retired generation history");
        world.ui_images.define("art".into(), definition(1), None).unwrap();
        world.load_scene_data(crate::SceneFile::default()).unwrap();
        assert!(world.ui_images.all().is_empty());
        world.ui_images.define("art".into(), definition(1), None).unwrap();
        assert_eq!(world.ui_images.all()["art"].revision(), revision + 2);
    }

    #[test]
    fn aggregate_retained_quad_budget_rejects_the_whole_new_generation() {
        let mut world = World::default();
        let half = ui_contract().host_max_nodes / 2;
        world.ui_images.define("a".into(), definition(half), None).unwrap();
        world.ui_images.define("b".into(), definition(half), None).unwrap();
        let revision = world.ui_images.revision;
        assert!(world.ui_images.define("c".into(), definition(1), None).unwrap_err().contains("UI_IMAGE_BATCH_RESOURCE_LIMIT"));
        assert_eq!(world.ui_images.revision, revision);
        assert_eq!(world.ui_images.all().len(), 2);
    }

    #[test]
    fn encoded_escaping_budget_rejects_replacement_atomically_and_admits_the_exact_boundary() {
        let mut world = World::default();
        world.ui_images.define("art".into(), definition(1), None).unwrap();
        let before = world.ui_images.all()["art"].clone();
        // Each NUL is one raw UTF-8 byte but six JSON bytes. The existing raw
        // string budget alone therefore cannot establish a player wire bound.
        let mut oversized = definition(1);
        oversized.quads[0].asset = "texture://".to_owned() + &"\0".repeat(3 * 1024 * 1024);
        assert!(world.ui_images.define("art".into(), oversized, None).unwrap_err().contains("UI_IMAGE_BATCH_ENCODED_LIMIT"));
        assert_eq!(world.ui_images.all()["art"], before);
        assert_eq!(world.ui_images.revision, before.revision());

        let mut exact = definition(1);
        let empty_bytes = before.encoded_json().get().len();
        let padding = MAX_ENCODED_RESOURCE_BYTES - empty_bytes;
        exact.quads[0].asset.push_str(&"\0".repeat(padding / 6));
        exact.quads[0].asset.push_str(&"x".repeat(padding % 6));
        world.ui_images.define("art".into(), exact.clone(), None).unwrap();
        assert_eq!(world.ui_images.all()["art"].encoded_json().get().len(), MAX_ENCODED_RESOURCE_BYTES);
        let accepted = world.ui_images.all()["art"].clone();
        exact.quads[0].asset.push('x');
        assert!(world.ui_images.define("art".into(), exact, None).unwrap_err().contains("UI_IMAGE_BATCH_ENCODED_LIMIT"));
        assert_eq!(world.ui_images.all()["art"], accepted);
    }

    #[test]
    fn aggregate_encoded_budget_counts_cached_definitions_before_committing_a_new_resource() {
        let mut world = World::default();
        world.ui_images.define("seed".into(), definition(1), None).unwrap();
        let base = world.ui_images.all()["seed"].encoded_json().get().len();
        world.ui_images.remove("seed", None).unwrap();
        let padding = MAX_ENCODED_RESOURCE_BYTES - base;
        let mut exact = definition(1);
        exact.quads[0].asset.push_str(&"\0".repeat(padding / 6));
        exact.quads[0].asset.push_str(&"x".repeat(padding % 6));
        world.ui_images.define("a".into(), exact.clone(), None).unwrap();
        world.ui_images.define("b".into(), exact, None).unwrap();
        assert_eq!(world.ui_images.all().values().map(|r| r.encoded_json().get().len()).sum::<usize>(), MAX_ENCODED_REGISTRY_BYTES);
        let revision = world.ui_images.revision;
        assert!(world.ui_images.define("c".into(), definition(1), None).unwrap_err().contains("UI_IMAGE_BATCH_ENCODED_LIMIT"));
        assert_eq!(world.ui_images.revision, revision);
        assert_eq!(world.ui_images.all().len(), 2);
    }
}
