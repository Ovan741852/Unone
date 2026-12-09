//! `api.heightfield`: retained terrain height grids.
use super::namespace::{Arg, Namespace, Ungated};
use super::Value;

pub(super) fn heightfield(ns: &Namespace<'_, Ungated>) -> mlua::Result<()> {
    // None of these has ever refused inside a UI view.
    ns.change_allowed_in_view("set", |sim, (id, Shape(definition)): (String, Shape<crate::HeightfieldDefinition>)| {
        sim.world_mut().set_heightfield(id, definition).map_err(mlua::Error::RuntimeError)
    })?;
    ns.change_allowed_in_view("update", |sim, (id, Shape(patch)): (String, Shape<crate::HeightfieldPatch>)| {
        sim.world_mut().update_heightfield(&id, patch).map_err(mlua::Error::RuntimeError)
    })?;
    ns.change_allowed_in_view("remove", |sim, id: String| {
        sim.world_mut().remove_heightfield(&id).map_err(mlua::Error::RuntimeError)
    })
}

/// A definition or patch, read as JSON and then as `T`; a value that is not
/// a `T` is `HEIGHTFIELD_INVALID`.
struct Shape<T>(T);

impl<T: serde::de::DeserializeOwned + Send + 'static> Arg for Shape<T> {
    type Raw = Value;
    fn decode(value: Value) -> mlua::Result<Self> {
        let json = super::value::lua_value_to_json(value).map_err(mlua::Error::RuntimeError)?;
        serde_json::from_value(json)
            .map(Shape)
            .map_err(|error| mlua::Error::RuntimeError(format!("HEIGHTFIELD_INVALID: {error}")))
    }
}
