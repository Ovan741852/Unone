//! Where the GPU memory of the pictures goes, by who keeps them. What is missing from the whole (`gpu_bytes` of the frame
//! log) are buffers and what every frame draws into.
use serde_json::{Value, json};

use super::Renderer;

impl Renderer {
    pub(crate) fn picture_memory(&self) -> Value {
        let mut all = self.ui.picture_memory();
        all["world"] = kept(self.textures.resident());
        all
    }
}

/// How many textures, and their bytes.
pub(crate) fn kept<'a>(textures: impl Iterator<Item = &'a wgpu::Texture>) -> Value {
    let (count, bytes) = textures.fold((0, 0), |(count, bytes), texture| (count + 1, bytes + size(texture)));
    json!({ "count": count, "bytes": bytes })
}

fn size(texture: &wgpu::Texture) -> u64 {
    let block = u64::from(texture.format().block_copy_size(Some(wgpu::TextureAspect::All)).unwrap_or(4));
    let (wide, high) = texture.format().block_dimensions();
    let level = |level: u32| {
        let across = |pixels: u32, block: u32| u64::from((pixels >> level).max(1).div_ceil(block));
        across(texture.width(), wide) * across(texture.height(), high)
    };
    (0..texture.mip_level_count()).map(level).sum::<u64>() * block * u64::from(texture.depth_or_array_layers())
}
