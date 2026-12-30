//! Group 3 of materials with samplers (unone-shader): image assets and the runtime data textures of `api.texture`,
//! each read nearest and clamped as the Web player reads them.
use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
};

use unone_engine::{DataTexture, DataTextureFormat, ShaderMaterialDefinition, ShaderSamplerType, ShaderTextureSource, WorldSnapshot};
use unone_shader::SAMPLER_ROWS;
use wgpu::util::DeviceExt;

use super::{Gpu, R, Stats};

/// A picture and the buffer that says whether its rows are stored bottom first.
type Picture<'a> = (&'a wgpu::TextureView, &'a wgpu::Buffer);

/// What one sampler reads, as a key: nothing, an asset or a data texture. Nothing is a texel of zeros.
type Source = (ShaderSamplerType, Option<ShaderTextureSource>);

/// A data texture on the GPU. The same shape is written in place; another shape makes another texture.
struct Uploaded {
    revision: u64,
    shape: (u32, u32, DataTextureFormat),
    texture: wgpu::Texture,
    view: wgpu::TextureView,
}

#[derive(Default)]
pub(super) struct MaterialSamplers {
    data: BTreeMap<String, Uploaded>,
    groups: HashMap<Vec<(bool, String)>, Arc<wgpu::BindGroup>>,
    /// The first texel a data texture stores is its bottom left, as WebGL reads it.
    bottom_first: Option<wgpu::Buffer>,
    zeros: [Option<wgpu::TextureView>; 2],
}

fn gpu_format(format: DataTextureFormat) -> wgpu::TextureFormat {
    match format {
        DataTextureFormat::Rgba8 => wgpu::TextureFormat::Rgba8Unorm,
        DataTextureFormat::R32i => wgpu::TextureFormat::R32Sint,
        DataTextureFormat::Rgba32i => wgpu::TextureFormat::Rgba32Sint,
        DataTextureFormat::R32f => wgpu::TextureFormat::R32Float,
        DataTextureFormat::Rgba32f => wgpu::TextureFormat::Rgba32Float,
    }
}

fn create(gpu: &Gpu, (width, height, format): (u32, u32, DataTextureFormat)) -> wgpu::Texture {
    gpu.device().create_texture(&wgpu::TextureDescriptor {
        label: Some("native-data-texture"),
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: gpu_format(format),
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

impl MaterialSamplers {
    /// Bring the data textures to the published set; an unchanged revision uploads nothing.
    pub(super) fn sync(&mut self, gpu: &Gpu, s: &WorldSnapshot, stats: &mut Stats) {
        let stale = |id: &String, source: Option<&DataTexture>, held: &BTreeMap<String, Uploaded>| {
            held.get(id).is_some_and(|had| source.is_none_or(|t| had.shape != (t.width, t.height, t.format)))
        };
        let gone: Vec<String> = self.data.keys().filter(|id| stale(id, s.data_textures.get(*id), &self.data)).cloned().collect();
        for id in &gone {
            self.data.remove(id);
        }
        if !gone.is_empty() {
            self.groups.retain(|key, _| !key.iter().any(|(data, id)| *data && gone.contains(id)));
        }
        for (id, source) in &s.data_textures {
            let shape = (source.width, source.height, source.format);
            let held = self.data.entry(id.clone()).or_insert_with(|| {
                let texture = create(gpu, shape);
                let view = texture.create_view(&Default::default());
                Uploaded { revision: 0, shape, texture, view }
            });
            if held.revision == source.revision {
                continue;
            }
            held.revision = source.revision;
            let row = source.width * source.format.texel_bytes() as u32;
            gpu.queue().write_texture(
                held.texture.as_image_copy(),
                &source.bytes,
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(source.height) },
                held.texture.size(),
            );
            stats.upload(source.bytes.len() as u64);
        }
    }

    /// Forget groups that read an asset `keep` refuses.
    pub(super) fn retain_assets(&mut self, keep: impl Fn(&str) -> bool) {
        self.groups.retain(|key, _| key.iter().all(|(data, id)| *data || id.is_empty() || keep(id)));
    }

    /// What `material` reads; `asset` finds the picture of a resident image.
    pub(super) fn group<'a>(
        &mut self,
        gpu: &Gpu,
        material: &ShaderMaterialDefinition,
        asset: impl Fn(&str) -> Option<Picture<'a>>,
    ) -> R<Arc<wgpu::BindGroup>> {
        let sources: Vec<Source> = material.samplers.values().map(|sampler| (sampler.kind, sampler.source.clone())).collect();
        let key: Vec<(bool, String)> = sources.iter().map(key_of).collect();
        if let Some(group) = self.groups.get(&key) {
            return Ok(group.clone());
        }
        let bottom_first = self.bottom_first.get_or_insert_with(|| {
            gpu.device().create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("native-data-texture-rows"),
                usage: wgpu::BufferUsages::COPY_SRC,
                contents: bytemuck::cast_slice(&[1f32, 0., 0., 0.]),
            })
        });
        for (kind, zero) in [ShaderSamplerType::Float, ShaderSamplerType::Int].into_iter().zip(&mut self.zeros) {
            // A new texture reads as zeros until it is written.
            let format = if kind == ShaderSamplerType::Int { DataTextureFormat::R32i } else { DataTextureFormat::Rgba8 };
            zero.get_or_insert_with(|| create(gpu, (1, 1, format)).create_view(&Default::default()));
        }
        let mut pictures = Vec::new();
        for (kind, source) in &sources {
            pictures.push(match source {
                None => (self.zeros[usize::from(*kind == ShaderSamplerType::Int)].as_ref().expect("made above"), &*bottom_first),
                Some(ShaderTextureSource::Asset(id)) => asset(id).ok_or_else(|| format!("SHADER_TEXTURE_MISSING: {id}"))?,
                Some(ShaderTextureSource::Data(id)) => {
                    let held = self.data.get(id).ok_or_else(|| format!("DATA_TEXTURE_MISSING: {id}"))?;
                    (&held.view, &*bottom_first)
                }
            });
        }
        let group = bind(gpu, material, &pictures);
        self.groups.insert(key, group.clone());
        Ok(group)
    }
}

/// Unbound samplers of either kind differ, so an integer one has a name no asset has.
fn key_of((kind, source): &Source) -> (bool, String) {
    match source {
        None if *kind == ShaderSamplerType::Int => (true, String::new()),
        None => (false, String::new()),
        Some(ShaderTextureSource::Asset(id)) => (false, id.clone()),
        Some(ShaderTextureSource::Data(id)) => (true, id.clone()),
    }
}

/// A texture and a sampler for each of the material's samplers, then their row orders. Nothing is filtered: 32-bit
/// floats cannot be.
pub(super) fn sampler_layout(device: &wgpu::Device, material: &ShaderMaterialDefinition) -> wgpu::BindGroupLayout {
    let entry = |binding, ty| wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::VERTEX_FRAGMENT, ty, count: None };
    let mut entries = Vec::new();
    for (i, sampler) in (0u32..).zip(material.samplers.values()) {
        let sample_type = match sampler.kind {
            ShaderSamplerType::Float => wgpu::TextureSampleType::Float { filterable: false },
            ShaderSamplerType::Int => wgpu::TextureSampleType::Sint,
        };
        let texture = wgpu::BindingType::Texture { sample_type, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false };
        entries.push(entry(2 * i, texture));
        entries.push(entry(2 * i + 1, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::NonFiltering)));
    }
    let rows = wgpu::BindingType::Buffer {
        ty: wgpu::BufferBindingType::Uniform,
        has_dynamic_offset: false,
        min_binding_size: wgpu::BufferSize::new(32),
    };
    entries.push(entry(SAMPLER_ROWS, rows));
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("native-material-samplers"), entries: &entries })
}

/// Each picture's row order is copied out of the buffer made with it.
fn bind(gpu: &Gpu, material: &ShaderMaterialDefinition, pictures: &[Picture<'_>]) -> Arc<wgpu::BindGroup> {
    let device = gpu.device();
    let rows = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("native-sampler-rows"),
        size: 32,
        mapped_at_creation: false,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    for (i, (_, row)) in pictures.iter().enumerate() {
        encoder.copy_buffer_to_buffer(row, 0, &rows, 4 * i as u64, 4);
    }
    gpu.queue().submit([encoder.finish()]);
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor::default());
    let mut entries = Vec::new();
    for (i, (view, _)) in (0u32..).zip(pictures) {
        entries.push(wgpu::BindGroupEntry { binding: 2 * i, resource: wgpu::BindingResource::TextureView(view) });
        entries.push(wgpu::BindGroupEntry { binding: 2 * i + 1, resource: wgpu::BindingResource::Sampler(&sampler) });
    }
    entries.push(wgpu::BindGroupEntry { binding: SAMPLER_ROWS, resource: rows.as_entire_binding() });
    Arc::new(device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("native-material-samplers"),
        layout: &sampler_layout(device, material),
        entries: &entries,
    }))
}
