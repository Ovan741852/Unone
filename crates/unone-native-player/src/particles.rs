use std::collections::BTreeMap;
use std::sync::Arc;
use unone_engine::{Camera3DData, ParticleLayer, ParticleSnapshot, ParticleSpriteShape};

/// 96-byte instance: position+size, colour, rotation/shape/aspect/textured, flipbook cell,
/// effects (frame blend, erosion threshold, erosion softness, erosion on) and the next flipbook cell.
const STRIDE: usize = 24;

/// A run of instances drawn with one pipeline and one texture.
#[derive(Debug, Clone, PartialEq)]
pub struct Batch {
    pub texture: Option<String>,
    pub additive: bool,
    pub start: u32,
    pub count: u32,
}

/// Order the world's instances and cut them into draws. Alpha particles keep their back-to-front order, so only adjacent ones
/// with the same image share a draw; additive ones are order-free and group by image. An image that is not resident
/// yet draws its emitter's `sprite_shape` instead.
/// `samples` without those whose image is still on its way: they would be plain squares.
pub fn arrived(samples: &[ParticleSnapshot], coming: impl Fn(&str) -> bool) -> std::borrow::Cow<'_, [ParticleSnapshot]> {
    let late = |p: &ParticleSnapshot| p.texture.as_deref().is_some_and(&coming);
    if !samples.iter().any(late) { return samples.into(); }
    samples.iter().filter(|p| !late(p)).cloned().collect()
}

pub fn plan<'a>(
    samples: &'a [ParticleSnapshot],
    forward: [f64; 3],
    resident: impl Fn(&str) -> bool,
) -> (Vec<(&'a ParticleSnapshot, bool)>, Vec<Batch>) {
    let depth = |p: &ParticleSnapshot| p.position.x * forward[0] + p.position.y * forward[1] + p.position.z * forward[2];
    let image = |p: &ParticleSnapshot| -> Option<String> { p.texture.clone().filter(|id| resident(id)) };
    let world = || samples.iter().filter(|p| p.layer == ParticleLayer::World);
    let mut normal: Vec<_> = world().filter(|p| !p.additive).collect();
    normal.sort_by(|a, b| depth(b).total_cmp(&depth(a)));
    let mut additive: Vec<_> = world().filter(|p| p.additive).collect();
    additive.sort_by_key(|p| image(p));
    normal.append(&mut additive);
    cut(normal.into_iter(), resident)
}

/// The instances over the UI, in the order the engine lists them, which is the order they are drawn in: only
/// neighbours with one image and one blend share a draw.
pub fn plan_overlay(samples: &[ParticleSnapshot], resident: impl Fn(&str) -> bool) -> (Vec<(&ParticleSnapshot, bool)>, Vec<Batch>) {
    cut(samples.iter().filter(|p| p.layer == ParticleLayer::Overlay), resident)
}

/// The 2D camera's instances, and the order each draw has among the layers of the picture (`layers`, sorted, 0 among
/// them): a particle comes after everything of the layers its height reaches, z 0.4 being layer 400 as a sprite's depth is.
/// The web player's rule too (web/renderer/particles.js flatLayer).
pub fn plan_flat<'a>(samples: &'a [ParticleSnapshot], layers: &[i32], resident: impl Fn(&str) -> bool) -> (Vec<(&'a ParticleSnapshot, bool)>, Vec<Batch>, Vec<i32>) {
    let mut placed: Vec<_> = samples.iter().filter(|p| p.layer == ParticleLayer::World).map(|p| (flat_layer(p.position.z, layers), p)).collect();
    // Stable: particles of one height keep the order the engine lists them in.
    placed.sort_by(|(a_layer, a), (b_layer, b)| a_layer.cmp(b_layer).then(a.additive.cmp(&b.additive)).then(a.position.z.total_cmp(&b.position.z)));
    let (mut ordered, mut batches, mut orders) = (Vec::new(), Vec::new(), Vec::new());
    for run in placed.chunk_by(|a, b| a.0 == b.0) {
        let (particles, mut cuts) = cut(run.iter().map(|(_, p)| *p), &resident);
        cuts.iter_mut().for_each(|batch| batch.start += ordered.len() as u32);
        orders.extend(cuts.iter().map(|_| run[0].0));
        ordered.extend(particles);
        batches.append(&mut cuts);
    }
    (ordered, batches, orders)
}

/// The highest of the picture's layers a height reaches, or one below them all.
fn flat_layer(z: f64, layers: &[i32]) -> i32 {
    let reached = layers.partition_point(|layer| f64::from(*layer) <= z * 1000. + 1e-6);
    if reached > 0 { layers[reached - 1] } else { layers.first().map_or(0, |lowest| lowest - 1) }
}

/// One instance of the 2D camera. It stands clear of the band its layer's sprites keep their own order in.
pub fn write_flat_instance(data: &mut Vec<f32>, p: &ParticleSnapshot, textured: bool, dims: &BTreeMap<String, (u32, u32)>, layer: i32) {
    let start = data.len();
    write_instance(data, p, textured, dims);
    data[start + 2] = data[start + 2].max((f64::from(layer) / 1000. + 0.0005) as f32);
}

/// Each instance with whether it draws its image, and the runs that share a draw.
fn cut<'a>(particles: impl Iterator<Item = &'a ParticleSnapshot>, resident: impl Fn(&str) -> bool) -> (Vec<(&'a ParticleSnapshot, bool)>, Vec<Batch>) {
    let mut ordered = Vec::new();
    let mut batches: Vec<Batch> = Vec::new();
    for p in particles {
        let texture = p.texture.as_deref().filter(|id| resident(id));
        match batches.last_mut() {
            Some(b) if b.additive == p.additive && b.texture.as_deref() == texture => b.count += 1,
            _ => batches.push(Batch { texture: texture.map(str::to_owned), additive: p.additive, start: ordered.len() as u32, count: 1 }),
        }
        ordered.push((p, texture.is_some()));
    }
    (ordered, batches)
}

pub struct Particles {
    pipelines: [wgpu::RenderPipeline; 2],
    buffers: [wgpu::Buffer; 3],
    slot: usize,
    capacity: usize,
    batches: Vec<Batch>,
    white: Arc<wgpu::BindGroup>,
    images: BTreeMap<String, Arc<wgpu::BindGroup>>,
    pub uploaded: usize,
}
impl Particles {
    pub fn draw_calls(&self) -> u64 {
        self.batches.iter().filter(|b| b.count > 0).count() as u64
    }
    pub fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        camera: &wgpu::BindGroupLayout,
        texture_layout: &wgpu::BindGroupLayout,
        white: Arc<wgpu::BindGroup>,
        pass: PassTarget,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("native-particles"),
            source: wgpu::ShaderSource::Wgsl(include_str!("particles.wgsl").into()),
        });
        let pipelines = std::array::from_fn(|i| particle_pipeline(device, &shader, [camera, texture_layout], format, i == 1, pass));
        Self {
            pipelines,
            buffers: std::array::from_fn(|_| instance_buffer(device, (STRIDE * 4) as u64)),
            slot: 0,
            capacity: STRIDE * 4,
            batches: Vec::new(),
            white,
            images: BTreeMap::new(),
            uploaded: 0,
        }
    }
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        samples: &[ParticleSnapshot],
        camera: &Camera3DData,
        textures: &BTreeMap<String, Arc<wgpu::BindGroup>>,
        dims: &BTreeMap<String, (u32, u32)>,
    ) {
        let forward = [
            camera.target.x - camera.position.x,
            camera.target.y - camera.position.y,
            camera.target.z - camera.position.z,
        ];
        let (ordered, batches) = plan(samples, forward, |id| textures.contains_key(id));
        let images = batches
            .iter()
            .filter_map(|b| b.texture.as_ref())
            .filter_map(|id| textures.get(id).map(|t| (id.clone(), t.clone())))
            .collect();
        let mut data = Vec::with_capacity(ordered.len() * STRIDE);
        for (p, textured) in ordered {
            write_instance(&mut data, p, textured, dims);
        }
        self.upload(device, queue, &data, batches, images);
    }
    /// Takes the frame's instances, the draws that cut them and the images those bind.
    pub fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, data: &[f32], batches: Vec<Batch>, images: BTreeMap<String, Arc<wgpu::BindGroup>>) {
        self.images = images;
        self.batches = batches;
        self.uploaded = data.len() * 4;
        if self.uploaded > self.capacity {
            self.capacity = self.uploaded.next_power_of_two();
            self.buffers = std::array::from_fn(|_| instance_buffer(device, self.capacity as u64));
        }
        self.slot = (self.slot + 1) % 3;
        if !data.is_empty() {
            queue.write_buffer(&self.buffers[self.slot], 0, bytemuck::cast_slice(data));
        }
    }
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        for index in 0..self.batches.len() {
            self.draw_batch(pass, index);
        }
    }
    pub fn draw_batch(&self, pass: &mut wgpu::RenderPass<'_>, index: usize) {
        let b = &self.batches[index];
        if b.count == 0 {
            return;
        }
        pass.set_vertex_buffer(0, self.buffers[self.slot].slice(..));
        pass.set_pipeline(&self.pipelines[usize::from(b.additive)]);
        let texture = b.texture.as_ref().and_then(|id| self.images.get(id)).unwrap_or(&self.white);
        pass.set_bind_group(1, &**texture, &[]);
        pass.draw(0..6, b.start..b.start + b.count);
    }
}

/// What a particle pipeline draws into: the scene's samples and depth, or the finished frame with neither.
#[derive(Clone, Copy)]
pub struct PassTarget {
    pub samples: u32,
    pub depth: bool,
    /// Seen by the 2D camera.
    pub flat: bool,
}

/// The particle pipeline: alpha-blended, or additive (`additive`), testing
/// depth, where the pass has it, without writing it.
fn particle_pipeline(device: &wgpu::Device, shader: &wgpu::ShaderModule, layouts: [&wgpu::BindGroupLayout; 2], format: wgpu::TextureFormat, additive: bool, pass: PassTarget) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("native-particle-batch"),
        layout: Some(
            &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: None,
                bind_group_layouts: &[Some(layouts[0]), Some(layouts[1])],
                immediate_size: 0,
            }),
        ),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some(if pass.flat { "vs_flat" } else { "vs" }),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: (STRIDE * 4) as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &wgpu::vertex_attr_array![0=>Float32x4,1=>Float32x4,2=>Float32x4,3=>Float32x4,4=>Float32x4,5=>Float32x4],
            })],
            compilation_options: Default::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs"),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(if !additive {
                    wgpu::BlendState::ALPHA_BLENDING
                } else {
                    wgpu::BlendState {
                        color: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::SrcAlpha,
                            dst_factor: wgpu::BlendFactor::One,
                            operation: wgpu::BlendOperation::Add,
                        },
                        alpha: wgpu::BlendComponent::OVER,
                    }
                }),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: Default::default(),
        }),
        primitive: Default::default(),
        depth_stencil: pass.depth.then(|| wgpu::DepthStencilState {
            format: wgpu::TextureFormat::Depth32Float,
            depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::LessEqual),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: wgpu::MultisampleState { count: pass.samples, ..Default::default() },
        multiview_mask: None,
        cache: None,
    })
}

fn instance_buffer(device: &wgpu::Device, size: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// One particle's instance (STRIDE floats): position and size, colour,
/// rotation, shape, aspect and textured flag, flipbook cell, effects, and the
/// next flipbook cell.
fn write_instance(data: &mut Vec<f32>, p: &ParticleSnapshot, textured: bool, dims: &BTreeMap<String, (u32, u32)>) {
    let cell = p.uv.unwrap_or([0.0, 0.0, 1.0, 1.0]);
    let aspect = if textured {
        let (w, h) = p.texture.as_ref().and_then(|id| dims.get(id)).copied().unwrap_or((1, 1));
        (f64::from(w) * cell[2]) / (f64::from(h.max(1)) * cell[3]).max(f64::EPSILON)
    } else {
        1.0
    };
    data.extend([
        p.position.x as f32,
        p.position.y as f32,
        p.position.z as f32,
        p.size as f32,
    ]);
    data.extend(p.color.map(|v| v as f32));
    data.extend([
        p.rotation as f32,
        match p.sprite_shape {
            ParticleSpriteShape::SoftCircle => 0.0,
            ParticleSpriteShape::Diamond => 1.0,
            ParticleSpriteShape::Ring => 2.0,
            ParticleSpriteShape::Streak => 3.0,
        },
        aspect as f32,
        if textured { 1.0 } else { 0.0 },
    ]);
    data.extend(cell.map(|v| v as f32));
    let erosion = p.erosion.unwrap_or([0.0, 1.0]);
    data.extend([
        p.frame_blend as f32,
        erosion[0] as f32,
        erosion[1] as f32,
        if p.erosion.is_some() { 1.0 } else { 0.0 },
    ]);
    data.extend(p.uv_next.unwrap_or(cell).map(|v| v as f32));
}

/// One overlay particle's instance. Its z means nothing. Its colour is a display value, as a UI tint is, while the
/// shader multiplies linear ones; and its image is sampled smoothly, so its cell keeps half a texel from the next.
pub fn write_overlay_instance(data: &mut Vec<f32>, p: &ParticleSnapshot, textured: bool, dims: &BTreeMap<String, (u32, u32)>) {
    let start = data.len();
    write_instance(data, p, textured, dims);
    let instance = &mut data[start..];
    instance[2] = 0.0;
    for channel in &mut instance[4..7] {
        *channel = crate::render::srgb_to_linear(*channel);
    }
    let size = p.texture.as_ref().filter(|_| textured && p.uv.is_some()).and_then(|id| dims.get(id));
    if let Some((width, height)) = size {
        let half = [0.5 / *width as f32, 0.5 / *height as f32];
        for cell in [12, 20] {
            for axis in 0..2 {
                instance[cell + axis] += half[axis];
                instance[cell + axis + 2] -= 2.0 * half[axis];
            }
        }
    }
}

/// The camera uniform of particles.wgsl that maps the stage onto the target: 1 unit is 1 % of its height, the origin
/// its bottom left corner. Everything stands one unit before the camera, inside its near and far planes.
pub fn stage_camera(aspect: f32) -> [f32; 16] {
    let (half_height, near, far) = (50.0, 0.5, 2.0);
    [
        half_height * aspect, half_height, -1.0, half_height,
        0.0, 0.0, 1.0, aspect,
        1.0, 0.0, 0.0, near,
        0.0, 1.0, 0.0, far,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use unone_engine::Vec3;
    fn particle(z: f64, texture: Option<&str>, additive: bool) -> ParticleSnapshot {
        ParticleSnapshot {
            id: format!("p{z}"),
            instance: "i".into(),
            emitter: "e".into(),
            position: Vec3 { x: 0.0, y: 0.0, z },
            size: 1.0,
            color: [1.0; 4],
            rotation: 0.0,
            sprite_shape: ParticleSpriteShape::Diamond,
            texture: texture.map(str::to_owned),
            uv: None,
            uv_next: None,
            frame_blend: 0.0,
            erosion: None,
            additive,
            layer: ParticleLayer::World,
        }
    }
    fn over(z: f64, texture: Option<&str>, additive: bool) -> ParticleSnapshot {
        ParticleSnapshot { layer: ParticleLayer::Overlay, ..particle(z, texture, additive) }
    }
    #[test]
    fn overlay_draws_keep_the_given_order_and_the_world_never_draws_them() {
        let samples = vec![
            particle(9.0, Some("sheet"), true),
            over(1.0, Some("sheet"), true),
            over(3.0, Some("sheet"), true),
            over(2.0, Some("sheet"), false),
            over(4.0, Some("missing"), false),
            over(0.0, Some("sheet"), true),
        ];
        let (ordered, batches) = plan_overlay(&samples, |id| id == "sheet");
        assert_eq!(ordered.iter().map(|(p, _)| p.position.z).collect::<Vec<_>>(), [1.0, 3.0, 2.0, 4.0, 0.0]);
        let sheet = |additive, start, count| Batch { texture: Some("sheet".into()), additive, start, count };
        assert_eq!(batches, [sheet(true, 0, 2), sheet(false, 2, 1), Batch { texture: None, additive: false, start: 3, count: 1 }, sheet(true, 4, 1)]);
        let (world, _) = plan(&samples, [0.0, 0.0, 1.0], |_| true);
        assert_eq!(world.len(), 1);
        assert!(plan_overlay(&samples[..1], |_| true).1.is_empty());
    }
    #[test]
    fn overlay_instances_carry_linear_colours_and_cells_inside_their_rim() {
        let dims = BTreeMap::from([("sheet".to_owned(), (64, 32))]);
        let mut p = over(7.0, Some("sheet"), false);
        (p.color, p.uv, p.uv_next) = ([1.0, 0.5, 0.0, 0.5], Some([0.25, 0.5, 0.25, 0.5]), Some([0.5, 0.5, 0.25, 0.5]));
        let mut data = Vec::new();
        write_overlay_instance(&mut data, &p, true, &dims);
        assert_eq!((data.len(), data[2]), (STRIDE, 0.0));
        assert!(data[4] == 1.0 && (data[5] - 0.21404).abs() < 1e-4 && data[6] == 0.0 && data[7] == 0.5, "alpha stays: {:?}", &data[4..8]);
        assert_eq!(data[10], 1.0, "16 x 16 pixels are square");
        let (u, v) = (0.5 / 64.0, 0.5 / 32.0);
        assert_eq!(data[12..16], [0.25 + u, 0.5 + v, 0.25 - 2.0 * u, 0.5 - 2.0 * v]);
        assert_eq!(data[20..24], [0.5 + u, 0.5 + v, 0.25 - 2.0 * u, 0.5 - 2.0 * v]);
        p.uv = None;
        p.uv_next = None;
        data.clear();
        write_overlay_instance(&mut data, &p, true, &dims);
        assert_eq!(data[12..16], [0.0, 0.0, 1.0, 1.0], "a whole image shows all of itself");
    }
    #[test]
    fn stage_units_are_a_hundredth_of_the_height_from_the_bottom_left_corner() {
        // The clip position particles.wgsl computes for a point of the stage.
        let clip = |camera: [f32; 16], x: f32, y: f32| {
            let delta = [x - camera[0], y - camera[1], 0.0 - camera[2]];
            let dot = |at: usize| delta[0] * camera[at] + delta[1] * camera[at + 1] + delta[2] * camera[at + 2];
            let (depth, near, far) = (dot(4), camera[11], camera[15]);
            [dot(8) / (camera[3] * camera[7]) / depth, dot(12) / camera[3] / depth, (far / (far - near) * depth - far * near / (far - near)) / depth]
        };
        let camera = stage_camera(2.0);
        for (point, expected) in [((0.0, 0.0), [-1.0, -1.0]), ((200.0, 100.0), [1.0, 1.0]), ((100.0, 50.0), [0.0, 0.0]), ((150.0, 25.0), [0.5, -0.5])] {
            let [x, y, z] = clip(camera, point.0, point.1);
            assert_eq!([x, y], expected);
            assert!((0.0..=1.0).contains(&z), "inside the clip volume");
        }
    }
    #[test]
    fn alpha_draws_keep_depth_order_and_join_only_adjacent_images() {
        let samples = vec![
            particle(1.0, Some("heart"), false),
            particle(3.0, Some("heart"), false),
            particle(2.0, None, false),
            particle(4.0, Some("heart"), true),
            particle(5.0, None, true),
            particle(6.0, Some("heart"), true),
            particle(7.0, Some("missing"), false),
        ];
        let (ordered, batches) = plan(&samples, [0.0, 0.0, 1.0], |id| id == "heart");
        let zs: Vec<f64> = ordered.iter().map(|(p, _)| p.position.z).collect();
        assert_eq!(&zs[..4], &[7.0, 3.0, 2.0, 1.0], "alpha particles draw back to front");
        let shape = |start, count| Batch { texture: None, additive: false, start, count };
        assert_eq!(batches[0], shape(0, 1), "an image that is not resident draws its silhouette");
        assert_eq!(batches[1], Batch { texture: Some("heart".into()), additive: false, start: 1, count: 1 });
        assert_eq!(batches[2], shape(2, 1));
        assert_eq!(batches[3], Batch { texture: Some("heart".into()), additive: false, start: 3, count: 1 });
        assert_eq!(batches[4], Batch { texture: None, additive: true, start: 4, count: 1 });
        assert_eq!(batches[5], Batch { texture: Some("heart".into()), additive: true, start: 5, count: 2 }, "additive images group");
        assert!(ordered.iter().filter(|(_, textured)| *textured).count() == 4);
    }
    #[test]
    fn flat_particles_stand_after_the_layers_their_height_reaches() {
        let samples = vec![
            particle(0.4, Some("a"), true),
            particle(0.4, Some("a"), false),
            particle(0.005, None, false),
            particle(-1.0, None, false),
            particle(0.4, Some("a"), false),
            over(0.4, Some("a"), false),
        ];
        let (ordered, batches, orders) = plan_flat(&samples, &[0, 5, 9, 500], |_| true);
        assert_eq!(ordered.iter().map(|(p, _)| p.position.z).collect::<Vec<_>>(), [-1.0, 0.005, 0.4, 0.4, 0.4]);
        assert_eq!(orders, [-1, 5, 9, 9], "under everything, over layer 5, over 9 and under 500, where light comes last");
        let a = |additive, start, count| Batch { texture: Some("a".into()), additive, start, count };
        assert_eq!(batches[2..], [a(false, 2, 2), a(true, 4, 1)]);
        let mut data = Vec::new();
        write_flat_instance(&mut data, &samples[2], false, &BTreeMap::new(), 5);
        assert!((data[2] - 0.0055).abs() < 1e-6, "clear of the sprites of its own layer: {}", data[2]);
        data.clear();
        write_flat_instance(&mut data, &samples[0], false, &BTreeMap::new(), 9);
        assert_eq!(data[2], 0.4, "its own height otherwise");
    }
    #[test]
    fn particle_shader_parses_and_validates() {
        let source = include_str!("particles.wgsl");
        let module = naga::front::wgsl::parse_str(source)
            .unwrap_or_else(|error| panic!("{}", error.emit_to_string(source)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .expect("particle WGSL should validate before pipeline creation");
    }
}
