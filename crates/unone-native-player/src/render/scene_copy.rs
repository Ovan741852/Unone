//! The picture as it is when the first mesh that reads it is due: its colour and its depth, for samplers whose source is
//! `{"scene": "color"}` or `{"scene": "depth"}`.
use unone_engine::ScenePicture;

use super::{Gpu, gpu::{DEPTH_FORMAT, FrameTargets}};

pub(super) struct SceneCopy {
    size: [u32; 2],
    color: wgpu::TextureView,
    depth: wgpu::TextureView,
}

impl SceneCopy {
    fn new(gpu: &Gpu) -> Self {
        let size @ [width, height] = gpu.scene_size();
        let texture = |label, format| {
            let texture = gpu.device().create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                // RENDER_ATTACHMENT: with MSAA both are resolved into it.
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            });
            texture.create_view(&Default::default())
        };
        Self { size, color: texture("native-scene-color", gpu.scene_format()), depth: texture("native-scene-depth", DEPTH_FORMAT) }
    }

    /// Keeps a copy as large as the scene while something reads it. True when the textures are others than before.
    pub(super) fn keep(held: &mut Option<Self>, gpu: &Gpu, wanted: bool) -> bool {
        if held.as_ref().map(|copy| copy.size) == wanted.then(|| gpu.scene_size()) {
            return false;
        }
        *held = wanted.then(|| Self::new(gpu));
        true
    }

    pub(super) fn view(&self, picture: ScenePicture) -> &wgpu::TextureView {
        match picture {
            ScenePicture::Color => &self.color,
            ScenePicture::Depth => &self.depth,
        }
    }

    /// Between the two halves of the world pass. `color` is what the pass draws into, or resolves to.
    pub(super) fn take(&self, encoder: &mut wgpu::CommandEncoder, color: &wgpu::TextureView, targets: &FrameTargets) {
        let [width, height] = self.size;
        let mut copy = |from: &wgpu::TextureView, to: &wgpu::TextureView| {
            let size = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
            encoder.copy_texture_to_texture(from.texture().as_image_copy(), to.texture().as_image_copy(), size);
        };
        copy(color, &self.color);
        if !targets.multisampled() {
            copy(targets.depth(), &self.depth);
            return;
        }
        targets.resolve_depth_into(encoder, &self.depth);
    }
}
