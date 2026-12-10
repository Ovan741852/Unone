//! The `api.texture` data texture descriptors. Their bindings are in
//! runtime/bindings/texture.rs.

use super::{descriptor, parameter};
use crate::api::ApiDescriptor;

pub(super) fn descriptors() -> Vec<ApiDescriptor> {
    vec![
        descriptor(
            "texture.set",
            "presentation",
            "Create or replace a runtime data texture that mesh shader materials sample.",
            "Lookup tables, palettes, height/flag maps and other per-texel data a vertex or fragment stage reads with texelFetch or texture.",
            "Not for authored images: declare texture2d assets. The engine keeps the texels immutable and does not interpret them.",
            vec![
                parameter("id", "string", "1..128 UTF-8 bytes"),
                parameter(
                    "texture",
                    "DataTexture",
                    "{width,height,format,data}; width/height 1..4096; format rgba8|r32i|rgba32i|r32f|rgba32f; data holds exactly width*height little-endian texels (row-major, first row first)",
                ),
            ],
            "nil",
            vec!["Replace presentation data"],
            "Identical texels keep the revision. Observations carry width, height, format and revision only; official hosts receive memory views. Applying a new scene clears data textures.",
            vec![
                "DATA_TEXTURE_INVALID",
                "DATA_TEXTURE_LIMIT: 64 textures / 64 MiB per world; 16 MiB per texture",
                "UI_PURE_VIEW inside renderItem",
            ],
            "api.texture.set('heights',{width=128,height=128,format='r32i',data=heights})",
            vec!["texture.update", "texture.remove", "shader.setTexture"],
        ),
        descriptor(
            "texture.update",
            "presentation",
            "Replace one rectangle of a data texture's texels.",
            "Terrain edits, palette changes and other local updates without resubmitting the whole texture.",
            "The region must lie inside the texture; changing its size or format needs texture.set.",
            vec![
                parameter("id", "string", "Existing data texture"),
                parameter("region", "DataTextureRegion", "{x,y,width,height,data}; data holds exactly the region's texels"),
            ],
            "nil",
            vec!["Replace presentation data"],
            "An unchanged region keeps the revision; any change allocates a new one.",
            vec!["DATA_TEXTURE_MISSING", "DATA_TEXTURE_INVALID", "UI_PURE_VIEW inside renderItem"],
            "api.texture.update('heights',{x=4,y=9,width=1,height=1,data=cell})",
            vec!["texture.set"],
        ),
        descriptor(
            "texture.remove",
            "presentation",
            "Remove a runtime data texture.",
            "Release a texture no material reads any longer.",
            "A texture bound to a material sampler cannot be removed; unbind it with shader.setTexture first.",
            vec![parameter("id", "string", "Existing data texture")],
            "nil",
            vec!["Replace presentation data"],
            "Takes effect in the next observation.",
            vec!["DATA_TEXTURE_MISSING", "DATA_TEXTURE_BOUND", "UI_PURE_VIEW inside renderItem"],
            "api.texture.remove('heights')",
            vec!["texture.set", "shader.setTexture"],
        ),
    ]
}
