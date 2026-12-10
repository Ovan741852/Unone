//! api.geometry3d: retained world-space meshes that the camera places on the GPU.
use super::namespace::{Arg, Namespace, Ungated};
use super::{Table, Value};
use crate::{MAX_GEOMETRY3D_INDICES, MAX_GEOMETRY3D_INSTANCES, MAX_GEOMETRY3D_VERTEX_BYTES, MAX_GEOMETRY3D_VERTICES};

fn error(message: impl std::fmt::Display) -> mlua::Error {
    mlua::Error::RuntimeError(format!("GEOMETRY3D_INVALID: {message}"))
}
fn json<T: serde::de::DeserializeOwned>(value: Value, what: &str) -> mlua::Result<T> {
    let json = super::value::lua_value_to_json(value).map_err(mlua::Error::RuntimeError)?;
    serde_json::from_value(json).map_err(|e| error(format!("{what}: {e}")))
}
fn transform(value: Value) -> mlua::Result<crate::Transform3DData> {
    match value {
        Value::Nil => Ok(crate::Transform3DData::default()),
        value => json(value, "transform"),
    }
}

pub(super) fn geometry3d(ns: &Namespace<'_, Ungated>) -> mlua::Result<()> {
    ns.change("set", |sim, (id, Content(content)): (String, Content)| {
        sim.world_mut().set_geometry3d(id, content).map_err(mlua::Error::RuntimeError)
    })?;
    ns.change("setTransform", |sim, (id, Transform(transform)): (String, Transform)| {
        sim.world_mut().set_geometry3d_transform(&id, transform).map_err(mlua::Error::RuntimeError)
    })?;
    ns.change("setTransforms", |sim, (id, Transforms(transforms)): (String, Transforms)| {
        sim.world_mut().set_geometry3d_transforms(&id, transforms).map_err(mlua::Error::RuntimeError)
    })?;
    ns.change("setVisible", |sim, (id, visible): (String, bool)| {
        sim.world_mut().set_geometry3d_visible(&id, visible).map_err(mlua::Error::RuntimeError)
    })?;
    ns.change("remove", |sim, id: String| sim.world_mut().remove_geometry3d(&id).map_err(mlua::Error::RuntimeError))
}

/// The mesh of `set`, read after its keys are checked.
struct Content(crate::Geometry3DContent);

impl Arg for Content {
    type Raw = Table;
    fn decode(t: Table) -> mlua::Result<Self> {
        super::reject_unknown_keys(&t, &["vertices", "indices", "texture", "transform", "material", "visible"], "geometry3d.set")?;
        let vertices: mlua::Buffer = t.get("vertices").map_err(|_| error("vertices buffer required"))?;
        let indices: mlua::Buffer = t.get("indices").map_err(|_| error("indices buffer required"))?;
        // Reject oversized buffers before copying them out of the VM.
        if vertices.len() > MAX_GEOMETRY3D_VERTEX_BYTES * MAX_GEOMETRY3D_VERTICES || indices.len() > 4 * MAX_GEOMETRY3D_INDICES {
            return Err(mlua::Error::RuntimeError("GEOMETRY3D_LIMIT: at most 262144 vertices and 1572864 indices per mesh".into()));
        }
        let texture = match t.get::<Value>("texture")? {
            Value::Nil => None,
            Value::String(s) => Some(s.to_str()?.to_owned()),
            _ => return Err(error("texture must be an asset ID string")),
        };
        let material = match t.get::<Value>("material")? {
            Value::Nil => Default::default(),
            value => json(value, "material")?,
        };
        let visible = match t.get::<Value>("visible")? {
            Value::Nil => true,
            Value::Boolean(visible) => visible,
            _ => return Err(error("visible must be a boolean")),
        };
        Ok(Content(crate::Geometry3DContent {
            texture,
            material,
            transform: transform(t.get("transform")?)?,
            visible,
            vertices: vertices.to_vec(),
            indices: indices.to_vec(),
        }))
    }
}

/// One transform; nil is the identity.
struct Transform(crate::Transform3DData);

impl Arg for Transform {
    type Raw = Value;
    fn decode(value: Value) -> mlua::Result<Self> {
        transform(value).map(Transform)
    }
}

/// The dense transform list of `setTransforms`.
struct Transforms(Vec<crate::Transform3DData>);

impl Arg for Transforms {
    type Raw = Table;
    fn decode(list: Table) -> mlua::Result<Self> {
        let count = list.raw_len();
        if count > MAX_GEOMETRY3D_INSTANCES {
            return Err(mlua::Error::RuntimeError("GEOMETRY3D_LIMIT: at most 4096 transforms per mesh".into()));
        }
        let mut transforms = Vec::with_capacity(count);
        for value in list.sequence_values::<Value>() {
            transforms.push(transform(value?)?);
        }
        if transforms.len() != count {
            return Err(error("transforms must be a dense array"));
        }
        Ok(Transforms(transforms))
    }
}
