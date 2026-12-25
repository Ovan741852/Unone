//! Game-authored import nodes: Luau functions that turn source bytes into
//! engine values before hosts read assets (`crate::import`). A module returns a table
//! of node definitions, each declaring typed input and output ports and a
//! `run(inputs, params)` function. Nodes run in the same isolated, pure VM as
//! jobs -- no world, no files, no clock -- so a node's outputs depend only on
//! its inputs, params and source, which is what makes import results cacheable
//! and their provenance meaningful. See docs/import-pipeline.md.
use mlua::{Function, Lua, Table, Value};
use std::collections::BTreeMap;

/// A value flowing between import nodes.
#[derive(Debug, Clone, PartialEq)]
pub enum ImportValue {
    Bytes(Vec<u8>),
    /// Straight RGBA8, row-major, first row at the top.
    Image {
        width: u32,
        height: u32,
        rgba: Vec<u8>,
    },
    Json(serde_json::Value),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportPortType {
    Bytes,
    Image,
    Json,
}

impl ImportValue {
    pub fn port_type(&self) -> ImportPortType {
        match self {
            Self::Bytes(_) => ImportPortType::Bytes,
            Self::Image { .. } => ImportPortType::Image,
            Self::Json(_) => ImportPortType::Json,
        }
    }
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct ImportNodeDefinition {
    pub name: String,
    pub inputs: BTreeMap<String, ImportPortType>,
    pub outputs: BTreeMap<String, ImportPortType>,
}

/// Images and byte values are bounded so a faulty node fails instead of
/// exhausting memory; 16384x16384 RGBA is the largest texture any host accepts.
pub(crate) const MAX_IMAGE_SIDE: u32 = 16384;
const VM_BYTES: usize = 2 << 30;

fn invalid(message: impl std::fmt::Display) -> String {
    format!("IMPORT_NODE_INVALID: {message}")
}

fn vm() -> Result<Lua, String> {
    let lua = super::determinism::new_pure_vm().map_err(|e| e.explanation)?;
    lua.set_memory_limit(VM_BYTES).map_err(|e| e.to_string())?;
    Ok(lua)
}

fn ports(table: Option<Table>, what: &str) -> Result<BTreeMap<String, ImportPortType>, String> {
    let mut ports = BTreeMap::new();
    let Some(table) = table else { return Ok(ports) };
    for pair in table.pairs::<String, String>() {
        let (name, kind) = pair.map_err(|e| invalid(format!("{what}: {e}")))?;
        if !crate::shader::valid_identifier(&name) {
            return Err(invalid(format!("{what} port '{name}' must be an identifier")));
        }
        let kind = serde_json::from_value(serde_json::Value::String(kind.clone()))
            .map_err(|_| invalid(format!("{what} port '{name}' has unknown type '{kind}' (bytes, image or json)")))?;
        ports.insert(name, kind);
    }
    Ok(ports)
}

fn module(lua: &Lua, path: &str, source: &str) -> Result<Table, String> {
    lua.load(source).set_name(path).eval::<Table>().map_err(|e| invalid(format!("{path} must return a table of node definitions: {e}")))
}

fn definition(name: &str, node: &Table) -> Result<ImportNodeDefinition, String> {
    node.get::<Function>("run").map_err(|_| invalid(format!("node '{name}' needs a run function")))?;
    Ok(ImportNodeDefinition {
        name: name.into(),
        inputs: ports(node.get("inputs").ok(), name)?,
        outputs: ports(node.get("outputs").ok(), name)?,
    })
}

/// The node definitions a module declares, by name.
pub fn describe_import_nodes(path: &str, source: &str) -> Result<Vec<ImportNodeDefinition>, String> {
    let lua = vm()?;
    let table = module(&lua, path, source)?;
    let mut nodes = Vec::new();
    for pair in table.pairs::<String, Table>() {
        let (name, node) = pair.map_err(|e| invalid(format!("{path}: {e}")))?;
        nodes.push(definition(&name, &node)?);
    }
    nodes.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(nodes)
}

fn to_lua(lua: &Lua, value: &ImportValue) -> mlua::Result<Value> {
    Ok(match value {
        ImportValue::Bytes(bytes) => Value::Buffer(lua.create_buffer(bytes)?),
        ImportValue::Image { width, height, rgba } => {
            let table = lua.create_table()?;
            table.set("width", *width)?;
            table.set("height", *height)?;
            table.set("rgba", lua.create_buffer(rgba)?)?;
            Value::Table(table)
        }
        ImportValue::Json(value) => super::bindings::value::json_to_lua(lua, value.clone())?,
    })
}

fn from_lua(value: Value, kind: ImportPortType, port: &str) -> Result<ImportValue, String> {
    let wrong = || invalid(format!("output '{port}' must be {kind:?}"));
    match kind {
        ImportPortType::Bytes => match value {
            Value::Buffer(buffer) => Ok(ImportValue::Bytes(buffer.to_vec())),
            _ => Err(wrong()),
        },
        ImportPortType::Image => {
            let Value::Table(table) = value else { return Err(wrong()) };
            let (width, height): (u32, u32) = (table.get("width").map_err(|_| wrong())?, table.get("height").map_err(|_| wrong())?);
            let Value::Buffer(rgba) = table.get::<Value>("rgba").map_err(|_| wrong())? else { return Err(wrong()) };
            if !(1..=MAX_IMAGE_SIDE).contains(&width)
                || !(1..=MAX_IMAGE_SIDE).contains(&height)
                || rgba.len() != width as usize * height as usize * 4
            {
                return Err(invalid(format!("image '{port}' needs 1..16384 sides and width*height*4 RGBA bytes")));
            }
            Ok(ImportValue::Image { width, height, rgba: rgba.to_vec() })
        }
        ImportPortType::Json => {
            super::bindings::value::lua_value_to_json(value).map(ImportValue::Json).map_err(|e| invalid(format!("output '{port}': {e}")))
        }
    }
}

/// Runs one node of a module. Inputs must match the node's declared ports and
/// every declared output must be produced with its declared type.
pub fn run_import_node(
    path: &str,
    source: &str,
    name: &str,
    inputs: &BTreeMap<String, ImportValue>,
    params: &serde_json::Value,
) -> Result<BTreeMap<String, ImportValue>, String> {
    let lua = vm()?;
    let table = module(&lua, path, source)?;
    let node: Table = table.get(name).map_err(|_| invalid(format!("{path} has no node '{name}'")))?;
    let declared = definition(name, &node)?;
    for (port, kind) in &declared.inputs {
        let value = inputs.get(port).ok_or_else(|| invalid(format!("node '{name}' input '{port}' is not connected")))?;
        if value.port_type() != *kind {
            return Err(invalid(format!("node '{name}' input '{port}' needs {kind:?}, got {:?}", value.port_type())));
        }
    }
    if let Some(extra) = inputs.keys().find(|port| !declared.inputs.contains_key(*port)) {
        return Err(invalid(format!("node '{name}' has no input '{extra}'")));
    }
    let lua_inputs = lua.create_table().map_err(|e| e.to_string())?;
    for (port, value) in inputs {
        lua_inputs.set(port.as_str(), to_lua(&lua, value).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    }
    let lua_params = super::bindings::value::json_to_lua(&lua, params.clone()).map_err(|e| invalid(format!("params: {e}")))?;
    let run: Function = node.get("run").map_err(|e| e.to_string())?;
    let result: Table = run.call((lua_inputs, lua_params)).map_err(|e| format!("IMPORT_NODE_FAILED [{path}:{name}]: {e}"))?;
    let mut outputs = BTreeMap::new();
    for (port, kind) in &declared.outputs {
        let value: Value = result.get(port.as_str()).map_err(|e| e.to_string())?;
        if value.is_nil() {
            return Err(invalid(format!("node '{name}' did not produce output '{port}'")));
        }
        outputs.insert(port.clone(), from_lua(value, *kind, port)?);
    }
    Ok(outputs)
}

#[cfg(test)]
mod tests {
    use super::*;
    const MODULE: &str = r#"
return {
  invert = {
    inputs = {image = "image"}, outputs = {image = "image", stats = "json"},
    run = function(inputs, params)
      local src, n = inputs.image.rgba, inputs.image.width * inputs.image.height
      local out = buffer.create(n * 4)
      for i = 0, n - 1 do
        for c = 0, 2 do buffer.writeu8(out, i * 4 + c, 255 - buffer.readu8(src, i * 4 + c)) end
        buffer.writeu8(out, i * 4 + 3, params.alpha)
      end
      return {image = {width = inputs.image.width, height = inputs.image.height, rgba = out}, stats = {pixels = n}}
    end,
  },
  broken = {inputs = {data = "bytes"}, outputs = {data = "bytes"}, run = function() return {data = "text"} end},
}"#;
    /// The bundled glTF importer (plugins/org.unone.gltf) on its fixture: a
    /// textured quad under a node translated by (1, 2, 3) and scaled by 2.
    #[test]
    fn the_bundled_gltf_importer_flattens_nodes_flips_uvs_and_keeps_the_texture() {
        const IMPORTER: &str = include_str!("../../../../plugins/org.unone.gltf/importer/unone-gltf.luau");
        const GLB: &[u8] = include_bytes!("../../../../plugins/org.unone.gltf/test/fixtures/quad.glb");
        let inputs = BTreeMap::from([("model".into(), ImportValue::Bytes(GLB.to_vec()))]);
        let outputs =
            run_import_node("unone-gltf.luau", IMPORTER, "mesh", &inputs, &serde_json::json!({"texture": "texture://quad"})).unwrap();
        let ImportValue::Json(mesh) = &outputs["mesh"] else { panic!("mesh is json") };
        assert_eq!(mesh["positions"], serde_json::json!([1, 2, 3, 3, 2, 3, 3, 4, 3, 1, 4, 3]));
        assert_eq!(mesh["uvs"], serde_json::json!([0, 0, 1, 0, 1, 1, 0, 1]), "glTF top-left UVs become bottom-left");
        assert_eq!(mesh["indices"], serde_json::json!([0, 1, 2, 0, 2, 3]));
        assert_eq!(mesh["texture"], "texture://quad");
        let ImportValue::Bytes(png) = &outputs["texture"] else { panic!("texture is bytes") };
        assert!(png.starts_with(b"\x89PNG"), "the embedded PNG passes through unchanged");
        let error = run_import_node(
            "unone-gltf.luau",
            IMPORTER,
            "mesh",
            &BTreeMap::from([("model".into(), ImportValue::Bytes(b"{}".to_vec()))]),
            &serde_json::json!({"texture": "t"}),
        )
        .unwrap_err();
        assert!(error.contains("GLTF_IMPORT_FAILED") && error.contains("GLB"), "{error}");
    }

    /// A skinned arm whose elbow turns a quarter in a second, holding a torch that has no skin.
    #[test]
    fn the_bundled_gltf_importer_bakes_skins_held_meshes_and_clips() {
        const IMPORTER: &str = include_str!("../../../../plugins/org.unone.gltf/importer/unone-gltf.luau");
        const GLB: &[u8] = include_bytes!("../../../../plugins/org.unone.gltf/test/fixtures/arm.glb");
        let inputs = BTreeMap::from([("model".into(), ImportValue::Bytes(GLB.to_vec()))]);
        let bake = |params: serde_json::Value| run_import_node("unone-gltf.luau", IMPORTER, "moving", &inputs, &params);
        let outputs = bake(serde_json::json!({"fps": 10, "scale": 2})).unwrap();
        let (ImportValue::Json(info), ImportValue::Bytes(data)) = (&outputs["info"], &outputs["data"]) else { panic!("json and bytes") };
        assert_eq!((info["joints"].as_u64(), info["poses"].as_u64()), (Some(3), Some(11)), "two joints and the torch; both ends kept");
        assert_eq!(info["clips"]["bend"], serde_json::json!({"first": 0, "frames": 11, "seconds": 1}));
        let float = |at: usize| f32::from_le_bytes(data[at..at + 4].try_into().unwrap());
        // Where the graphics card puts a vertex, for one that follows a single joint.
        let place = |part: usize, vertex: usize, pose: usize| -> [f32; 3] {
            let at = info["parts"][part]["vertices"].as_u64().unwrap() as usize + vertex * 80;
            let (joint, weight) = (float(at + 36) as usize, float(at + 52));
            assert_eq!(weight, 1.);
            std::array::from_fn(|row| {
                let line = (pose * 3 * 12 + joint * 12 + row * 4) * 4;
                let turned: f32 = (0..3).map(|c| float(line + c * 4) * float(at + c * 4)).sum::<f32>() + float(line + 12);
                (turned * 1000.).round() / 1000.
            })
        };
        let parts = info["parts"].as_array().unwrap();
        let named = |name: &str| parts.iter().position(|part| part["name"] == name).unwrap();
        let (arm, torch) = (named("Skin"), named("Wood"));
        assert_eq!(place(arm, 3, 0), [2., 4., 0.], "the first pose is the bind pose, at twice the size");
        assert_eq!(place(arm, 3, 10), [-2., 4., 0.], "the hand turned a quarter around the elbow");
        assert_eq!(place(arm, 1, 10), [2., 0., 0.], "the shoulder did not move");
        assert_eq!(place(torch, 0, 10), [-2., 2., 0.], "what a joint holds moves with it");
        // Players leave out copies whose ball is out of sight, so it has to hold every vertex of every pose, and not much more.
        let center: [f64; 3] = serde_json::from_value(info["center"].clone()).unwrap();
        let away = |p: [f32; 3]| (0..3).map(|axis| (f64::from(p[axis]) - center[axis]).powi(2)).sum::<f64>().sqrt();
        let vertices = [(arm, 4), (torch, 3)].into_iter().flat_map(|(part, count)| (0..count).map(move |vertex| (part, vertex)));
        let farthest = vertices
            .flat_map(|(part, vertex)| (0..11).map(move |pose| (part, vertex, pose)))
            .map(|(part, vertex, pose)| away(place(part, vertex, pose)))
            .fold(0., f64::max);
        let radius = info["radius"].as_f64().unwrap();
        assert!(farthest <= radius + 0.001 && radius < farthest * 1.5, "{farthest} within {radius}");
        let first = parts[arm]["vertices"].as_u64().unwrap() as usize;
        assert_eq!([float(first + 68), float(first + 72), float(first + 76)], [0., 0., 1.], "quantized normals");
        assert!(bake(serde_json::json!({"clips": ["wave"]})).unwrap_err().contains("params.clips"));
        assert!(bake(serde_json::json!({"fps": 9000})).unwrap_err().contains("at most 4096 poses"));
    }

    /// A sheet of 20 by 20 squares with a low wave across it. Its texture has a seam down the middle: the right half's
    /// coordinates start at 0.5 more, on vertices of its own.
    fn sheet() -> Vec<u8> {
        const SIDE: usize = 20;
        let (mut places, mut coords, mut indices) = (Vec::new(), Vec::new(), Vec::new());
        for half in 0..2 {
            let first = places.len() / 3;
            for row in 0..=SIDE {
                for column in half * SIDE / 2..=(half + 1) * SIDE / 2 {
                    let (x, z) = (column as f32 / SIDE as f32, row as f32 / SIDE as f32);
                    places.extend([x, 0.02 * (x * 9.).sin(), z]);
                    coords.extend([x / 4. + half as f32 * 0.5, z]);
                }
            }
            let wide = SIDE / 2 + 1;
            for square in 0..SIDE * SIDE / 2 {
                let at = (first + square / (SIDE / 2) * wide + square % (SIDE / 2)) as u32;
                let below = at + wide as u32;
                indices.extend([at, below, at + 1, at + 1, below, below + 1]);
            }
        }
        let count = places.len() / 3;
        let mut data: Vec<u8> = places.iter().chain(&coords).flat_map(|v| v.to_le_bytes()).collect();
        data.extend(indices.iter().flat_map(|i| i.to_le_bytes()));
        let view = |at: usize, length: usize| serde_json::json!({"buffer": 0, "byteOffset": at, "byteLength": length});
        let mut json = serde_json::json!({"asset": {"version": "2.0"}, "scene": 0, "scenes": [{"nodes": [0]}], "nodes": [{"mesh": 0}],
            "meshes": [{"primitives": [{"attributes": {"POSITION": 0, "TEXCOORD_0": 1}, "indices": 2}]}],
            "accessors": [{"bufferView": 0, "componentType": 5126, "type": "VEC3", "count": count},
                {"bufferView": 1, "componentType": 5126, "type": "VEC2", "count": count},
                {"bufferView": 2, "componentType": 5125, "type": "SCALAR", "count": indices.len()}],
            "bufferViews": [view(0, count * 12), view(count * 12, count * 8), view(count * 20, indices.len() * 4)],
            "buffers": [{"byteLength": data.len()}]})
        .to_string()
        .into_bytes();
        json.resize(json.len().next_multiple_of(4), b' ');
        let header = [0x4654_6C67, 2, 28 + json.len() + data.len(), json.len(), 0x4E4F_534A];
        let mut glb: Vec<u8> = header.iter().flat_map(|n| (*n as u32).to_le_bytes()).collect();
        glb.extend(json);
        glb.extend([data.len(), 0x004E_4942].iter().flat_map(|n| (*n as u32).to_le_bytes()));
        glb.extend(data);
        glb
    }

    #[test]
    fn the_bundled_gltf_importer_makes_simpler_versions_that_keep_the_outline_and_the_textures_seams() {
        const IMPORTER: &str = include_str!("../../../../plugins/org.unone.gltf/importer/unone-gltf.luau");
        let inputs = BTreeMap::from([("model".into(), ImportValue::Bytes(sheet()))]);
        let bake = |params: serde_json::Value| run_import_node("unone-gltf.luau", IMPORTER, "moving", &inputs, &params).unwrap();
        let outputs = bake(serde_json::json!({"scale": 3}));
        let (ImportValue::Json(info), ImportValue::Bytes(data)) = (&outputs["info"], &outputs["data"]) else { panic!("json and bytes") };
        let part = &info["parts"][0];
        let number = |value: &serde_json::Value| value.as_u64().unwrap() as usize;
        let float = |vertex: usize, at: usize| {
            let at = number(&part["vertices"]) + vertex * 80 + at * 4;
            f32::from_le_bytes(data[at..at + 4].try_into().unwrap())
        };
        let levels = part["levels"].as_array().unwrap();
        assert!(!levels.is_empty());
        let (mut triangles, mut size) = (number(&part["index_count"]) / 3, 1.);
        assert_eq!(triangles, 800);
        for level in levels {
            let (at, count) = (number(&level["indices"]), number(&level["index_count"]));
            let indices: Vec<usize> =
                data[at..at + count * 4].chunks_exact(4).map(|i| u32::from_le_bytes(i.try_into().unwrap()) as usize).collect();
            assert!(count / 3 <= triangles * 4 / 5 && level["size"].as_f64().unwrap() <= size, "{level}");
            (triangles, size) = (count / 3, level["size"].as_f64().unwrap());
            // The area seen from above, and the edges that only one triangle has: the sheet's four sides and nothing else.
            let (mut area, mut edges) = (0., BTreeMap::new());
            for triangle in indices.chunks_exact(3) {
                let [a, b, c] = [triangle[0], triangle[1], triangle[2]].map(|v| [float(v, 0), float(v, 2)]);
                let up = (b[1] - a[1]) * (c[0] - a[0]) - (b[0] - a[0]) * (c[1] - a[1]);
                assert!(up > 0., "no triangle turns over");
                area += up / 2.;
                let right = triangle.iter().filter(|v| float(**v, 3) >= 0.5).count();
                assert!(right == 0 || right == 3, "no triangle stretches the texture across the seam");
                for k in 0..3 {
                    let ends = [triangle[k], triangle[(k + 1) % 3]].map(|v| [float(v, 0), float(v, 2)].map(f32::to_bits));
                    *edges.entry(ends.iter().min().copied().zip(ends.iter().max().copied()).unwrap()).or_insert(0) += 1;
                }
            }
            assert!((area - 1.).abs() < 1e-4, "{area}: no hole, no corner cut");
            for ((a, b), count) in edges {
                let ([ax, az], [bx, bz]) = (a.map(f32::from_bits), b.map(f32::from_bits));
                let side = ax == bx && (ax == 0. || ax == 1.) || az == bz && (az == 0. || az == 1.);
                assert_eq!(count, if side { 1 } else { 2 }, "{ax},{az} to {bx},{bz}");
            }
        }
        assert!(triangles <= 200, "{triangles}");
        let none = bake(serde_json::json!({"levels": false}));
        let ImportValue::Json(info) = &none["info"] else { panic!("json") };
        assert!(info["parts"][0].get("levels").is_none());
    }

    #[test]
    fn nodes_declare_typed_ports_and_run_pure() {
        let nodes = describe_import_nodes("nodes.luau", MODULE).unwrap();
        assert_eq!(nodes.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(), ["broken", "invert"]);
        assert_eq!(nodes[1].outputs["stats"], ImportPortType::Json);
        let image = ImportValue::Image { width: 2, height: 1, rgba: vec![0, 10, 20, 255, 255, 255, 255, 255] };
        let outputs = run_import_node(
            "nodes.luau",
            MODULE,
            "invert",
            &BTreeMap::from([("image".into(), image.clone())]),
            &serde_json::json!({"alpha": 7}),
        )
        .unwrap();
        assert_eq!(outputs["image"], ImportValue::Image { width: 2, height: 1, rgba: vec![255, 245, 235, 7, 0, 0, 0, 7] });
        assert_eq!(outputs["stats"], ImportValue::Json(serde_json::json!({"pixels": 2})));
        let wrong = BTreeMap::from([("image".into(), ImportValue::Bytes(vec![1]))]);
        assert!(run_import_node("nodes.luau", MODULE, "invert", &wrong, &serde_json::json!({})).unwrap_err().contains("needs Image"));
        let bytes = BTreeMap::from([("data".into(), ImportValue::Bytes(vec![1]))]);
        assert!(run_import_node("nodes.luau", MODULE, "broken", &bytes, &serde_json::Value::Null).unwrap_err().contains("must be Bytes"));
        assert!(
            describe_import_nodes("bad.luau", "return {x = {inputs = {a = 'number'}, run = function() end}}")
                .unwrap_err()
                .contains("unknown type")
        );
        // Nodes are pure: no clock, no randomness, no output channel.
        let impure = "return {t = {outputs = {v = 'json'}, run = function() return {v = os.clock()} end}}";
        assert!(
            run_import_node("t.luau", impure, "t", &BTreeMap::new(), &serde_json::Value::Null).unwrap_err().contains("NONDETERMINISTIC")
        );
    }
}
