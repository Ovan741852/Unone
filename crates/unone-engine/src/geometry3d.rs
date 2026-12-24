//! Retained world-space meshes built at runtime. The game owns the vertex data
//! and its meaning; the engine validates it once and keeps it until it changes,
//! and the host's camera places it on the GPU. Moving the camera therefore
//! costs no vertex work in Luau, unlike preprojected `projected` geometry.
use crate::{Transform3DData, Vec3, shader::ShaderAttribute};
use base64::Engine;
use serde::{Deserialize, Serialize, ser::SerializeStruct};
use std::sync::{Arc, OnceLock};

pub const GEOMETRY3D_FORMAT: &str = "f32le-p3-uv2-rgba4-u32-v1";
/// position.xyz, uv (v0 at the bottom, as for mesh assets), linear RGBA 0..1.
pub const GEOMETRY3D_VERTEX_BYTES: usize = 36;
pub const GEOMETRY3D_BILLBOARD_FORMAT: &str = "f32le-p3-o2-uv2-rgba4-u32-v1";
/// Screen billboards: anchor position.xyz, pixel offset.xy (+x right, +y down),
/// uv, linear RGBA 0..1.
pub const GEOMETRY3D_BILLBOARD_VERTEX_BYTES: usize = 44;
pub const GEOMETRY3D_ATTRIBUTE_FORMAT: &str = "f32le-p3-uv2-rgba4-attr-u32-v1";
// Meshes whose shader material declares attributes: position.xyz, uv, linear
// RGBA 0..1, then each declared attribute in order as finite floats.
/// The largest vertex layout, for bounding buffers before they are copied.
pub const MAX_GEOMETRY3D_VERTEX_BYTES: usize = GEOMETRY3D_VERTEX_BYTES + 4 * crate::shader::MAX_SHADER_ATTRIBUTE_FLOATS;
pub const MAX_GEOMETRY3D_MESHES: usize = 1024;
pub const MAX_GEOMETRY3D_VERTICES: usize = 262_144;
pub const MAX_GEOMETRY3D_INDICES: usize = 1_572_864;
pub const MAX_WORLD_GEOMETRY3D_VERTICES: usize = 2_097_152;
/// Placements per mesh, drawn as GPU instances of one mesh.
pub const MAX_GEOMETRY3D_INSTANCES: usize = 4096;
pub const GEOMETRY3D_INSTANCE_FORMAT: &str = "f32le-axes3-p3-rgba4-v1";
/// One copy of `setInstances`: where the mesh's local x, y and z axes land (three xyz columns of an affine matrix,
/// so any pose, sheared or mirrored), its position, then tint r, g, b and opacity in 0..1.
pub const GEOMETRY3D_INSTANCE_BYTES: usize = 64;
const MAX_COORDINATE: f32 = 1_000_000.0;
const MAX_UV: f32 = 65_536.0;
const MAX_PIXEL_OFFSET: f32 = 65_536.0;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Geometry3DBlend {
    /// Writes depth; texture alpha is ignored.
    #[default]
    Opaque,
    /// Writes depth; discards fragments whose alpha is below `alpha_cutoff`.
    Cutout,
    /// Alpha-blended over earlier draws without writing depth, in `order`.
    Transparent,
    /// Adds color times alpha to earlier draws without writing depth, in
    /// `order`: light, glow and energy that only ever brighten the picture.
    Additive,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Geometry3DFilter {
    Nearest,
    #[default]
    Linear,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Geometry3DAddress {
    #[default]
    Clamp,
    Repeat,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Geometry3DBillboard {
    /// Vertices are world positions.
    #[default]
    None,
    /// Each vertex is a world anchor plus a pixel offset: sprites, labels and
    /// markers that keep their pixel size and face the screen at any distance.
    Screen,
}

/// Unlit appearance: texture (when declared) times vertex color.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Geometry3DMaterial {
    #[serde(default)]
    pub blend: Geometry3DBlend,
    #[serde(default = "default_cutoff")]
    pub alpha_cutoff: f32,
    #[serde(default)]
    pub double_sided: bool,
    #[serde(default)]
    pub filter: Geometry3DFilter,
    #[serde(default)]
    pub address: Geometry3DAddress,
    /// Draw order among transparent and additive meshes; opaque meshes rely on depth.
    #[serde(default)]
    pub order: i32,
    #[serde(default)]
    pub billboard: Geometry3DBillboard,
    /// World units the depth test moves toward the camera without moving the
    /// image, so a standing sprite is not cut by the ground behind its anchor.
    #[serde(default)]
    pub depth_bias: f32,
    /// A declared `scene.shader_materials` ID shading the mesh, optionally with
    /// its own vertex stage and per-vertex attributes. Billboards keep the
    /// built-in material.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shader: Option<String>,
}
fn default_cutoff() -> f32 {
    0.5
}
impl Default for Geometry3DMaterial {
    fn default() -> Self {
        Self {
            blend: Geometry3DBlend::Opaque,
            alpha_cutoff: default_cutoff(),
            double_sided: false,
            filter: Geometry3DFilter::Linear,
            address: Geometry3DAddress::Clamp,
            order: 0,
            billboard: Geometry3DBillboard::None,
            depth_bias: 0.0,
            shader: None,
        }
    }
}
impl Geometry3DMaterial {
    /// Vertex bytes and format when the shader declares `attribute_floats`
    /// extra floats per vertex.
    pub fn layout(&self, attribute_floats: usize) -> (usize, &'static str) {
        match (self.billboard, attribute_floats) {
            (Geometry3DBillboard::Screen, _) => (GEOMETRY3D_BILLBOARD_VERTEX_BYTES, GEOMETRY3D_BILLBOARD_FORMAT),
            (_, 0) => (GEOMETRY3D_VERTEX_BYTES, GEOMETRY3D_FORMAT),
            (_, n) => (GEOMETRY3D_VERTEX_BYTES + 4 * n, GEOMETRY3D_ATTRIBUTE_FORMAT),
        }
    }
}

/// A mesh and its placements. Bytes are immutable and shared by snapshots;
/// `revision` changes only when the mesh content (not its placement) changes.
#[derive(Debug, Clone)]
pub struct Geometry3D {
    pub texture: Option<String>,
    pub material: Geometry3DMaterial,
    /// One transform per drawn instance of the mesh.
    pub transforms: Vec<Transform3DData>,
    /// One colour per transform (tint r, g, b, then opacity) that multiplies the vertex colours of that instance;
    /// empty while every instance is white and opaque.
    pub colors: Vec<[f32; 4]>,
    /// Packed copies from `setInstances`, drawn in place of `transforms` (then empty).
    pub instances: Option<Geometry3DInstances>,
    pub visible: bool,
    pub vertices: Arc<[u8]>,
    pub indices: Arc<[u8]>,
    pub revision: u64,
    /// Floats per vertex the shader material declares after the color.
    attribute_floats: usize,
    encoded: Arc<OnceLock<[String; 2]>>,
}

/// The packed copies of one mesh (`setInstances`). Like mesh bytes, they never enter observations or their digest:
/// the canonical form is their count and a revision that changes exactly when the bytes change, and hosts receive the
/// bytes through their transport.
#[derive(Debug, Clone)]
pub struct Geometry3DInstances {
    pub count: usize,
    pub bytes: Arc<[u8]>,
    pub revision: u64,
    encoded: Arc<OnceLock<String>>,
}

impl Geometry3DInstances {
    /// Base64 bytes for hosts without memory views, encoded once per revision.
    pub fn data(&self) -> &str {
        self.encoded.get_or_init(|| base64::engine::general_purpose::STANDARD.encode(&self.bytes))
    }
}

impl Serialize for Geometry3DInstances {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut s = serializer.serialize_struct("Geometry3DInstances", 3)?;
        s.serialize_field("format", GEOMETRY3D_INSTANCE_FORMAT)?;
        s.serialize_field("count", &self.count)?;
        s.serialize_field("revision", &self.revision)?;
        s.end()
    }
}

/// Checks packed copies: axes and position finite within +/-1000000, tint and opacity in 0..1. A mirrored or
/// singular matrix is allowed; mirrored copies of a single-sided mesh show its back.
fn validate_instances(bytes: &[u8]) -> Result<(), String> {
    for (copy, record) in bytes.chunks_exact(GEOMETRY3D_INSTANCE_BYTES).enumerate() {
        for (float, value) in record.chunks_exact(4).enumerate() {
            let value = f32::from_le_bytes(value.try_into().expect("four bytes"));
            let (fits, rule) = match float {
                0..12 => (value.is_finite() && value.abs() <= MAX_COORDINATE, "finite within +/-1000000"),
                _ => ((0.0..=1.0).contains(&value), "in 0..1"),
            };
            if !fits {
                let part = ["x axis", "y axis", "z axis", "position", "color"][(float / 3).min(4)];
                let axis = if float < 12 { ["x", "y", "z"][float % 3] } else { ["r", "g", "b", "a"][float - 12] };
                return Err(invalid(format!(
                    "instance {copy} (bytes {}..{}): {part}.{axis} is {value}; it must be {rule}",
                    copy * GEOMETRY3D_INSTANCE_BYTES,
                    (copy + 1) * GEOMETRY3D_INSTANCE_BYTES
                )));
            }
        }
    }
    Ok(())
}

/// Where a mesh draws. Canonical observations publish placements apart from
/// mesh content, so moving a mesh never re-encodes or re-hashes its vertices.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Geometry3DPlacement {
    pub transforms: Vec<Transform3DData>,
    /// Per transform: tint r, g, b and opacity. Left out while every instance is white and opaque.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub colors: Vec<[f32; 4]>,
    pub visible: bool,
}

/// Validated content for `World::set_geometry3d`, before a revision is issued.
#[derive(Debug, Clone)]
pub struct Geometry3DContent {
    pub texture: Option<String>,
    pub material: Geometry3DMaterial,
    pub transform: Transform3DData,
    pub visible: bool,
    pub vertices: Vec<u8>,
    pub indices: Vec<u8>,
}

fn invalid(message: impl std::fmt::Display) -> String {
    format!("GEOMETRY3D_INVALID: {message}")
}

/// Float `field` of a vertex record: its name as the game wrote it, and the
/// largest magnitude it may hold; colors are 0..1 instead.
fn vertex_field(field: usize, billboard: bool, attributes: &[ShaderAttribute]) -> (String, std::ops::RangeInclusive<f32>) {
    let within = |limit: f32| -limit..=limit;
    let any = f32::MIN..=f32::MAX;
    // Billboards carry a pixel offset after the anchor and declared
    // attributes follow the color; position, uv and color are shared.
    let shared = match field {
        0..=2 => return (format!("position.{}", ["x", "y", "z"][field]), within(MAX_COORDINATE)),
        3 | 4 if billboard => return (format!("offset.{}", ["x", "y"][field - 3]), within(MAX_PIXEL_OFFSET)),
        _ => field - if billboard { 5 } else { 3 },
    };
    match shared {
        0 | 1 => (format!("uv.{}", ["u", "v"][shared]), within(MAX_UV)),
        2..=5 => (format!("color.{}", ["r", "g", "b", "a"][shared - 2]), 0.0..=1.0),
        _ => {
            let mut float = shared - 6;
            for attribute in attributes {
                if float < usize::from(attribute.size) {
                    return (format!("attribute {}[{float}]", attribute.name), any);
                }
                float -= usize::from(attribute.size);
            }
            unreachable!("the stride holds exactly the declared floats")
        }
    }
}

/// What one vertex holds, for a buffer whose length does not fit it.
fn vertex_layout(billboard: bool, attributes: &[ShaderAttribute]) -> String {
    let mut fields = vec!["position.xyz".to_string()];
    if billboard {
        fields.push("pixel offset.xy".into());
    }
    fields.push("uv".into());
    fields.push("color.rgba".into());
    fields.extend(attributes.iter().map(|a| format!("{} ({} floats)", a.name, a.size)));
    fields.join(", ")
}

pub(crate) fn validate_id(id: &str) -> Result<(), String> {
    if id.is_empty() || id.len() > 128 {
        return Err(invalid("id must contain 1..128 UTF-8 bytes"));
    }
    Ok(())
}

pub(crate) fn validate_transform(transform: &Transform3DData) -> Result<(), String> {
    let finite = |v: Vec3| [v.x, v.y, v.z].iter().all(|n| n.is_finite() && n.abs() <= f64::from(MAX_COORDINATE));
    if !finite(transform.position)
        || !finite(transform.rotation)
        || !finite(transform.scale)
        || [transform.scale.x, transform.scale.y, transform.scale.z].iter().any(|s| *s < 0.)
    {
        return Err(invalid("finite transform within +/-1000000 and nonnegative scale required"));
    }
    Ok(())
}

impl Geometry3DContent {
    /// Checks the content against its layout: the shader material's declared
    /// `attributes` follow each vertex's color. An error names the first vertex,
    /// field and value that broke it: the buffer is opaque to its author, so
    /// "some value is out of range" would leave thousands of floats to search.
    pub fn validate(&self, attributes: &[ShaderAttribute]) -> Result<(), String> {
        let attribute_floats = attributes.iter().map(|a| usize::from(a.size)).sum();
        if self.texture.as_ref().is_some_and(|t| t.is_empty() || t.len() > 256) {
            return Err(invalid("texture asset ID must contain 1..256 UTF-8 bytes"));
        }
        let m = &self.material;
        if !m.alpha_cutoff.is_finite()
            || !(0.0..=1.0).contains(&m.alpha_cutoff)
            || !(-32768..=32767).contains(&m.order)
            || !m.depth_bias.is_finite()
            || m.depth_bias.abs() > MAX_COORDINATE
        {
            return Err(invalid("alpha_cutoff in 0..1, order in -32768..32767 and finite depth_bias required"));
        }
        if m.billboard == Geometry3DBillboard::Screen && m.shader.is_some() {
            return Err(invalid("screen billboards keep the built-in material"));
        }
        validate_transform(&self.transform)?;
        let (vertices, indices, stride) = (&self.vertices, &self.indices, m.layout(attribute_floats).0);
        let billboard = m.billboard == Geometry3DBillboard::Screen;
        if !vertices.len().is_multiple_of(stride) {
            return Err(invalid(format!(
                "vertices hold {} bytes, which is not a whole number of {stride}-byte vertices; this material's vertex is f32LE {}",
                vertices.len(),
                vertex_layout(billboard, attributes)
            )));
        }
        if !indices.len().is_multiple_of(4) {
            return Err(invalid(format!("indices hold {} bytes, which is not a whole number of 4-byte u32LE indices", indices.len())));
        }
        let (vertex_count, index_count) = (vertices.len() / stride, indices.len() / 4);
        if !(3..=MAX_GEOMETRY3D_VERTICES).contains(&vertex_count) {
            return Err(invalid(format!("{vertex_count} vertices; a mesh has 3..{MAX_GEOMETRY3D_VERTICES}")));
        }
        if !(3..=MAX_GEOMETRY3D_INDICES).contains(&index_count) || !index_count.is_multiple_of(3) {
            return Err(invalid(format!("{index_count} indices; triangles need a multiple of 3 from 3 to {MAX_GEOMETRY3D_INDICES}")));
        }
        self.validate_vertices(stride, attributes)?;
        let indices = indices.chunks_exact(4).map(|i| u32::from_le_bytes(i.try_into().unwrap()));
        if let Some((at, index)) = indices.enumerate().find(|(_, index)| *index as usize >= vertex_count) {
            return Err(invalid(format!(
                "index {at} is {index}, but the mesh has {vertex_count} vertices, numbered 0..{}",
                vertex_count - 1
            )));
        }
        Ok(())
    }

    fn validate_vertices(&self, stride: usize, attributes: &[ShaderAttribute]) -> Result<(), String> {
        let billboard = self.material.billboard == Geometry3DBillboard::Screen;
        let ranges: Vec<_> = (0..stride / 4).map(|field| vertex_field(field, billboard, attributes).1).collect();
        let value = |n: &[u8]| f32::from_le_bytes(n.try_into().unwrap());
        // Nearly every mesh is sound and a game may send hundreds a second, so that answer takes no allocation.
        let sound = |record: &[u8]| record.chunks_exact(4).zip(&ranges).all(|(n, range)| range.contains(&value(n)));
        // The floats outside their range; NaN is inside none.
        let broken = |record: &[u8]| -> Vec<(usize, f32)> {
            record.chunks_exact(4).map(value).enumerate().filter(|(field, n)| !ranges[*field].contains(n)).collect()
        };
        let mut records = self.vertices.chunks_exact(stride).enumerate();
        let Some((vertex, record)) = records.find(|(_, record)| !sound(record)) else {
            return Ok(());
        };
        let fields = broken(record);
        let more = records.filter(|(_, record)| !sound(record)).count();
        // Every field of this vertex that broke the same limit, so that fixing the first does not only uncover the next.
        let range = &ranges[fields[0].0];
        let same: Vec<_> = fields.iter().filter(|(field, _)| ranges[*field] == *range).collect();
        let named: Vec<_> = same.iter().map(|(field, n)| format!("{} is {n}", vertex_field(*field, billboard, attributes).0)).collect();
        let allowed = if *range.end() == f32::MAX { "finite".to_string() } else { format!("within {}..{}", range.start(), range.end()) };
        let subject = if named.len() == 1 { "it" } else { "each" };
        let others = if more == 0 { String::new() } else { format!(" ({more} later vertices are out of range too)") };
        let glow = match named[0].starts_with("color.") && same.iter().any(|(_, n)| *n > 1.) {
            true => ". For a glow, scale the colors into 0..1 and set material.blend to \"additive\"",
            false => "",
        };
        Err(invalid(format!("vertex {vertex} {}; {subject} must be {allowed}{others}. Vertices count from 0{glow}", named.join(", "))))
    }
    fn same_mesh(&self, other: &Geometry3D) -> bool {
        self.texture == other.texture
            && self.material == other.material
            && *self.vertices == *other.vertices
            && *self.indices == *other.indices
    }
}

impl Geometry3D {
    pub fn format(&self) -> &'static str {
        self.material.layout(self.attribute_floats).1
    }
    pub fn vertex_count(&self) -> usize {
        self.vertices.len() / self.material.layout(self.attribute_floats).0
    }
    pub fn index_count(&self) -> usize {
        self.indices.len() / 4
    }
    /// Base64 vertices and indices for hosts without memory views, encoded once
    /// per mesh generation.
    pub fn encoded(&self) -> &[String; 2] {
        self.encoded.get_or_init(|| {
            let engine = &base64::engine::general_purpose::STANDARD;
            [engine.encode(&self.vertices), engine.encode(&self.indices)]
        })
    }
    pub fn placement(&self) -> Geometry3DPlacement {
        Geometry3DPlacement { transforms: self.transforms.clone(), colors: self.colors.clone(), visible: self.visible }
    }
}

/// Canonical form: the content's shape and its deterministic revision, which
/// changes exactly when the bytes, texture or material change, as instance
/// batches identify theirs. The bytes themselves never enter observations or
/// their digest, so a large mesh costs no encoding or hashing per tick; hosts
/// receive them through their transport. Placement is published separately.
impl Serialize for Geometry3D {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut s = serializer.serialize_struct("Geometry3D", 5 + usize::from(self.texture.is_some()))?;
        s.serialize_field("format", self.format())?;
        if let Some(texture) = &self.texture {
            s.serialize_field("texture", texture)?;
        }
        s.serialize_field("material", &self.material)?;
        s.serialize_field("vertex_count", &self.vertex_count())?;
        s.serialize_field("index_count", &self.index_count())?;
        s.serialize_field("revision", &self.revision)?;
        s.end()
    }
}

impl crate::world::World {
    /// The attributes a material's shader adds to each vertex (none without a shader).
    fn geometry3d_attributes(&self, material: &Geometry3DMaterial) -> Result<&[ShaderAttribute], String> {
        Ok(match &material.shader {
            None => &[][..],
            Some(shader) => {
                &self
                    .shader_materials
                    .get(shader)
                    .ok_or_else(|| format!("SHADER_MATERIAL_UNKNOWN: '{shader}' is not declared in scene.shader_materials"))?
                    .attributes
            }
        })
    }

    /// Bytes per vertex of a mesh drawn with `material`.
    pub(crate) fn geometry3d_vertex_bytes(&self, material: &Geometry3DMaterial) -> Result<usize, String> {
        let attributes = self.geometry3d_attributes(material)?;
        Ok(material.layout(attributes.iter().map(|a| usize::from(a.size)).sum()).0)
    }

    pub(crate) fn set_geometry3d(&mut self, id: String, content: Geometry3DContent) -> Result<(), String> {
        validate_id(&id)?;
        // Scene materials are fixed until the next scene, which clears meshes,
        // so the layout resolved here stays valid for the mesh's lifetime.
        let attributes = self.geometry3d_attributes(&content.material)?;
        // The call is often one shared function, so its line does not say which mesh: the error does.
        content.validate(attributes).map_err(|error| match error.strip_prefix("GEOMETRY3D_INVALID: ") {
            Some(reason) => invalid(format!("mesh \"{id}\": {reason}")),
            None => error,
        })?;
        let attribute_floats = attributes.iter().map(|a| usize::from(a.size)).sum();
        if let Some(current) = self.geometry3d.get_mut(&id)
            && content.same_mesh(current)
        {
            // Placement-only change: keep the mesh generation and its encoding.
            current.transforms = vec![content.transform];
            current.colors.clear();
            current.instances = None;
            current.visible = content.visible;
            return Ok(());
        }
        if !self.geometry3d.contains_key(&id) && self.geometry3d.len() >= MAX_GEOMETRY3D_MESHES {
            return Err("GEOMETRY3D_LIMIT: at most 1024 meshes per world".into());
        }
        let stride = content.material.layout(attribute_floats).0;
        let others: usize = self.geometry3d.iter().filter(|(key, _)| **key != id).map(|(_, mesh)| mesh.vertex_count()).sum();
        if others + content.vertices.len() / stride > MAX_WORLD_GEOMETRY3D_VERTICES {
            return Err("GEOMETRY3D_LIMIT: at most 2097152 vertices per world".into());
        }
        let revision = self.geometry3d_revision.checked_add(1).ok_or("GEOMETRY3D_REVISION_LIMIT")?;
        self.geometry3d_revision = revision;
        self.geometry3d.insert(
            id,
            Geometry3D {
                texture: content.texture,
                material: content.material,
                transforms: vec![content.transform],
                colors: Vec::new(),
                instances: None,
                visible: content.visible,
                vertices: content.vertices.into(),
                indices: content.indices.into(),
                revision,
                attribute_floats,
                encoded: Arc::new(OnceLock::new()),
            },
        );
        Ok(())
    }

    pub(crate) fn set_geometry3d_transform(&mut self, id: &str, transform: Transform3DData) -> Result<(), String> {
        self.set_geometry3d_transforms(id, vec![transform], Vec::new())
    }

    /// Draws one mesh at every transform, as GPU instances. `colors` is empty (every instance white and opaque) or
    /// holds one tint r, g, b and opacity per transform, each in 0..1.
    pub(crate) fn set_geometry3d_transforms(
        &mut self,
        id: &str,
        transforms: Vec<Transform3DData>,
        mut colors: Vec<[f32; 4]>,
    ) -> Result<(), String> {
        if transforms.len() > MAX_GEOMETRY3D_INSTANCES {
            return Err("GEOMETRY3D_LIMIT: at most 4096 transforms per mesh".into());
        }
        for transform in &transforms {
            validate_transform(transform)?;
        }
        if !colors.is_empty() && colors.len() != transforms.len() {
            return Err(invalid(format!("{} colors for {} transforms; give one per transform", colors.len(), transforms.len())));
        }
        if colors.iter().flatten().any(|c| !(0.0..=1.0).contains(c)) {
            return Err(invalid("tint and opacity must be in 0..1"));
        }
        if colors.iter().all(|c| *c == [1.0; 4]) {
            colors.clear();
        }
        let mesh = self.geometry3d.get_mut(id).ok_or_else(|| format!("GEOMETRY3D_MISSING: {id}"))?;
        mesh.transforms = transforms;
        mesh.colors = colors;
        mesh.instances = None;
        Ok(())
    }

    /// Draws one mesh once per packed record of `GEOMETRY3D_INSTANCE_BYTES`, as GPU instances, in place of its
    /// transforms. Identical bytes keep the revision, so hosts reread nothing.
    pub(crate) fn set_geometry3d_instances(&mut self, id: &str, bytes: Vec<u8>) -> Result<(), String> {
        if !bytes.len().is_multiple_of(GEOMETRY3D_INSTANCE_BYTES) {
            return Err(invalid(format!("instances need whole {GEOMETRY3D_INSTANCE_BYTES}-byte records, got {} bytes", bytes.len())));
        }
        let count = bytes.len() / GEOMETRY3D_INSTANCE_BYTES;
        if count > MAX_GEOMETRY3D_INSTANCES {
            return Err("GEOMETRY3D_LIMIT: at most 4096 instances per mesh".into());
        }
        let mesh = self.geometry3d.get_mut(id).ok_or_else(|| format!("GEOMETRY3D_MISSING: {id}"))?;
        validate_instances(&bytes).map_err(|error| match error.strip_prefix("GEOMETRY3D_INVALID: ") {
            Some(reason) => invalid(format!("mesh \"{id}\": {reason}")),
            None => error,
        })?;
        mesh.transforms.clear();
        mesh.colors.clear();
        if mesh.instances.as_ref().is_some_and(|current| *current.bytes == *bytes) {
            return Ok(());
        }
        let revision = self.geometry3d_revision.checked_add(1).ok_or("GEOMETRY3D_REVISION_LIMIT")?;
        self.geometry3d_revision = revision;
        mesh.instances = Some(Geometry3DInstances { count, bytes: bytes.into(), revision, encoded: Arc::new(OnceLock::new()) });
        Ok(())
    }

    pub(crate) fn set_geometry3d_visible(&mut self, id: &str, visible: bool) -> Result<(), String> {
        self.geometry3d.get_mut(id).ok_or_else(|| format!("GEOMETRY3D_MISSING: {id}"))?.visible = visible;
        Ok(())
    }

    pub(crate) fn remove_geometry3d(&mut self, id: &str) -> Result<(), String> {
        self.geometry3d.remove(id).map(|_| ()).ok_or_else(|| format!("GEOMETRY3D_MISSING: {id}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    pub(crate) fn quad() -> (Vec<u8>, Vec<u8>) {
        let mut vertices = Vec::new();
        for (x, z) in [(0f32, 0f32), (1., 0.), (0., 1.), (1., 1.)] {
            for n in [x, 0., z, x, z, 1., 1., 1., 1.] {
                vertices.extend_from_slice(&n.to_le_bytes());
            }
        }
        let indices = [0u32, 2, 1, 1, 2, 3].iter().flat_map(|i| i.to_le_bytes()).collect();
        (vertices, indices)
    }
    fn content(vertices: Vec<u8>, indices: Vec<u8>) -> Geometry3DContent {
        Geometry3DContent {
            texture: Some("texture://ground".into()),
            material: Geometry3DMaterial::default(),
            transform: Transform3DData::default(),
            visible: true,
            vertices,
            indices,
        }
    }
    fn records(copies: &[[f32; 16]]) -> Vec<u8> {
        copies.iter().flatten().flat_map(|f| f.to_le_bytes()).collect()
    }
    #[test]
    fn packed_instances_replace_transforms_keep_their_revision_while_unchanged_and_refuse_bad_values() {
        let mut world = crate::world::World::default();
        let (vertices, indices) = quad();
        world.set_geometry3d("blade".into(), content(vertices, indices)).unwrap();
        let mesh_revision = world.geometry3d["blade"].revision;
        // A sheared, mirrored copy and a faded one.
        let sheared = [2., 0., 0., 0.5, -1., 0., 0., 0., 1., 3., 0., 0., 1., 1., 1., 1.];
        let faded = [1., 0., 0., 0., 1., 0., 0., 0., 1., 0., 0., 0., 1., 0.8, 0.3, 0.5];
        world.set_geometry3d_instances("blade", records(&[sheared, faded])).unwrap();
        let mesh = &world.geometry3d["blade"];
        let first = mesh.instances.clone().unwrap();
        assert_eq!((first.count, mesh.revision, mesh.transforms.len()), (2, mesh_revision, 0));
        let snapshot = world.snapshot();
        assert_eq!(
            serde_json::to_value(&snapshot.geometry3d_instances["blade"]).unwrap(),
            serde_json::json!({
            "format": GEOMETRY3D_INSTANCE_FORMAT, "count": 2, "revision": first.revision})
        );
        assert_eq!(serde_json::to_value(&snapshot.geometry3d_placements["blade"]).unwrap()["transforms"], serde_json::json!([]));
        world.set_geometry3d_instances("blade", records(&[sheared, faded])).unwrap();
        assert_eq!(world.geometry3d["blade"].instances.as_ref().unwrap().revision, first.revision, "same bytes, same revision");
        world.set_geometry3d_instances("blade", records(&[faded])).unwrap();
        assert!(world.geometry3d["blade"].instances.as_ref().unwrap().revision > first.revision);
        world.set_geometry3d_instances("blade", Vec::new()).unwrap();
        assert_eq!(world.geometry3d["blade"].instances.as_ref().unwrap().count, 0, "zero copies draw nothing");
        // Each refusal names the mesh, the copy and the field, and leaves the copies as they were.
        let mut bad = faded;
        bad[4] = f32::NAN;
        let error = world.set_geometry3d_instances("blade", records(&[sheared, bad])).unwrap_err();
        assert!(error.contains("mesh \"blade\": instance 1 (bytes 64..128): y axis.y is NaN"), "{error}");
        bad = faded;
        bad[15] = 1.5;
        let error = world.set_geometry3d_instances("blade", records(&[bad])).unwrap_err();
        assert!(error.contains("color.a is 1.5; it must be in 0..1"), "{error}");
        assert!(world.set_geometry3d_instances("blade", vec![0; 63]).unwrap_err().contains("whole 64-byte records"));
        assert!(world.set_geometry3d_instances("blade", vec![0; 64 * 4097]).unwrap_err().starts_with("GEOMETRY3D_LIMIT"));
        assert!(world.set_geometry3d_instances("missing", records(&[faded])).unwrap_err().starts_with("GEOMETRY3D_MISSING"));
        assert_eq!(world.geometry3d["blade"].instances.as_ref().unwrap().count, 0);
        // Transforms replace the copies, and the copies replace transforms.
        world.set_geometry3d_transforms("blade", vec![Transform3DData::default()], Vec::new()).unwrap();
        assert!(world.geometry3d["blade"].instances.is_none());
        assert!(world.snapshot().geometry3d_instances.is_empty());
        world.set_geometry3d_instances("blade", records(&[sheared])).unwrap();
        assert!(world.geometry3d["blade"].transforms.is_empty());
    }
    #[test]
    fn placement_changes_keep_the_mesh_generation_and_content_changes_advance_it() {
        let mut world = crate::world::World::default();
        let (vertices, indices) = quad();
        world.set_geometry3d("ground".into(), content(vertices.clone(), indices.clone())).unwrap();
        let first = world.geometry3d["ground"].clone();
        let mut moved = content(vertices.clone(), indices.clone());
        moved.transform.position.x = 5.;
        world.set_geometry3d("ground".into(), moved).unwrap();
        assert_eq!(world.geometry3d["ground"].revision, first.revision);
        assert!(Arc::ptr_eq(&world.geometry3d["ground"].vertices, &first.vertices));
        assert_eq!(world.geometry3d["ground"].transforms[0].position.x, 5.);
        let tiles: Vec<_> = (0..9)
            .map(|i| {
                let mut t = Transform3DData::default();
                t.position.x = f64::from(i) * 128.;
                t
            })
            .collect();
        world.set_geometry3d_transforms("ground", tiles, Vec::new()).unwrap();
        assert_eq!((world.geometry3d["ground"].transforms.len(), world.geometry3d["ground"].revision), (9, first.revision));
        assert!(
            world.set_geometry3d_transforms("ground", vec![Transform3DData::default(); MAX_GEOMETRY3D_INSTANCES + 1], Vec::new()).is_err()
        );
        let mut changed = vertices.clone();
        changed[0..4].copy_from_slice(&2f32.to_le_bytes());
        world.set_geometry3d("ground".into(), content(changed, indices)).unwrap();
        assert_eq!(world.geometry3d["ground"].revision, first.revision + 1);
        let json = serde_json::to_value(&world.geometry3d["ground"]).unwrap();
        assert_eq!(json["vertex_count"], 4);
        assert_eq!(json["revision"], first.revision + 1);
        assert!(json.get("vertices").is_none() && json.get("indices").is_none(), "canonical meshes carry no bytes");
        let [encoded, _] = world.geometry3d["ground"].encoded();
        assert_eq!(base64::engine::general_purpose::STANDARD.decode(encoded).unwrap().len(), 4 * GEOMETRY3D_VERTEX_BYTES);
    }
    #[test]
    fn screen_billboards_use_their_own_vertex_layout() {
        let mut world = crate::world::World::default();
        let mut vertices = Vec::new();
        for (ox, oy) in [(-8f32, -16f32), (8., -16.), (-8., 0.), (8., 0.)] {
            for n in [1f32, 2., 3., ox, oy, 0., 0., 1., 1., 1., 1.] {
                vertices.extend_from_slice(&n.to_le_bytes());
            }
        }
        let indices: Vec<u8> = [0u32, 2, 1, 1, 2, 3].iter().flat_map(|i| i.to_le_bytes()).collect();
        let mut sprite = content(vertices.clone(), indices.clone());
        sprite.material.billboard = Geometry3DBillboard::Screen;
        sprite.material.depth_bias = 0.5;
        world.set_geometry3d("person".into(), sprite.clone()).unwrap();
        let json = serde_json::to_value(&world.geometry3d["person"]).unwrap();
        assert_eq!((json["format"].as_str().unwrap(), json["vertex_count"].as_u64().unwrap()), (GEOMETRY3D_BILLBOARD_FORMAT, 4));
        // The same bytes are not a whole number of plain 36-byte vertices.
        assert!(world.set_geometry3d("plain".into(), content(vertices.clone(), indices.clone())).is_err());
        let mut far = vertices.clone();
        far[12..16].copy_from_slice(&1e6f32.to_le_bytes());
        sprite.vertices = far;
        assert!(world.set_geometry3d("person".into(), sprite).unwrap_err().starts_with("GEOMETRY3D_INVALID"));
    }
    #[test]
    fn shader_meshes_take_the_vertex_layout_their_material_declares() {
        use crate::shader::{ShaderAttribute, ShaderMaterialDefinition};
        let mut world = crate::world::World::default();
        // Two declared attributes, cell (3 floats) and corner (1), follow the color.
        let mut vertices = Vec::new();
        for (x, z) in [(0f32, 0f32), (1., 0.), (0., 1.)] {
            for n in [x, 0., z, x, z, 1., 1., 1., 1., -70000., 2.5, 3., 4.] {
                vertices.extend_from_slice(&n.to_le_bytes());
            }
        }
        let indices: Vec<u8> = [0u32, 1, 2].iter().flat_map(|i| i.to_le_bytes()).collect();
        let mut mesh = content(vertices.clone(), indices.clone());
        mesh.material.shader = Some("exact".into());
        assert!(world.set_geometry3d("land".into(), mesh.clone()).unwrap_err().starts_with("SHADER_MATERIAL_UNKNOWN"));
        let exact = ShaderMaterialDefinition {
            fragment: "vec4 unoneShade(vec2 uv, vec4 color) { return color; }".into(),
            vertex: Some("vec4 unoneVertex(vec3 position, mat4 model) { return vec4(cell.xy, corner, 1.0); }".into()),
            uniforms: Default::default(),
            attributes: vec![ShaderAttribute { name: "cell".into(), size: 3 }, ShaderAttribute { name: "corner".into(), size: 1 }],
            varyings: vec![],
            samplers: Default::default(),
        };
        exact.validate().unwrap();
        crate::Shared::make_mut(&mut world.shader_materials).insert("exact".into(), exact.clone());
        world.set_geometry3d("land".into(), mesh.clone()).unwrap();
        let json = serde_json::to_value(&world.geometry3d["land"]).unwrap();
        assert_eq!((json["format"].as_str().unwrap(), json["vertex_count"].as_u64().unwrap()), (GEOMETRY3D_ATTRIBUTE_FORMAT, 3));
        assert_eq!(json["material"]["shader"].as_str(), Some("exact"));
        assert!(
            serde_json::to_value(Geometry3DMaterial::default()).unwrap().get("shader").is_none(),
            "plain materials keep their canonical form"
        );
        let mut nan = vertices.clone();
        nan[48..52].copy_from_slice(&f32::NAN.to_le_bytes());
        let mut bad = mesh.clone();
        bad.vertices = nan;
        assert!(world.set_geometry3d("land".into(), bad).unwrap_err().starts_with("GEOMETRY3D_INVALID"));
        // A material without attributes reads plain 36-byte vertices, so these do not fit.
        crate::Shared::make_mut(&mut world.shader_materials)
            .insert("plain".into(), ShaderMaterialDefinition { attributes: vec![], ..exact.clone() });
        let mut plain = mesh.clone();
        plain.material.shader = Some("plain".into());
        assert!(world.set_geometry3d("other".into(), plain).unwrap_err().starts_with("GEOMETRY3D_INVALID"));
        let mut billboard = mesh;
        billboard.material.billboard = Geometry3DBillboard::Screen;
        assert!(world.set_geometry3d("other".into(), billboard).unwrap_err().contains("billboards"));
        // Two attribute floats make 44-byte vertices, the billboard size: the
        // material, not the size, decides that field 3 is an attribute.
        let mut wide = Vec::new();
        for (x, z) in [(0f32, 0f32), (1., 0.), (0., 1.)] {
            for n in [x, 0., z, x, z, 1., 1., 1., 1., -70000., 1.] {
                wide.extend_from_slice(&n.to_le_bytes());
            }
        }
        crate::Shared::make_mut(&mut world.shader_materials).insert(
            "pair".into(),
            ShaderMaterialDefinition { attributes: vec![ShaderAttribute { name: "cell".into(), size: 2 }], ..exact },
        );
        let mut pair = content(wide, indices);
        pair.material.shader = Some("pair".into());
        world.set_geometry3d("pair".into(), pair).unwrap();
        assert_eq!(world.geometry3d["pair"].vertex_count(), 3);
    }
    #[test]
    fn an_invalid_mesh_names_the_vertex_field_and_value() {
        use crate::shader::ShaderAttribute;
        let error = |edit: &dyn Fn(&mut Geometry3DContent), attributes: &[ShaderAttribute]| {
            let (vertices, indices) = quad();
            let mut mesh = content(vertices, indices);
            edit(&mut mesh);
            mesh.validate(attributes).unwrap_err()
        };
        let put =
            |mesh: &mut Geometry3DContent, float: usize, n: f32| mesh.vertices[float * 4..float * 4 + 4].copy_from_slice(&n.to_le_bytes());
        assert_eq!(
            error(
                &|mesh| {
                    put(mesh, 9 + 6, 1.35);
                    put(mesh, 27 + 7, -2.);
                },
                &[]
            ),
            "GEOMETRY3D_INVALID: vertex 1 color.g is 1.35; it must be within 0..1 (1 later vertices are out of range too). Vertices count from 0. \
             For a glow, scale the colors into 0..1 and set material.blend to \"additive\""
        );
        let both = error(
            &|mesh| {
                put(mesh, 5, 1.35);
                put(mesh, 6, 1.08);
            },
            &[],
        );
        assert!(both.contains("vertex 0 color.r is 1.35, color.g is 1.08; each must be within 0..1. Vertices"), "{both}");
        let (vertices, indices) = quad();
        let mut mesh = content(vertices, indices);
        put(&mut mesh, 5, -1.);
        let named = crate::world::World::default().set_geometry3d("ring".into(), mesh).unwrap_err();
        assert_eq!(named, "GEOMETRY3D_INVALID: mesh \"ring\": vertex 0 color.r is -1; it must be within 0..1. Vertices count from 0");
        assert!(
            error(&|mesh| put(mesh, 18 + 2, f32::NAN), &[]).contains("vertex 2 position.z is NaN; it must be within -1000000..1000000.")
        );
        assert!(error(&|mesh| put(mesh, 4, 1e6), &[]).contains("vertex 0 uv.v is 1000000; it must be within -65536..65536"));
        assert!(
            error(&|mesh| mesh.indices[16..20].copy_from_slice(&9u32.to_le_bytes()), &[])
                .contains("index 4 is 9, but the mesh has 4 vertices, numbered 0..3")
        );
        assert!(error(&|mesh| mesh.indices.truncate(20), &[]).contains("5 indices; triangles need a multiple of 3"));
        assert!(error(&|mesh| mesh.vertices.truncate(72), &[]).contains("2 vertices; a mesh has 3..262144"));
        // The layout the material asks for, so the wrong writer can be found.
        let short = error(&|mesh| mesh.vertices.truncate(100), &[]);
        assert!(
            short.contains("100 bytes") && short.contains("36-byte vertices") && short.contains("position.xyz, uv, color.rgba"),
            "{short}"
        );
        let cell = [ShaderAttribute { name: "cell".into(), size: 2 }];
        assert!(
            error(&|_| (), &cell)
                .contains("44-byte vertices; this material's vertex is f32LE position.xyz, uv, color.rgba, cell (2 floats)")
        );
        let nan = error(
            &|mesh| {
                mesh.vertices = [0f32; 33].iter().flat_map(|n| n.to_le_bytes()).collect();
                mesh.indices = [0u32, 1, 2].iter().flat_map(|i| i.to_le_bytes()).collect();
                put(mesh, 11 + 10, f32::INFINITY);
            },
            &cell,
        );
        assert!(nan.contains("vertex 1 attribute cell[1] is inf; it must be finite."), "{nan}");
        let billboard = error(
            &|mesh| {
                mesh.material.billboard = Geometry3DBillboard::Screen;
                mesh.vertices = [0f32; 33].iter().flat_map(|n| n.to_le_bytes()).collect();
                mesh.indices = [0u32, 1, 2].iter().flat_map(|i| i.to_le_bytes()).collect();
                put(mesh, 4, 1e5);
            },
            &[],
        );
        assert!(billboard.contains("vertex 0 offset.y is 100000; it must be within -65536..65536"), "{billboard}");
    }
    #[test]
    fn additive_blending_is_a_material_choice() {
        let material: Geometry3DMaterial = serde_json::from_value(serde_json::json!({"blend":"additive","order":3})).unwrap();
        assert_eq!((material.blend, material.order), (Geometry3DBlend::Additive, 3));
        assert_eq!(serde_json::to_value(&material).unwrap()["blend"], "additive");
    }
    #[test]
    fn invalid_content_never_replaces_the_current_mesh() {
        let mut world = crate::world::World::default();
        let (vertices, indices) = quad();
        world.set_geometry3d("ground".into(), content(vertices.clone(), indices.clone())).unwrap();
        let mut nan = vertices.clone();
        nan[0..4].copy_from_slice(&f32::NAN.to_le_bytes());
        let mut color = vertices.clone();
        color[20..24].copy_from_slice(&1.5f32.to_le_bytes());
        let mut index = indices.clone();
        index[0..4].copy_from_slice(&9u32.to_le_bytes());
        for (v, i) in [
            (nan, indices.clone()),
            (color, indices.clone()),
            (vertices.clone(), index),
            (vertices[..35].to_vec(), indices.clone()),
            (vertices.clone(), indices[..8].to_vec()),
        ] {
            assert!(world.set_geometry3d("ground".into(), content(v, i)).unwrap_err().starts_with("GEOMETRY3D_INVALID"));
        }
        assert_eq!(world.geometry3d["ground"].revision, 1);
        let mut bad = Transform3DData::default();
        bad.scale.x = -1.;
        assert!(world.set_geometry3d_transform("ground", bad).is_err());
        assert!(world.set_geometry3d_visible("missing", false).unwrap_err().starts_with("GEOMETRY3D_MISSING"));
        world.remove_geometry3d("ground").unwrap();
        world.set_geometry3d("ground".into(), content(vertices, indices)).unwrap();
        assert_eq!(world.geometry3d["ground"].revision, 2, "a recreated mesh never reuses a revision");
    }
}
