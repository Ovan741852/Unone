//! Retained world-space meshes built at runtime. The game owns the vertex data
//! and its meaning; the engine validates it once and keeps it until it changes,
//! and the host's camera places it on the GPU. Moving the camera therefore
//! costs no vertex work in Luau, unlike preprojected `projected` geometry.
use crate::{
    shader::ShaderAttribute,
    values::{Transform3DData, Vec3},
};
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
/// Simpler versions of one mesh beside the full one.
pub const MAX_GEOMETRY3D_LEVELS: usize = 3;
pub const GEOMETRY3D_INSTANCE_FORMAT: &str = "f32le-axes3-p3-rgba4-v1";
/// One copy of `setInstances`: where the mesh's local x, y and z axes land (three xyz columns of an affine matrix,
/// so any pose, sheared or mirrored), its position, then tint r, g, b and opacity in 0..1.
pub const GEOMETRY3D_INSTANCE_BYTES: usize = 64;
pub(crate) const MAX_COORDINATE: f32 = 1_000_000.0;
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

/// Where everything a copy of a mesh draws stays, in the mesh's own coordinates (`setBounds`). A host may leave out the
/// copies whose bounds the camera does not see.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Geometry3DBounds {
    /// Around its vertices: the material's vertex stage puts each one where its transform does.
    Vertices,
    /// Inside a ball, wherever the vertex stage moves the vertices.
    Ball { center: [f32; 3], radius: f32 },
}

/// A simpler version of a mesh (`setLevels`): fewer triangles over the same vertices, for copies that are small in the
/// picture (level of detail).
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Geometry3DLevel {
    pub index_count: usize,
    /// Drawn while a copy's ball (its bounds) covers no more than this share of the picture's height.
    pub size: f32,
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
    /// Declared bounds. Without them a mesh whose material has a vertex stage of its own is always drawn.
    pub bounds: Option<Geometry3DBounds>,
    /// The batch it is drawn with (`setBatch`): see `crate::batch`.
    pub batch: Option<String>,
    pub vertices: Arc<[u8]>,
    /// The full mesh's indices, then those of each level.
    pub indices: Arc<[u8]>,
    /// Simpler versions, each with fewer triangles and for smaller copies than the one before.
    pub levels: Vec<Geometry3DLevel>,
    pub revision: u64,
    /// Floats per vertex the shader material declares after the color.
    pub(crate) attribute_floats: usize,
    pub(crate) encoded: Arc<OnceLock<[String; 2]>>,
}

/// The packed copies of one mesh (`setInstances`). Like mesh bytes, they never enter observations or their digest:
/// the canonical form is their count and a revision that changes exactly when the bytes change, and hosts receive the
/// bytes through their transport.
#[derive(Debug, Clone)]
pub struct Geometry3DInstances {
    pub count: usize,
    pub bytes: Arc<[u8]>,
    pub revision: u64,
    pub(crate) encoded: Arc<OnceLock<String>>,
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
pub(crate) fn validate_instances(bytes: &[u8]) -> Result<(), String> {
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bounds: Option<Geometry3DBounds>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub batch: Option<String>,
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

pub(crate) fn invalid(message: impl std::fmt::Display) -> String {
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
    pub(crate) fn same_mesh(&self, other: &Geometry3D) -> bool {
        self.texture == other.texture
            && self.material == other.material
            && *self.vertices == *other.vertices
            && *self.indices == other.indices[..other.index_count() * 4]
    }
}

impl Geometry3D {
    /// The levels its copies are drawn in. Copies that blend over each other do it in the order they are given, so they
    /// all stay in full detail.
    pub fn drawn_levels(&self) -> &[Geometry3DLevel] {
        if self.material.blend == Geometry3DBlend::Transparent { &[] } else { &self.levels }
    }
    pub fn format(&self) -> &'static str {
        self.material.layout(self.attribute_floats).1
    }
    pub fn vertex_bytes(&self) -> usize {
        self.material.layout(self.attribute_floats).0
    }
    pub fn vertex_count(&self) -> usize {
        self.vertices.len() / self.vertex_bytes()
    }
    /// How many copies it draws.
    pub fn copy_count(&self) -> usize {
        self.instances.as_ref().map_or(self.transforms.len(), |packed| packed.count)
    }
    /// Indices of the full mesh.
    pub fn index_count(&self) -> usize {
        self.indices.len() / 4 - self.levels.iter().map(|level| level.index_count).sum::<usize>()
    }
    /// Where the indices of the full mesh and of each level are.
    pub fn index_ranges(&self) -> impl Iterator<Item = std::ops::Range<u32>> + '_ {
        let counts = std::iter::once(self.index_count()).chain(self.levels.iter().map(|level| level.index_count));
        counts.scan(0, |end, count| {
            let start = *end;
            *end += count as u32;
            Some(start..*end)
        })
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
        Geometry3DPlacement {
            transforms: self.transforms.clone(),
            colors: self.colors.clone(),
            visible: self.visible,
            bounds: self.bounds,
            batch: self.batch.clone(),
        }
    }
    /// A mesh that looks as this one does and draws `vertices` once, where they are.
    pub(crate) fn joined(&self, vertices: Arc<[u8]>, indices: Arc<[u8]>, bounds: Option<Geometry3DBounds>, revision: u64) -> Self {
        Self {
            texture: self.texture.clone(),
            material: self.material.clone(),
            transforms: vec![Transform3DData::default()],
            colors: Vec::new(),
            instances: None,
            visible: true,
            bounds,
            batch: self.batch.clone(),
            vertices,
            indices,
            levels: Vec::new(),
            revision,
            attribute_floats: self.attribute_floats,
            encoded: Arc::new(OnceLock::new()),
        }
    }
}

/// Canonical form: the content's shape and its deterministic revision, which
/// changes exactly when the bytes, texture or material change, as instance
/// batches identify theirs. The bytes themselves never enter observations or
/// their digest, so a large mesh costs no encoding or hashing per tick; hosts
/// receive them through their transport. Placement is published separately.
impl Serialize for Geometry3D {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut s =
            serializer.serialize_struct("Geometry3D", 5 + usize::from(self.texture.is_some()) + usize::from(!self.levels.is_empty()))?;
        s.serialize_field("format", self.format())?;
        if let Some(texture) = &self.texture {
            s.serialize_field("texture", texture)?;
        }
        s.serialize_field("material", &self.material)?;
        s.serialize_field("vertex_count", &self.vertex_count())?;
        s.serialize_field("index_count", &self.index_count())?;
        if !self.levels.is_empty() {
            s.serialize_field("levels", &self.levels)?;
        }
        s.serialize_field("revision", &self.revision)?;
        s.end()
    }
}
