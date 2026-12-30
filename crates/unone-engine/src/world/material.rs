//! Named surface materials: the scene's, and those `api.material.set` adds.

use std::collections::BTreeMap;

use crate::material::{MAX_MATERIALS, Material};

#[derive(Debug, Clone, Default)]
pub(crate) struct Materials(BTreeMap<String, Material>);

impl Materials {
    /// The materials a checked scene declares.
    pub(super) fn of_scene(materials: BTreeMap<String, Material>) -> Self {
        Self(materials)
    }

    pub(crate) fn get(&self, name: &str) -> Option<&Material> {
        self.0.get(name)
    }

    /// Adds or replaces one.
    pub(crate) fn set(&mut self, name: String, material: Material) -> Result<(), String> {
        material.validate(&name)?;
        if !self.0.contains_key(&name) && self.0.len() >= MAX_MATERIALS {
            return Err(format!("at most {MAX_MATERIALS} materials"));
        }
        self.0.insert(name, material);
        Ok(())
    }

    pub(super) fn all(&self) -> &BTreeMap<String, Material> {
        &self.0
    }
}
