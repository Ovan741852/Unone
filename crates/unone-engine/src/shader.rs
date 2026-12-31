//! Declarative materials for sprites and geometry3d meshes. Core validates and
//! transports author data and the interface between stages; the
//! official renderer owns GPU compilation and resource lifetime.
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::Arc};

use crate::Geometry3DBlend;

mod look;
pub use look::{MeshLook, ShaderLook};

pub const MAX_SHADER_MATERIALS: usize = 64;
pub const MAX_SHADER_UNIFORMS: usize = 32;
pub const MAX_SHADER_SOURCE_BYTES: usize = 16_384;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(untagged)]
pub enum ShaderUniform {
    Float(f64),
    Vec2([f64; 2]),
    Vec3([f64; 3]),
    Vec4([f64; 4]),
}

impl ShaderUniform {
    pub(crate) fn valid(&self) -> bool {
        match self {
            Self::Float(x) => x.is_finite() && x.abs() <= f32::MAX as f64,
            Self::Vec2(x) => x.iter().all(|x| x.is_finite() && x.abs() <= f32::MAX as f64),
            Self::Vec3(x) => x.iter().all(|x| x.is_finite() && x.abs() <= f32::MAX as f64),
            Self::Vec4(x) => x.iter().all(|x| x.is_finite() && x.abs() <= f32::MAX as f64),
        }
    }

    pub(crate) fn same_type(&self, other: &Self) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other)
    }
}

pub const MAX_SHADER_ATTRIBUTES: usize = 8;
/// Extra floats per vertex across all declared attributes.
pub const MAX_SHADER_ATTRIBUTE_FLOATS: usize = 16;
pub const MAX_SHADER_VARYINGS: usize = 8;

/// A named per-vertex input of 1..4 floats.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ShaderAttribute {
    pub name: String,
    pub size: u8,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ShaderInterpolation {
    /// Interpolated across the triangle.
    #[default]
    Smooth,
    /// The triangle's provoking (last) vertex value everywhere.
    Flat,
}

/// A value of 1..4 floats the vertex stage writes and the fragment stage reads.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ShaderVarying {
    pub name: String,
    pub size: u8,
    #[serde(default)]
    pub interpolation: ShaderInterpolation,
}

pub const MAX_SHADER_SAMPLERS: usize = 8;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ShaderSamplerType {
    /// `sampler2D`: image assets and rgba8/float data textures.
    #[default]
    Float,
    /// `isampler2D`: r32i/rgba32i data textures, read exactly with texelFetch.
    Int,
}

/// What a sampler reads.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ShaderTextureSource {
    /// A declared texture2d asset.
    Asset(String),
    /// A runtime data texture (`api.texture`), bound with `api.shader.setTexture`.
    Data(String),
    /// The picture the mesh is drawn into, as it is just before.
    Scene(ScenePicture),
}

/// What a mesh may read of the picture it is drawn into. It is taken once a frame, when the first mesh that reads it
/// is due, and such meshes come after everything else that is solid (`crate::picture`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ScenePicture {
    /// Its colors in linear light.
    Color,
    /// How far it is: 0 at the near plane, 1 at the far one and where nothing is, as `gl_FragCoord.z`.
    Depth,
}

/// A texture input of both mesh stages. Unbound samplers read zero.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ShaderSampler {
    #[serde(rename = "type", default)]
    pub kind: ShaderSamplerType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<ShaderTextureSource>,
}

/// A declared material: the stages and the interface between mesh data, the
/// vertex stage and the fragment stage. Sprites use only the fragment stage.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[cfg_attr(test, derive(Default))]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ShaderMaterialDefinition {
    /// GLSL ES 1.00 function: vec4 unoneShade(vec2 uv, vec4 color).
    pub fragment: Arc<str>,
    /// GLSL ES 3.00 function `vec4 unoneVertex(vec3 position, mat4 model)`
    /// returning the clip-space position. Only geometry3d meshes have a vertex
    /// stage, so a material declaring one cannot shade sprites.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vertex: Option<Arc<str>>,
    #[serde(default)]
    pub uniforms: BTreeMap<String, ShaderUniform>,
    /// Extra floats each vertex of a mesh using this material carries after
    /// its color, in this order; the vertex stage reads them by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attributes: Vec<ShaderAttribute>,
    /// Values passed from the vertex stage to the fragment stage by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub varyings: Vec<ShaderVarying>,
    /// Texture inputs of both stages: lookup tables, palettes, data maps.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub samplers: BTreeMap<String, ShaderSampler>,
    /// How geometry3d meshes with it meet the picture. A script that names no blend gets this one, and players build
    /// its program before a mesh needs it. Without it no mesh is said to be drawn with this material.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blend: Option<Geometry3DBlend>,
    /// Whether both sides of those meshes show; false when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub double_sided: Option<bool>,
    /// Every other way meshes are drawn with it, each as a script writes it: what is left out is the material's own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also_drawn: Vec<ShaderLook>,
    /// Whether entities' sprites are drawn with it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub on_sprites: bool,
    /// Its programs are built before those of the others: for what the first page shows.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub prepare_first: bool,
}

pub(crate) fn valid_identifier(id: &str) -> bool {
    let mut bytes = id.bytes();
    id.len() <= 64
        && matches!(bytes.next(), Some(b'a'..=b'z' | b'A'..=b'Z' | b'_'))
        && bytes.all(|x| x.is_ascii_alphanumeric() || x == b'_')
}

/// Names a material may declare. Mesh stages also see the renderer's own
/// vertex inputs and matrices, so a vertex-stage material cannot reuse them.
fn author_name(name: &str, mesh: bool) -> bool {
    let reserved = name.starts_with("gl_")
        || name.starts_with("unone_")
        || name.contains("__")
        || matches!(
            name,
            "main"
                | "uniform"
                | "varying"
                | "attribute"
                | "precision"
                | "float"
                | "vec2"
                | "vec3"
                | "vec4"
                | "void"
                | "in"
                | "out"
                | "flat"
                | "texture"
                | "texture2D"
        )
        || (mesh
            && matches!(
                name,
                "position"
                    | "uv"
                    | "color"
                    | "normal"
                    | "instanceMatrix"
                    | "modelMatrix"
                    | "viewMatrix"
                    | "projectionMatrix"
                    | "modelViewMatrix"
                    | "normalMatrix"
                    | "cameraPosition"
                    | "isOrthographic"
            ));
    valid_identifier(name) && !reserved
}

/// One stage's source: what is wrong with it, and how far over a limit it is.
fn validate_stage(stage: &str, source: &str, entry: &str) -> Result<(), String> {
    let function = entry.split(['(', ' ']).nth(1).unwrap_or(entry);
    let problem = if source.len() > MAX_SHADER_SOURCE_BYTES {
        format!("is {} UTF-8 bytes; at most {MAX_SHADER_SOURCE_BYTES}. Comments and indentation count", source.len())
    } else if !source.contains(function) {
        format!("does not define `{entry}`")
    } else if source.contains("#version") {
        "contains #version, which the engine writes".into()
    } else {
        return Ok(());
    };
    Err(format!("SHADER_DEFINITION_INVALID: the {stage} source {problem}; see docs/shader-materials.md"))
}

impl ShaderMaterialDefinition {
    /// Whether `other` is this material with other uniform values: everything a program is built from, and what its
    /// samplers read, is the same.
    pub fn differs_only_in_values(&self, other: &Self) -> bool {
        let Self { fragment, vertex, uniforms, attributes, varyings, samplers, blend, double_sided, also_drawn, on_sprites, prepare_first } =
            self;
        *fragment == other.fragment
            && *vertex == other.vertex
            && *attributes == other.attributes
            && *varyings == other.varyings
            && *samplers == other.samplers
            && (blend, double_sided, also_drawn) == (&other.blend, &other.double_sided, &other.also_drawn)
            && (on_sprites, prepare_first) == (&other.on_sprites, &other.prepare_first)
            && uniforms.len() == other.uniforms.len()
            && uniforms.iter().zip(&other.uniforms).all(|((name, value), (known, old))| name == known && value.same_type(old))
    }

    /// Extra floats per vertex for meshes using this material.
    pub fn attribute_floats(&self) -> usize {
        self.attributes.iter().map(|a| usize::from(a.size)).sum()
    }

    /// Materials only geometry3d meshes can use: sprites have no vertex stage
    /// and no texture inputs beyond their own image.
    pub fn mesh_only(&self) -> bool {
        self.vertex.is_some() || !self.samplers.is_empty()
    }

    /// Whether it reads the picture its meshes are drawn into, so that they are drawn after what it may show.
    pub fn reads_scene(&self) -> bool {
        self.samplers.values().any(|sampler| matches!(sampler.source, Some(ShaderTextureSource::Scene(_))))
    }

    fn validate_interface(&self) -> Result<(), String> {
        if self.vertex.is_none() && !(self.attributes.is_empty() && self.varyings.is_empty()) {
            return Err("SHADER_DEFINITION_INVALID: attributes and varyings need a vertex stage".into());
        }
        for (what, count, limit) in [
            ("attributes", self.attributes.len(), MAX_SHADER_ATTRIBUTES),
            ("attribute floats per vertex", self.attribute_floats(), MAX_SHADER_ATTRIBUTE_FLOATS),
            ("varyings", self.varyings.len(), MAX_SHADER_VARYINGS),
            ("samplers", self.samplers.len(), MAX_SHADER_SAMPLERS),
        ] {
            if count > limit {
                return Err(format!("SHADER_DEFINITION_INVALID: {count} {what} declared; at most {limit}"));
            }
        }
        let mesh = self.mesh_only();
        let mut names = std::collections::BTreeSet::new();
        let inputs = self
            .attributes
            .iter()
            .map(|a| (a.name.as_str(), a.size))
            .chain(self.varyings.iter().map(|v| (v.name.as_str(), v.size)))
            .chain(self.samplers.keys().map(|name| (name.as_str(), 1)));
        for (name, size) in inputs {
            if !author_name(name, mesh) || !(1..=4).contains(&size) || self.uniforms.contains_key(name) || !names.insert(name) {
                return Err(format!("SHADER_INPUT_INVALID: '{name}' must be a unique unreserved GLSL identifier of 1..4 floats"));
            }
        }
        for (name, sampler) in &self.samplers {
            match &sampler.source {
                None => {}
                Some(ShaderTextureSource::Asset(asset))
                    if sampler.kind == ShaderSamplerType::Float && !asset.is_empty() && asset.len() <= 256 => {}
                Some(ShaderTextureSource::Asset(_)) => {
                    return Err(format!(
                        "SHADER_TEXTURE_INVALID: '{name}' reads an asset, which needs a float sampler and a 1..256 byte asset ID"
                    ));
                }
                Some(ShaderTextureSource::Data(_)) => {
                    return Err(format!(
                        "SHADER_TEXTURE_INVALID: '{name}': data textures exist only at runtime; bind them with api.shader.setTexture"
                    ));
                }
                Some(ShaderTextureSource::Scene(_)) if sampler.kind == ShaderSamplerType::Float => {}
                Some(ShaderTextureSource::Scene(_)) => {
                    return Err(format!("SHADER_TEXTURE_INVALID: '{name}' reads the scene, which needs a float sampler"));
                }
            }
        }
        Ok(())
    }

    pub fn validate(&self) -> Result<(), String> {
        validate_stage("fragment", &self.fragment, "vec4 unoneShade(vec2 uv, vec4 color)")?;
        if let Some(vertex) = &self.vertex {
            validate_stage("vertex", vertex, "vec4 unoneVertex(vec3 position, mat4 model)")?;
        }
        if self.uniforms.len() > MAX_SHADER_UNIFORMS {
            return Err(format!("SHADER_DEFINITION_INVALID: {} uniforms declared; at most {MAX_SHADER_UNIFORMS}", self.uniforms.len()));
        }
        for (name, value) in &self.uniforms {
            if !author_name(name, self.vertex.is_some()) || !value.valid() {
                return Err(format!(
                    "SHADER_UNIFORM_INVALID: '{name}' must be an unreserved GLSL identifier with finite f32-compatible scalar/vec2/vec3/vec4 values"
                ));
            }
        }
        self.validate_interface()?;
        self.validate_looks()
    }
}

/// The material a sprite may use: declared, and without a mesh vertex stage.
pub(crate) fn sprite_material<'a>(
    materials: &'a BTreeMap<String, ShaderMaterialDefinition>,
    id: &str,
) -> Result<&'a ShaderMaterialDefinition, String> {
    let definition =
        materials.get(id).ok_or_else(|| format!("SHADER_MATERIAL_UNKNOWN: '{id}' is not declared in scene.shader_materials"))?;
    if definition.mesh_only() {
        return Err(format!("SHADER_TARGET_UNSUPPORTED: '{id}' has a vertex stage or samplers, which only geometry3d meshes use"));
    }
    Ok(definition)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn mesh() -> ShaderMaterialDefinition {
        serde_json::from_value(serde_json::json!({
            "fragment": "vec4 unoneShade(vec2 uv, vec4 color) { return color + specular; }",
            "vertex": "vec4 unoneVertex(vec3 position, mat4 model) { specular = vec4(cell, 1.0); return vec4(position, 1.0); }",
            "uniforms": {"zoom": 1.0},
            "attributes": [{"name": "cell", "size": 3}],
            "varyings": [{"name": "specular", "size": 4, "interpolation": "flat"}]
        }))
        .unwrap()
    }
    #[test]
    fn stage_interfaces_are_unique_bounded_and_need_a_vertex_stage() {
        let definition = mesh();
        definition.validate().unwrap();
        assert_eq!((definition.attribute_floats(), definition.varyings[0].interpolation), (3, ShaderInterpolation::Flat));
        let reject = |change: &dyn Fn(&mut ShaderMaterialDefinition)| {
            let mut definition = mesh();
            change(&mut definition);
            definition.validate().unwrap_err()
        };
        // Each source fault is named alone, with how far over the limit it is.
        let long = reject(&|d| d.fragment = format!("{}{}", d.fragment, " ".repeat(MAX_SHADER_SOURCE_BYTES)).into());
        assert!(
            long.contains(&format!("the fragment source is {} UTF-8 bytes; at most 16384", definition.fragment.len() + 16384)),
            "{long}"
        );
        let missing = reject(&|d| d.vertex = Some("void main() {}".into()));
        assert!(missing.contains("the vertex source does not define `vec4 unoneVertex(vec3 position, mat4 model)`;"), "{missing}");
        assert!(
            reject(&|d| d.fragment = format!("#version 300 es\n{}", d.fragment).into()).contains("the fragment source contains #version")
        );
        assert!(reject(&|d| d.vertex = None).contains("need a vertex stage"));
        assert!(reject(&|d| d.attributes[0].name = "zoom".into()).starts_with("SHADER_INPUT_INVALID"), "inputs never shadow uniforms");
        assert!(reject(&|d| d.varyings[0].name = "cell".into()).starts_with("SHADER_INPUT_INVALID"));
        assert!(reject(&|d| d.attributes[0].name = "position".into()).starts_with("SHADER_INPUT_INVALID"), "renderer inputs stay reserved");
        assert!(reject(&|d| d.attributes[0].size = 5).starts_with("SHADER_INPUT_INVALID"));
        assert!(
            reject(&|d| d.attributes = (0..5).map(|i| ShaderAttribute { name: format!("a{i}"), size: 4 }).collect())
                .contains("20 attribute floats per vertex declared; at most 16")
        );
        assert!(
            reject(&|d| {
                d.uniforms.insert("color".into(), ShaderUniform::Float(0.));
            })
            .starts_with("SHADER_UNIFORM_INVALID")
        );
        assert!(reject(&|d| d.vertex = Some("void main() {}".into())).contains("unoneVertex"));
        // Sprite materials keep their names: only vertex-stage materials see the renderer's inputs.
        let sprite: ShaderMaterialDefinition = serde_json::from_value(serde_json::json!({
            "fragment": "vec4 unoneShade(vec2 uv, vec4 c) { return c * color.x; }", "uniforms": {"color": 1.0}}))
        .unwrap();
        sprite.validate().unwrap();
        let materials = BTreeMap::from([("glow".to_string(), sprite), ("land".to_string(), mesh())]);
        sprite_material(&materials, "glow").unwrap();
        assert!(sprite_material(&materials, "land").unwrap_err().starts_with("SHADER_TARGET_UNSUPPORTED"));
        assert!(sprite_material(&materials, "none").unwrap_err().starts_with("SHADER_MATERIAL_UNKNOWN"));
    }
    #[test]
    fn samplers_bind_assets_or_runtime_data_textures_of_their_type() {
        let mut definition = mesh();
        definition.samplers.insert("heights".into(), ShaderSampler { kind: ShaderSamplerType::Int, source: None });
        definition.samplers.insert(
            "ground".into(),
            ShaderSampler { kind: ShaderSamplerType::Float, source: Some(ShaderTextureSource::Asset("texture://ground".into())) },
        );
        definition.validate().unwrap();
        let as_json = serde_json::to_value(&definition.samplers).unwrap();
        assert_eq!(as_json, serde_json::json!({"ground":{"type":"float","source":{"asset":"texture://ground"}},"heights":{"type":"int"}}));
        let mut data = definition.clone();
        assert!(!data.reads_scene());
        data.samplers.get_mut("heights").unwrap().source = Some(ShaderTextureSource::Scene(ScenePicture::Depth));
        assert!(data.reads_scene());
        assert!(data.validate().is_err(), "an integer sampler cannot read the scene");
        data.samplers.get_mut("heights").unwrap().source = Some(ShaderTextureSource::Data("heights".into()));
        assert!(data.validate().unwrap_err().contains("runtime"), "scenes cannot name runtime textures");
        let mut clash = definition.clone();
        clash.samplers.insert("cell".into(), ShaderSampler::default());
        assert!(clash.validate().unwrap_err().starts_with("SHADER_INPUT_INVALID"));
        let mut fragment_only = definition.clone();
        fragment_only.vertex = None;
        fragment_only.attributes.clear();
        fragment_only.varyings.clear();
        fragment_only.fragment = "vec4 unoneShade(vec2 uv, vec4 color) { return color; }".into();
        fragment_only.validate().unwrap();
        assert!(fragment_only.mesh_only(), "samplers are a mesh input");

        let mut world = crate::world::World::default();
        world.shader_materials.declare("land", definition);
        world.data_textures.set("heights".into(), 1, 1, crate::DataTextureFormat::R32i, vec![0; 4]).unwrap();
        world.data_textures.set("palette".into(), 1, 1, crate::DataTextureFormat::Rgba8, vec![0; 4]).unwrap();
        let data = |id: &str| Some(ShaderTextureSource::Data(id.into()));
        world.set_shader_texture("land", "heights", data("heights")).unwrap();
        assert!(world.set_shader_texture("land", "heights", data("palette")).unwrap_err().starts_with("SHADER_TEXTURE_TYPE"));
        assert!(world.set_shader_texture("land", "heights", data("missing")).unwrap_err().starts_with("DATA_TEXTURE_MISSING"));
        assert!(
            world
                .set_shader_texture("land", "heights", Some(ShaderTextureSource::Asset("texture://x".into())))
                .unwrap_err()
                .starts_with("SHADER_TEXTURE_TYPE")
        );
        assert!(world.set_shader_texture("land", "nothing", None).unwrap_err().starts_with("SHADER_SAMPLER_UNKNOWN"));
        assert!(
            world.remove_data_texture("heights").unwrap_err().starts_with("DATA_TEXTURE_BOUND"),
            "bound textures cannot vanish under a material"
        );
        world.set_shader_texture("land", "heights", None).unwrap();
        world.remove_data_texture("heights").unwrap();
    }
}
