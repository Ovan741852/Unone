//! 3D bodies: the solver runs, and entities stand where their bodies are.

use std::collections::BTreeMap;

use super::{EntityState, World};
use crate::values::Vec3;

impl World {
    pub(crate) fn step_bodies(&mut self, dt: f64) -> Result<(), String> {
        match &mut self.physics3d {
            Some(physics) => physics.step(dt, stand(&mut self.entities)),
            None => Ok(()),
        }
    }

    /// Puts every entity where its body is, without a step.
    pub(crate) fn place_bodies(&mut self) {
        if let Some(physics) = &self.physics3d {
            physics.sync(stand(&mut self.entities));
        }
    }

    /// Where a Transform3D entity stands.
    pub(crate) fn standing(&self, id: &str) -> Option<Vec3> {
        Some(self.entities.get(id)?.transform3d.as_ref()?.position)
    }
}

fn stand(entities: &mut BTreeMap<String, EntityState>) -> impl FnMut(&str, Vec3, Vec3) {
    |id, position, rotation| {
        if let Some(transform) = entities.get_mut(id).and_then(|entity| entity.transform3d.as_mut()) {
            transform.position = position;
            transform.rotation = rotation;
        }
    }
}
