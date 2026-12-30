//! `api.material`: add, replace or read the scene's surface materials
//! (ADR 0055, docs/materials.md). Materials are engine state, so replays and
//! every host shade the same surfaces.
use super::Value;
use super::namespace::{Arg, Namespace, Ungated};
use crate::lua::value::ObservationJson;

fn invalid(error: String) -> mlua::Error {
    mlua::Error::RuntimeError(format!("MATERIAL_INVALID: {error}"))
}

pub(super) fn material(ns: &Namespace<'_, Ungated>) -> mlua::Result<()> {
    ns.change("set", |sim, (name, Surface(material)): (String, Surface)| {
        material.validate(&name).map_err(invalid)?;
        let mut world = sim.world_mut();
        if !world.materials.contains_key(&name) && world.materials.len() >= crate::material::MAX_MATERIALS {
            return Err(invalid(format!("at most {} materials", crate::material::MAX_MATERIALS)));
        }
        world.materials.insert(name, material);
        Ok(())
    })?;
    ns.read("get", |sim, name: String| match sim.world().materials.get(&name) {
        None => Ok(None),
        Some(material) => Ok(Some(ObservationJson(serde_json::to_value(material).map_err(mlua::Error::external)?))),
    })
}

/// A material as `set` takes it, before it is checked against its name.
struct Surface(crate::Material);

impl Arg for Surface {
    type Raw = Value;
    fn decode(value: Value) -> mlua::Result<Self> {
        let json = crate::lua::value::lua_value_to_json(value).map_err(invalid)?;
        serde_json::from_value(json).map(Surface).map_err(|error| invalid(error.to_string()))
    }
}
