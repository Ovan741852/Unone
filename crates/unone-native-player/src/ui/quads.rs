//! The rectangles of the UI surface on the GPU: one instance each, and the pipeline that draws them.
use unone_engine::UiNode;

use super::{paints::Kind, raster::LeafBox};
use crate::gpu_code::{GpuDevice, Group, Program};

/// One drawn rectangle; see ui.wgsl, and `paints` for what draws it.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct Instance {
    rect: [f32; 4],
    window: [f32; 4],
    limits: [f32; 4],
    clip: [f32; 4],
    params: [f32; 4],
    tint: [f32; 4],
    /// Of a turned picture: how far its top edge falls and its left edge runs sideways, in clip space.
    slant: [f32; 2],
}
/// A surface-pixel rectangle's edges in clip space.
fn clip_space([w, h]: [u32; 2], [x, y, rw, rh]: [f64; 4]) -> [f32; 4] {
    let (w, h) = (f64::from(w), f64::from(h));
    [x / w * 2. - 1., 1. - y / h * 2., (x + rw) / w * 2. - 1., 1. - (y + rh) / h * 2.].map(|v| v as f32)
}
impl Instance {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn picture(
        surface: [u32; 2], dest: [f64; 4], slant: [f64; 2], window: [f64; 4], limits: [f64; 4], clip: [f64; 4],
        radius: f64, opacity: f64, [r, g, b]: [f64; 3],
    ) -> Self {
        let f = |v: [f64; 4]| v.map(|v| v as f32);
        Self {
            rect: clip_space(surface, dest), window: f(window), limits: f(limits), clip: f(clip),
            params: f([radius, opacity, 1., 0.]), tint: f([r, g, b, 1.]),
            slant: [(-slant[0] * 2. / f64::from(surface[1])) as f32, (slant[1] * 2. / f64::from(surface[0])) as f32],
        }
    }
    /// Its left and right edge and its top and bottom one, before it is turned, in surface pixels.
    pub(super) fn edges(&self, [w, h]: [u32; 2]) -> [[f64; 2]; 2] {
        let [left, top, right, bottom] = self.rect.map(f64::from);
        [[left, right].map(|x| (x + 1.) / 2. * f64::from(w)), [top, bottom].map(|y| (1. - y) / 2. * f64::from(h))]
    }
    /// The same of the upright rectangle around it.
    pub(super) fn around(&self, size @ [w, h]: [u32; 2]) -> [[f64; 2]; 2] {
        let sideways = f64::from(self.slant[1]) / 2. * f64::from(w);
        let down = -f64::from(self.slant[0]) / 2. * f64::from(h);
        let [[left, right], [top, bottom]] = self.edges(size).map(|[a, b]| [a.min(b), a.max(b)]);
        [[left + sideways.min(0.), right + sideways.max(0.)], [top + down.min(0.), bottom + down.max(0.)]]
    }
    /// What of it lies in `cut`, the left, top, right and bottom edge of a part of the surface in pixels. It may not be
    /// turned: only image batches are, and none stands in a scroll view.
    pub(super) fn within(mut self, [left, top, right, bottom]: [f64; 4], surface: [u32; 2]) -> Option<Self> {
        let cut = clip_space(surface, [left, top, right - left, bottom - top]);
        for axis in [0, 1] {
            // Downwards is the smaller number.
            let before = |a: f32, b: f32| if axis == 0 { a < b } else { a > b };
            let (from, to) = (self.rect[axis], self.rect[axis + 2]);
            let (near, far) = (if before(from, cut[axis]) { cut[axis] } else { from }, if before(cut[axis + 2], to) { cut[axis + 2] } else { to });
            if !before(near, far) {
                return None;
            }
            let [first, last] = [self.window[axis], self.window[axis + 2]].map(f64::from);
            let reads = |edge: f32| (first + (last - first) * f64::from(edge - from) / f64::from(to - from)) as f32;
            if near != from { (self.rect[axis], self.window[axis]) = (near, reads(near)); }
            if far != to { (self.rect[axis + 2], self.window[axis + 2]) = (far, reads(far)); }
        }
        Some(self)
    }
    pub(super) fn is_turned(&self) -> bool {
        self.slant != [0.; 2]
    }
    /// Where the middle of a pixel may lie, left to right and top to bottom, and be clear of the box it is cut at.
    pub(super) fn cut(&self) -> [[f64; 2]; 2] {
        let [x, y, w, h] = self.clip.map(f64::from);
        let soft = f64::from(self.params[0]).max(0.5);
        [[x + soft, x + w - soft], [y + soft, y + h - soft]]
    }
    /// What it reads from edge to edge, and what it may read, along an axis.
    pub(super) fn read(&self, axis: usize) -> ([f64; 2], [f64; 2]) {
        let ends = |list: &[f32; 4]| [list[axis], list[axis + 2]].map(f64::from);
        (ends(&self.window), ends(&self.limits))
    }
    pub(super) fn kind(&self) -> Kind {
        match self.params[2] {
            1. => Kind::Picture,
            2. => Kind::Box { border: self.params[3] > 0. },
            3. => Kind::Letter,
            _ => Kind::Tile,
        }
    }
    /// Its top left, top right and bottom left corners in surface pixels.
    #[cfg(test)]
    pub(super) fn corners(&self, [w, h]: [u32; 2]) -> [[f64; 2]; 3] {
        let [left, top, right, bottom] = self.rect;
        [[left, top], [right, top + self.slant[0]], [left + self.slant[1], bottom]]
            .map(|[x, y]| [(f64::from(x) + 1.) / 2. * f64::from(w), (1. - f64::from(y)) / 2. * f64::from(h)])
    }
    /// A filled and bordered rounded box; no picture is read.
    pub(super) fn shape(surface: [u32; 2], [x, y, w, h]: [f64; 4], fill: [f64; 4], (border, width): ([f64; 4], f64), radius: f64, opacity: f64) -> Self {
        let f = |v: [f64; 4]| v.map(|v| v as f32);
        // every pixel that a soft edge between two of them touches, and no other
        let [left, top, right, bottom] = [x.floor(), y.floor(), (x + w).ceil(), (y + h).ceil()];
        Self {
            rect: clip_space(surface, [left, top, right - left, bottom - top]), window: [0.; 4], limits: f(border), clip: f([x, y, w, h]),
            params: f([radius, opacity, 2., width]), tint: f(fill), slant: [0.; 2],
        }
    }
    pub(super) fn tile(surface: [u32; 2], dest: [f64; 4], window: [f64; 4], opacity: f64) -> Self {
        Self {
            rect: clip_space(surface, dest), window: window.map(|v| v as f32), limits: [0.; 4], clip: [0.; 4],
            params: [0., opacity as f32, 0., 0.], tint: [1.; 4], slant: [0.; 2],
        }
    }
}
impl Instance {
    /// A letter of the letters' atlas in `colour`, cut at the box `cut`.
    pub(super) fn letter(surface: [u32; 2], dest: [f64; 4], window: [f64; 4], cut: [f64; 4], colour: [f32; 4], strength: f64) -> Self {
        let f = |v: [f64; 4]| v.map(|v| v as f32);
        Self {
            rect: clip_space(surface, dest), window: f(window), limits: [0.; 4], clip: f(cut),
            params: [0., strength as f32, 3., 0.], tint: colour, slant: [0.; 2],
        }
    }
}
/// A leaf that is only a coloured box: a panel, or a button without words. None: it needs a raster.
/// Its colours may change every frame (a flash, a glow) at the cost of a few numbers.
pub(super) fn shape(index: usize, node: &UiNode, surface: [u32; 2]) -> Option<Instance> {
    match node {
        UiNode::Panel { .. } => {}
        UiNode::Button { text, .. } if text.is_empty() => {}
        _ => return None,
    }
    let leaf = LeafBox::new(index, node, surface[0], surface[1]);
    let style = node.style();
    let width = (style.and_then(|s| s.border_width).unwrap_or(0.) * leaf.unit).min(leaf.w.min(leaf.h));
    let border = if width > 0. { style.and_then(|s| s.border_color).unwrap_or([1.; 4]) } else { [0.; 4] };
    Some(Instance::shape(surface, [leaf.x, leaf.y, leaf.w, leaf.h], style.and_then(|s| s.background).unwrap_or([0.; 4]),
        (border, width), leaf.radius, style.and_then(|s| s.opacity).unwrap_or(1.)))
}
pub(super) const INSTANCE_BYTES: u64 = std::mem::size_of::<Instance>() as u64;

/// A texture the UI draws from.
pub(super) struct Sheet {
    pub(super) texture: wgpu::Texture,
    pub(super) group: wgpu::BindGroup,
}
impl Sheet {
    pub(super) fn window(&self, [x, y]: [u32; 2]) -> wgpu::TexelCopyTextureInfo<'_> {
        wgpu::TexelCopyTextureInfo { texture: &self.texture, mip_level: 0, origin: wgpu::Origin3d { x, y, z: 0 }, aspect: wgpu::TextureAspect::All }
    }

    /// Fills a window with `pixels`.
    pub(super) fn write(&self, queue: &wgpu::Queue, at: [u32; 2], [width, height]: [u32; 2], pixels: &[u8]) {
        queue.write_texture(
            self.window(at),
            pixels,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some((pixels.len() / height as usize) as u32), rows_per_image: Some(height) },
            wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        );
    }
}
/// Makes the textures the UI draws from.
pub(super) struct Sheets {
    pub(super) layout: Group,
    sampler: wgpu::Sampler,
}
impl Sheets {
    pub(super) fn new(device: &GpuDevice) -> Self {
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor { mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear, ..Default::default() });
        Self { layout: tile_layout(device), sampler }
    }
    pub(super) fn sheet(&self, device: &wgpu::Device, format: wgpu::TextureFormat, [width, height]: [u32; 2]) -> Sheet {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("ui tiles"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ui tiles"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&texture.create_view(&Default::default())) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
            ],
        });
        Sheet { texture, group }
    }
}

/// One tile texture and its sampler, read by the fragment shader.
fn tile_layout(device: &GpuDevice) -> Group {
    device.group(
        "ui",
        &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ],
    )
}

/// Instanced tiles: each instance a clip-space rectangle and a texture
/// window, alpha-blended over the frame.
pub(super) fn tile_pipeline(device: &GpuDevice, program: &Program<'_>, functions: [&str; 2], format: wgpu::TextureFormat) -> wgpu::RenderPipeline {
    program.pipeline(functions, |stages| device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("ui tiles"),
        layout: stages.layout(),
        vertex: stages.vertex(&[Some(wgpu::VertexBufferLayout {
            array_stride: INSTANCE_BYTES,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x2],
        })]),
        fragment: stages.fragment(&[Some(wgpu::ColorTargetState {
            format,
            blend: Some(wgpu::BlendState::ALPHA_BLENDING),
            write_mask: wgpu::ColorWrites::ALL,
        })]),
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rectangle_that_is_cut_reads_what_is_left_of_it() {
        let surface = [400, 200];
        let tile = Instance::tile(surface, [100., 50., 40., 20.], [0., 0., 0.4, 0.2], 1.);
        let edges = |tile: &Instance| tile.edges(surface).map(|ends| ends.map(|edge| (edge * 1000.).round() / 1000.));
        let reads = |tile: &Instance, axis: usize| tile.read(axis).0.map(|edge| (edge * 1e5).round() / 1e5);
        let whole = tile.within([0., 0., 400., 200.], surface).unwrap();
        assert_eq!(bytemuck::bytes_of(&whole), bytemuck::bytes_of(&tile));
        let cut = tile.within([110., 0., 400., 65.], surface).unwrap();
        assert_eq!(edges(&cut), [[110., 140.], [50., 65.]]);
        assert_eq!((reads(&cut, 0), reads(&cut, 1)), ([0.1, 0.4], [0., 0.15]));
        let cut = tile.within([0., 55., 130., 200.], surface).unwrap();
        assert_eq!(edges(&cut), [[100., 130.], [55., 70.]]);
        assert_eq!((reads(&cut, 0), reads(&cut, 1)), ([0., 0.3], [0.05, 0.2]));
        for beside in [[140., 0., 400., 200.], [0., 0., 100., 200.], [0., 70., 400., 200.], [0., 0., 400., 50.]] {
            assert!(tile.within(beside, surface).is_none(), "{beside:?}");
        }
    }
}
