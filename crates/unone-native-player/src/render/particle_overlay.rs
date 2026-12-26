//! Particles over the UI ("layer": "overlay"): the frame's last pass, outside
//! the scene's camera, depth and post-processing.
use unone_engine::{Geometry3DAddress, Geometry3DFilter, WorldSnapshot};

use super::{Gpu, clock::GpuClock, textures::{Sampling, Textures}};
use crate::particles::{Particles, PassTarget, plan_overlay, stage_camera, write_overlay_instance};

/// As the UI shows an image: a sheet's cells are rarely drawn at their size.
const SMOOTH: Sampling = Sampling { filter: Geometry3DFilter::Linear, address: Geometry3DAddress::Clamp };

pub(super) struct ParticleOverlay {
    particles: Particles,
    camera: wgpu::Buffer,
    camera_group: wgpu::BindGroup,
}

impl ParticleOverlay {
    pub(super) fn new(gpu: &Gpu, camera_layout: &wgpu::BindGroupLayout, texture_layout: &wgpu::BindGroupLayout, white: std::sync::Arc<wgpu::BindGroup>) -> Self {
        let camera = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("native-particle-overlay-stage"),
            size: 64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let camera_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("native-particle-overlay-stage"),
            layout: camera_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: camera.as_entire_binding() }],
        });
        let target = PassTarget { samples: 1, depth: false };
        Self { particles: Particles::new(&gpu.device, gpu.config.format, camera_layout, texture_layout, white, target), camera, camera_group }
    }

    /// Takes the frame's particles over the UI. Returns the bytes uploaded.
    pub(super) fn prepare(&mut self, gpu: &Gpu, s: &WorldSnapshot, textures: &mut Textures) -> u64 {
        let particles = crate::particles::arrived(&s.particles, |id| textures.coming(id));
        let (ordered, batches) = plan_overlay(&particles, |id| textures.bind_group(id).is_some());
        if ordered.is_empty() && self.particles.draw_calls() == 0 {
            return 0;
        }
        let mut data = Vec::new();
        for (particle, textured) in ordered {
            write_overlay_instance(&mut data, particle, textured, textures.dims());
        }
        let images = batches
            .iter()
            .filter_map(|batch| batch.texture.as_deref())
            .filter_map(|id| Some((id.to_owned(), textures.sampled(gpu, Some(id), SMOOTH)?)))
            .collect();
        self.particles.upload(&gpu.device, &gpu.queue, &data, batches, images);
        gpu.queue.write_buffer(&self.camera, 0, bytemuck::cast_slice(&stage_camera(gpu.aspect())));
        self.particles.uploaded as u64
    }

    /// Draws over what `view` holds. Returns the draw calls, 0 when there is nothing to draw.
    pub(super) fn draw(&self, encoder: &mut wgpu::CommandEncoder, view: &wgpu::TextureView, clock: &GpuClock) -> u64 {
        let draws = self.particles.draw_calls();
        if draws == 0 {
            return 0;
        }
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("native-particle-overlay"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
            })],
            timestamp_writes: clock.pass("particles over the ui"),
            ..Default::default()
        });
        pass.set_bind_group(0, &self.camera_group, &[]);
        self.particles.draw(&mut pass);
        draws
    }
}
