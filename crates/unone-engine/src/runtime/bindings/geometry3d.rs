//! api.geometry3d: retained world-space meshes that the camera places on the GPU.
use super::namespace::{Arg, Args, Decode, Integer, Namespace, Ungated};
use super::{Table, Value};
use crate::{
    GEOMETRY3D_INSTANCE_BYTES, MAX_GEOMETRY3D_INDICES, MAX_GEOMETRY3D_INSTANCES, MAX_GEOMETRY3D_LEVELS, MAX_GEOMETRY3D_VERTEX_BYTES,
    MAX_GEOMETRY3D_VERTICES,
};

fn error(message: impl std::fmt::Display) -> mlua::Error {
    mlua::Error::RuntimeError(format!("GEOMETRY3D_INVALID: {message}"))
}
fn json<T: serde::de::DeserializeOwned>(value: Value, what: &str) -> mlua::Result<T> {
    let json = crate::lua::value::lua_value_to_json(value).map_err(mlua::Error::RuntimeError)?;
    serde_json::from_value(json).map_err(|e| error(format!("{what}: {e}")))
}
fn transform(value: Value) -> mlua::Result<crate::Transform3DData> {
    match value {
        Value::Nil => Ok(crate::Transform3DData::default()),
        value => json(value, "transform"),
    }
}

pub(super) fn geometry3d(ns: &Namespace<'_, Ungated>) -> mlua::Result<()> {
    ns.change("set", |sim, (id, Content(mut content, vertices, said)): (String, Content)| {
        let mut world = sim.world_mut();
        world.shader_materials.complete(&mut content.material, said);
        content.vertices =
            vertices.exact(world.shader_materials.mesh_vertex_bytes(&content.material).map_err(mlua::Error::RuntimeError)?)?;
        world.set_mesh(id, content).map_err(mlua::Error::RuntimeError)
    })?;
    ns.change("setTransform", |sim, (id, Transform(transform)): (String, Transform)| {
        sim.world_mut().meshes.set_transform(&id, transform).map_err(mlua::Error::RuntimeError)
    })?;
    ns.change("setTransforms", |sim, (id, Transforms(transforms), colors): (String, Transforms, Option<Colors>)| {
        let colors = colors.map(|Colors(colors)| colors).unwrap_or_default();
        sim.world_mut().meshes.set_transforms(&id, transforms, colors).map_err(mlua::Error::RuntimeError)
    })?;
    ns.change("setInstances", |sim, Packed { id, bytes }: Packed| {
        sim.world_mut().meshes.set_instances(&id, bytes).map_err(mlua::Error::RuntimeError)
    })?;
    ns.change("setVisible", |sim, (id, visible): (String, bool)| {
        sim.world_mut().meshes.set_visible(&id, visible).map_err(mlua::Error::RuntimeError)
    })?;
    ns.change("setBounds", |sim, (id, bounds): (String, Option<Bounds>)| {
        sim.world_mut().meshes.set_bounds(&id, bounds.map(|Bounds(bounds)| bounds)).map_err(mlua::Error::RuntimeError)
    })?;
    ns.change("setBatch", |sim, (id, batch): (String, Option<String>)| {
        sim.world_mut().set_mesh_batch(&id, batch).map_err(mlua::Error::RuntimeError)
    })?;
    ns.change("setLevels", |sim, (id, levels): (String, Option<Levels>)| {
        let levels = levels.map(|Levels(levels)| levels).unwrap_or_default();
        sim.world_mut().meshes.set_levels(&id, levels).map_err(mlua::Error::RuntimeError)
    })?;
    ns.change("remove", |sim, id: String| sim.world_mut().meshes.remove(&id).map_err(mlua::Error::RuntimeError))
}

/// The mesh of `set`, read after its keys are checked, its vertices, and which of blend and sides the script said.
struct Content(crate::Geometry3DContent, Vertices, crate::ShaderLook);

/// The vertex bytes read from the VM. With `vertex_count` only the first part is read: as
/// many bytes as that many vertices can take, since a shader material's attributes, and
/// so the exact vertex size, are known only to the world; `exact` cuts them to size there.
struct Vertices {
    bytes: Vec<u8>,
    count: Option<usize>,
    /// The length of the game's buffer.
    held: usize,
}

impl Vertices {
    fn read(buffer: mlua::Buffer, count: Option<usize>, material: &crate::Geometry3DMaterial) -> mlua::Result<Self> {
        let held = buffer.len();
        let Some(count) = count else { return Ok(Vertices { bytes: buffer.to_vec(), count, held }) };
        let largest = match (material.billboard, &material.shader) {
            (crate::Geometry3DBillboard::Screen, _) => crate::GEOMETRY3D_BILLBOARD_VERTEX_BYTES,
            (_, None) => crate::GEOMETRY3D_VERTEX_BYTES,
            (_, Some(_)) => MAX_GEOMETRY3D_VERTEX_BYTES,
        };
        Ok(Vertices { bytes: prefix(buffer, (count * largest).min(held))?, count: Some(count), held })
    }

    fn exact(mut self, stride: usize) -> mlua::Result<Vec<u8>> {
        let Some(count) = self.count else { return Ok(self.bytes) };
        let bytes = count * stride;
        if bytes > self.held {
            return Err(error(format!(
                "vertex_count {count} needs {bytes} bytes of {stride}-byte vertices; the vertices buffer holds {}",
                self.held
            )));
        }
        self.bytes.truncate(bytes);
        Ok(self.bytes)
    }
}

/// The first `bytes` of a buffer, without copying the rest out of the VM.
fn prefix(buffer: mlua::Buffer, bytes: usize) -> mlua::Result<Vec<u8>> {
    let mut out = vec![0; bytes];
    std::io::Read::read_exact(&mut buffer.cursor(), &mut out).map_err(error)?;
    Ok(out)
}

/// The first `count` indices of a buffer, or all of them.
fn first_indices(indices: mlua::Buffer, count: Option<usize>) -> mlua::Result<Vec<u8>> {
    match count {
        None => Ok(indices.to_vec()),
        Some(n) if n * 4 <= indices.len() => prefix(indices, n * 4),
        Some(n) => Err(error(format!("index_count {n} needs {} bytes; the indices buffer holds {}", n * 4, indices.len()))),
    }
}

/// An optional count: absent, or a whole number of 0 or more.
fn count(t: &Table, key: &str) -> mlua::Result<Option<usize>> {
    match t.get::<Value>(key)? {
        Value::Nil => Ok(None),
        Value::Integer(n) if n >= 0 => Ok(Some(n as usize)),
        Value::Number(n) if n >= 0.0 && n.fract() == 0.0 && n <= f64::from(u32::MAX) => Ok(Some(n as usize)),
        _ => Err(error(format!("{key} must be a whole number of 0 or more"))),
    }
}

impl Arg for Content {
    type Raw = Table;
    fn decode(t: Table) -> mlua::Result<Self> {
        super::reject_unknown_keys(
            &t,
            &["vertices", "indices", "vertex_count", "index_count", "texture", "transform", "material", "visible"],
            "geometry3d.set",
        )?;
        let vertices: mlua::Buffer = t.get("vertices").map_err(|_| error("vertices buffer required"))?;
        let indices: mlua::Buffer = t.get("indices").map_err(|_| error("indices buffer required"))?;
        let vertex_count = count(&t, "vertex_count")?;
        let index_count = count(&t, "index_count")?;
        // Reject oversized meshes before copying them out of the VM; counts name the part that is copied.
        let vertex_limit =
            vertex_count.map_or(vertices.len() > MAX_GEOMETRY3D_VERTEX_BYTES * MAX_GEOMETRY3D_VERTICES, |n| n > MAX_GEOMETRY3D_VERTICES);
        let index_limit = index_count.map_or(indices.len() > 4 * MAX_GEOMETRY3D_INDICES, |n| n > MAX_GEOMETRY3D_INDICES);
        if vertex_limit || index_limit {
            return Err(mlua::Error::RuntimeError("GEOMETRY3D_LIMIT: at most 262144 vertices and 1572864 indices per mesh".into()));
        }
        let indices = first_indices(indices, index_count)?;
        let texture = match t.get::<Value>("texture")? {
            Value::Nil => None,
            Value::String(s) => Some(s.to_str()?.to_owned()),
            _ => return Err(error("texture must be an asset ID string")),
        };
        let (material, said): (crate::Geometry3DMaterial, _) = match t.get::<Value>("material")? {
            Value::Nil => Default::default(),
            Value::Table(table) => {
                let has = |key| table.contains_key(key);
                let (blend, sides) = (has("blend")?, has("double_sided")?);
                let material: crate::Geometry3DMaterial = json(Value::Table(table), "material")?;
                let said =
                    crate::ShaderLook { blend: blend.then_some(material.blend), double_sided: sides.then_some(material.double_sided) };
                (material, said)
            }
            value => (json(value, "material")?, Default::default()),
        };
        let vertices = Vertices::read(vertices, vertex_count, &material)?;
        let visible = match t.get::<Value>("visible")? {
            Value::Nil => true,
            Value::Boolean(visible) => visible,
            _ => return Err(error("visible must be a boolean")),
        };
        Ok(Content(
            crate::Geometry3DContent {
                texture,
                material,
                transform: transform(t.get("transform")?)?,
                visible,
                vertices: Vec::new(),
                indices,
            },
            vertices,
            said,
        ))
    }
}

/// The arguments of `setInstances`: the count is checked against the buffer, then only that many records are copied
/// out of the VM, so one large buffer can serve a count that changes every tick.
struct Packed {
    id: String,
    bytes: Vec<u8>,
}

impl Args for Packed {
    type Raw = (String, mlua::Buffer, Integer<usize>);
    fn decode((id, buffer, Integer(count)): Self::Raw, _: &Decode<'_>) -> mlua::Result<Self> {
        if count > MAX_GEOMETRY3D_INSTANCES {
            return Err(mlua::Error::RuntimeError("GEOMETRY3D_LIMIT: at most 4096 instances per mesh".into()));
        }
        let bytes = count * GEOMETRY3D_INSTANCE_BYTES;
        if bytes > buffer.len() {
            return Err(error(format!(
                "count {count} needs {bytes} bytes of {GEOMETRY3D_INSTANCE_BYTES}-byte instances; the buffer holds {}",
                buffer.len()
            )));
        }
        Ok(Packed { id, bytes: prefix(buffer, bytes)? })
    }
}

/// The bounds of `setBounds`: "vertices", or a ball `{radius = r, center = {x, y, z}?}` in the mesh's own coordinates.
struct Bounds(crate::Geometry3DBounds);

impl Arg for Bounds {
    type Raw = Value;
    fn decode(value: Value) -> mlua::Result<Self> {
        match value {
            Value::String(word) if word.to_str()?.as_ref() == "vertices" => Ok(Bounds(crate::Geometry3DBounds::Vertices)),
            Value::Table(ball) => {
                super::reject_unknown_keys(&ball, &["center", "radius"], "geometry3d.setBounds")?;
                let radius = ball.get::<f32>("radius").map_err(|_| error("bounds need a number radius"))?;
                let center = match ball.get::<Value>("center")? {
                    Value::Nil => [0.; 3],
                    center => {
                        let at: crate::Vec3 = json(center, "bounds center")?;
                        [at.x as f32, at.y as f32, at.z as f32]
                    }
                };
                Ok(Bounds(crate::Geometry3DBounds::Ball { center, radius }))
            }
            _ => Err(error("bounds are \"vertices\" or {radius = number, center = {x, y, z}?}")),
        }
    }
}

/// The levels of `setLevels`: for each its indices into the mesh's vertices and the size it serves up to.
struct Levels(Vec<(Vec<u8>, f32)>);

impl Arg for Levels {
    type Raw = Table;
    fn decode(list: Table) -> mlua::Result<Self> {
        let mut levels = Vec::new();
        for level in list.sequence_values::<Table>() {
            let level = level.map_err(|_| error("each level is a table {indices=buffer, size=number, index_count=number?}"))?;
            super::reject_unknown_keys(&level, &["indices", "index_count", "size"], "geometry3d.setLevels")?;
            let indices: mlua::Buffer = level.get("indices").map_err(|_| error("a level needs an indices buffer"))?;
            let count = count(&level, "index_count")?;
            // Reject what cannot fit before it is copied out of the VM.
            if levels.len() == MAX_GEOMETRY3D_LEVELS || count.unwrap_or(indices.len() / 4) > MAX_GEOMETRY3D_INDICES {
                return Err(mlua::Error::RuntimeError("GEOMETRY3D_LIMIT: at most 3 levels and 1572864 indices per mesh".into()));
            }
            let size = level.get::<f32>("size").map_err(|_| error("a level needs a number size, the share of the picture's height"))?;
            levels.push((first_indices(indices, count)?, size));
        }
        if levels.len() != list.raw_len() {
            return Err(error("levels must be a dense array"));
        }
        Ok(Levels(levels))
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

/// The colours of `setTransforms`, one per transform: `{tint = {r, g, b}?, opacity = a?}`, white and opaque when left
/// out. The engine checks that there is one per transform and that every value is in 0..1.
struct Colors(Vec<[f32; 4]>);

impl Arg for Colors {
    type Raw = Table;
    fn decode(list: Table) -> mlua::Result<Self> {
        let count = list.raw_len();
        if count > MAX_GEOMETRY3D_INSTANCES {
            return Err(mlua::Error::RuntimeError("GEOMETRY3D_LIMIT: at most 4096 colors per mesh".into()));
        }
        let mut colors = Vec::with_capacity(count);
        for value in list.sequence_values::<Value>() {
            let Value::Table(entry) = value? else { return Err(error("each color is a table {tint={r,g,b}?, opacity=a?}")) };
            for pair in entry.pairs::<Value, Value>() {
                let (key, _) = pair?;
                if !matches!(&key, Value::String(name) if matches!(name.to_str()?.as_ref(), "tint" | "opacity")) {
                    return Err(error("a color has only tint and opacity"));
                }
            }
            let number = |value: Value, what: &str| -> mlua::Result<f32> {
                match value {
                    Value::Integer(n) => Ok(n as f32),
                    Value::Number(n) if n.is_finite() => Ok(n as f32),
                    _ => Err(error(format!("{what} must be a number in 0..1"))),
                }
            };
            let opacity = match entry.raw_get::<Value>("opacity")? {
                Value::Nil => 1.0,
                value => number(value, "opacity")?,
            };
            let [r, g, b] = match entry.raw_get::<Value>("tint")? {
                Value::Nil => [1.0; 3],
                Value::Table(tint) if tint.raw_len() == 3 => {
                    let mut rgb = [0.0; 3];
                    for (slot, value) in rgb.iter_mut().zip(tint.sequence_values::<Value>()) {
                        *slot = number(value?, "tint")?;
                    }
                    rgb
                }
                _ => return Err(error("tint is exactly three r, g, b numbers in 0..1")),
            };
            colors.push([r, g, b, opacity]);
        }
        if colors.len() != count {
            return Err(error("colors must be a dense array"));
        }
        Ok(Colors(colors))
    }
}
