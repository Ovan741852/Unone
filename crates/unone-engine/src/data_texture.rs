//! Runtime data textures: texel arrays a game builds in Luau for shader
//! materials to sample -- lookup tables, palettes, height and flag maps. Like
//! geometry3d meshes, the engine validates the bytes once and keeps them
//! immutable; observations identify a texture by its shape and revision, and
//! hosts receive the bytes through their transport.
use base64::Engine;
use serde::{Deserialize, Serialize, ser::SerializeStruct};
use std::sync::{Arc, OnceLock};

pub const MAX_DATA_TEXTURES: usize = 64;
pub const MAX_DATA_TEXTURE_SIZE: u32 = 4096;
pub const MAX_DATA_TEXTURE_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_WORLD_DATA_TEXTURE_BYTES: usize = 64 * 1024 * 1024;

/// Texel layout, little-endian. Integer formats are read exactly with
/// `texelFetch` from an `int` sampler; the others from a `float` sampler.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum DataTextureFormat {
    /// Four bytes per texel, read as 0..1.
    Rgba8,
    R32i,
    Rgba32i,
    R32f,
    Rgba32f,
}
impl DataTextureFormat {
    pub fn texel_bytes(self) -> usize {
        match self {
            Self::Rgba8 | Self::R32i | Self::R32f => 4,
            Self::Rgba32i | Self::Rgba32f => 16,
        }
    }
    pub fn integer(self) -> bool {
        matches!(self, Self::R32i | Self::Rgba32i)
    }
}

#[derive(Debug, Clone)]
pub struct DataTexture {
    pub width: u32,
    pub height: u32,
    pub format: DataTextureFormat,
    pub bytes: Arc<[u8]>,
    /// Changes exactly when the texels or shape change.
    pub revision: u64,
    pub(crate) encoded: Arc<OnceLock<String>>,
}
impl DataTexture {
    /// Base64 texels for hosts without memory views, encoded once per revision.
    pub fn encoded(&self) -> &str {
        self.encoded.get_or_init(|| base64::engine::general_purpose::STANDARD.encode(&self.bytes))
    }
}
/// Canonical form: shape and revision, never the texels.
impl Serialize for DataTexture {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut s = serializer.serialize_struct("DataTexture", 4)?;
        s.serialize_field("width", &self.width)?;
        s.serialize_field("height", &self.height)?;
        s.serialize_field("format", &self.format)?;
        s.serialize_field("revision", &self.revision)?;
        s.end()
    }
}

pub(crate) fn invalid(message: &str) -> String {
    format!("DATA_TEXTURE_INVALID: {message}")
}

/// A texel rectangle within a texture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DataTextureRegion {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}
