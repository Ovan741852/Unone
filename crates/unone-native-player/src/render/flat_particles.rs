//! Particles in a scene without a 3D camera: they stand among its sprites, meshes and effects by their height
//! (docs/native-particles.md).
use std::sync::Arc;
use unone_engine::WorldSnapshot;

use super::{Gpu, Stats, scene2d::{Item, Kind, Order}, textures::Textures};
use crate::particles::{Particles, PassTarget, plan_flat, write_flat_instance};

pub(super) struct FlatParticles {
    particles: Particles,
    camera: wgpu::Buffer,
    camera_group: wgpu::BindGroup,
}

impl FlatParticles {
    pub(super) fn new(gpu: &Gpu, camera_layout: &wgpu::BindGroupLayout, texture_layout: &wgpu::BindGroupLayout, white: Arc<wgpu::BindGroup>, samples: u32) -> Self {
        let camera = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("native-flat-particle-camera"),
            size: 64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let camera_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("native-flat-particle-camera"),
            layout: camera_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: camera.as_entire_binding() }],
        });
        let target = PassTarget { samples, depth: true, flat: true };
        Self { particles: Particles::new(&gpu.device, gpu.scene_format, camera_layout, texture_layout, white, target), camera, camera_group }
    }

    /// Takes the frame's particles and adds their draws to `items`, which holds everything else the frame draws.
    pub(super) fn prepare(&mut self, gpu: &Gpu, s: &WorldSnapshot, textures: &Textures, items: &mut Vec<Item>, stats: &mut Stats) {
        let particles = crate::particles::arrived(&s.particles, |id| textures.coming(id));
        let mut layers: Vec<i32> = std::iter::once(0).chain(items.iter().filter(|item| item.order.over).map(|item| item.order.order)).collect();
        layers.sort_unstable();
        layers.dedup();
        let (ordered, batches, orders) = plan_flat(&particles, &layers, |id| textures.bind_group(id).is_some());
        let mut data = Vec::new();
        for (batch, order) in batches.iter().zip(&orders) {
            for (particle, textured) in &ordered[batch.start as usize..(batch.start + batch.count) as usize] {
                write_flat_instance(&mut data, particle, *textured, textures.dims(), *order);
            }
        }
        let images = batches
            .iter()
            .filter_map(|batch| batch.texture.as_ref())
            .filter_map(|id| Some((id.clone(), textures.bind_group(id)?.clone())))
            .collect();
        items.extend(orders.iter().enumerate().map(|(index, order)| Item {
            // After all of its layer; the draws themselves in the order they were cut.
            order: Order { over: true, order: *order, height: f32::INFINITY, born: index as u64 },
            kind: Kind::Particles(index),
        }));
        self.particles.upload(&gpu.device, &gpu.queue, &data, batches, images);
        stats.uploaded += self.particles.uploaded as u64;
        let aspect = gpu.config.width as f32 / gpu.config.height.max(1) as f32;
        let half_height = (s.camera.view_height / s.camera.zoom).max(0.0001) as f32 / 2.;
        let camera = [
            s.camera.position.x as f32, s.camera.position.y as f32, 0., half_height,
            0., 0., -1., aspect,
            1., 0., 0., 0.,
            0., 1., 0., 0.,
        ];
        gpu.queue.write_buffer(&self.camera, 0, bytemuck::cast_slice(&camera));
    }

    pub(super) fn draw(&self, pass: &mut wgpu::RenderPass<'_>, batch: usize, stats: &mut Stats) {
        pass.set_bind_group(0, &self.camera_group, &[]);
        self.particles.draw_batch(pass, batch);
        stats.draws += 1;
    }
}
