//! What a scene draws besides its 3D world's own meshes: sprites, runtime meshes and timed effects, in the Web player's
//! order. With the 3D camera the runtime meshes and the effects are part of the world pass.
use unone_engine::WorldSnapshot;
use unone_shader::Draw;

use crate::lod::View;
use super::{
    clock::GpuClock,
    Gpu, R, Stats,
    effects2d::{EffectDraw, Effects2d},
    flat_particles::FlatParticles,
    meshes2d::{self, MeshDraw, Meshes2d},
    programs::{Blend, Look, Programs, Shape, effect_tables_layout},
    sprites2d::{SpriteDraw, Sprites2d},
    textures::{TextureResidency, Textures},
};

/// Where an item is drawn: solid meshes first, then by order (a sprite's is its layer), then the farther one, then the
/// older one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Order {
    pub(super) over: bool,
    pub(super) order: i32,
    pub(super) height: f32,
    pub(super) born: u64,
}

impl Order {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        // Solid meshes the other way round, so that the depth they write saves work.
        let height = if self.over { self.height.total_cmp(&other.height) } else { other.height.total_cmp(&self.height) };
        self.over.cmp(&other.over).then(self.order.cmp(&other.order)).then(height).then(self.born.cmp(&other.born))
    }
}

pub(super) enum Kind {
    Sprites(SpriteDraw),
    Mesh(MeshDraw),
    Effect(EffectDraw),
    /// One draw of the 2D camera's particles.
    Particles(usize),
}

pub(super) struct Item {
    pub(super) order: Order,
    pub(super) kind: Kind,
}

/// Who sees this frame's scene.
#[derive(Clone, Copy)]
pub(super) enum Space {
    Flat,
    World(View),
    /// The projected world hides it: only sprites.
    Hidden,
}

/// What preparing one frame works with.
pub(super) struct Frame<'a> {
    pub(super) gpu: &'a Gpu,
    pub(super) textures: &'a mut Textures,
    pub(super) programs: &'a mut Programs,
    pub(super) items: &'a mut Vec<Item>,
    pub(super) stats: &'a mut Stats,
    /// The 3D camera; None for the 2D one.
    pub(super) view: Option<View>,
    born: &'a mut u64,
}

impl Frame<'_> {
    /// The next number for a new mesh or effect part.
    pub(super) fn born(&mut self) -> u64 {
        *self.born += 1;
        *self.born
    }
}

pub(super) struct Scene2d {
    sprites: Sprites2d,
    meshes: Meshes2d,
    effects: Effects2d,
    programs: Programs,
    /// Made for the first scene that has particles and no 3D camera.
    particles: Option<FlatParticles>,
    layouts: [wgpu::BindGroupLayout; 2],
    white: std::sync::Arc<wgpu::BindGroup>,
    samples: u32,
    items: Vec<Item>,
    /// The meshes and effects the 3D camera sees, drawn in the world pass.
    world_items: Vec<Item>,
    /// Meshes and effects made so far.
    born: u64,
    /// This frame has the 2D camera, and so a depth buffer.
    is_2d: bool,
}

impl Scene2d {
    /// `samples` is the world pass's MSAA sample count.
    pub(super) fn new(gpu: &Gpu, camera_layout: &wgpu::BindGroupLayout, texture_layout: &wgpu::BindGroupLayout, white: std::sync::Arc<wgpu::BindGroup>, samples: u32) -> Self {
        let tables = effect_tables_layout(&gpu.device);
        Self {
            sprites: Sprites2d::new(gpu, camera_layout, texture_layout, samples),
            meshes: Meshes2d::default(),
            programs: Programs::new(gpu, texture_layout, &tables, samples),
            effects: Effects2d::new(gpu, tables),
            particles: None,
            layouts: [camera_layout.clone(), texture_layout.clone()],
            white,
            samples,
            items: Vec::new(),
            world_items: Vec::new(),
            born: 0,
            is_2d: false,
        }
    }

    /// Whether anything is drawn over the 3D world.
    pub(super) fn has_sprites(&self) -> bool {
        !self.items.is_empty()
    }

    pub(super) fn mesh_report(&self, s: &WorldSnapshot) -> serde_json::Value {
        self.meshes.report(s)
    }

    /// Whether small copies of meshes are drawn simpler.
    pub(super) fn set_levels(&mut self, enabled: bool) {
        self.meshes.levels = enabled;
    }

    /// Lay out this frame's items and upload what changed.
    pub(super) fn prepare(
        &mut self,
        gpu: &Gpu,
        s: &WorldSnapshot,
        textures: &mut Textures,
        residency: &TextureResidency,
        space: Space,
        stats: &mut Stats,
    ) -> R<()> {
        self.is_2d = matches!(space, Space::Flat);
        let view = if let Space::World(view) = space { Some(view) } else { None };
        self.items.clear();
        self.world_items.clear();
        self.programs.begin(gpu, s, view.as_ref());
        textures.sync_data(gpu, s, stats);
        self.sprites.prepare(gpu, s, textures, residency, stats)?;
        self.sprite_items(s)?;
        let Self { meshes, effects, programs, items, world_items, born, .. } = self;
        let seen = match space {
            Space::Flat => Some(items),
            Space::World(_) => Some(world_items),
            Space::Hidden => None,
        };
        if let Some(items) = seen {
            let mut frame = Frame { gpu, textures, programs, items, stats, view, born };
            effects.prepare(s, &mut frame)?;
            meshes.prepare(s, &mut frame)?;
        }
        if self.is_2d && !(s.particle_effects.is_empty() && s.particles.is_empty()) {
            let [camera, texture] = &self.layouts;
            let particles = self.particles.get_or_insert_with(|| FlatParticles::new(gpu, camera, texture, self.white.clone(), self.samples));
            particles.prepare(gpu, s, textures, &mut self.items, stats);
        }
        self.world_items.sort_by(|a, b| a.order.cmp(&b.order));
        // Stable: sprites of one layer keep the order they were laid out in.
        self.items.sort_by(|a, b| a.order.cmp(&b.order));
        join_sprites(&mut self.items);
        self.programs.upload(gpu, stats);
        Ok(())
    }

    fn sprite_items(&mut self, s: &WorldSnapshot) -> R<()> {
        for run in self.sprites.runs() {
            let material = match &run.material {
                None => None,
                Some(id) => {
                    let definition = s.shader_materials.get(id).ok_or_else(|| format!("SHADER_MATERIAL_UNKNOWN: {id}"))?;
                    let pipeline = self.programs.pipeline(&sprite_look(id, self.is_2d), Some(definition))?;
                    // A prepared appearance has values of its own (api.sprite); other sprites read the material's.
                    let own = run.owner.as_ref().and_then(|entity| s.entities.get(entity)).map(|entity| &entity.sprite_uniforms);
                    let draw = Draw { alpha_cutoff: -1., ..Default::default() };
                    Some((pipeline, self.programs.block(draw, Some(definition), |name| own.and_then(|own| own.get(name)))))
                }
            };
            let order = Order { over: true, order: run.layer, height: run.layer as f32 / 1000., born: 0 };
            let draw = SpriteDraw { asset: run.asset.clone(), sprites: run.start..run.start + run.count, material };
            self.items.push(Item { order, kind: Kind::Sprites(draw) });
        }
        Ok(())
    }

    /// The runtime meshes and effects the 3D camera sees, into the world pass: the solid ones and those of an order below
    /// 0, or the others, which are painted over the particles.
    pub(super) fn draw_world(&self, pass: &mut wgpu::RenderPass<'_>, over_particles: bool, stats: &mut Stats) {
        let split = self.world_items.partition_point(|item| !item.order.over || item.order.order < 0);
        let items = if over_particles { &self.world_items[split..] } else { &self.world_items[..split] };
        for item in items {
            match &item.kind {
                Kind::Mesh(draw) => self.meshes.draw(pass, draw, &self.programs, true, stats),
                Kind::Effect(draw) => self.effects.draw(pass, draw, &self.programs, true, stats),
                Kind::Sprites(_) | Kind::Particles(_) => {}
            }
        }
    }

    /// Draw the items into `color`, or only begin the pass when the declared pipeline's scene pass is off. `depth` is
    /// the 2D pass's own: cleared here and not read afterwards.
    pub(super) fn draw(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        color: wgpu::RenderPassColorAttachment<'_>,
        depth: &wgpu::TextureView,
        textures: &Textures,
        scene_pass_enabled: bool,
        clock: &GpuClock,
        stats: &mut Stats,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("native-2d-world"),
            color_attachments: &[Some(color)],
            depth_stencil_attachment: self.is_2d.then(|| wgpu::RenderPassDepthStencilAttachment {
                view: depth,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.), store: wgpu::StoreOp::Discard }),
                stencil_ops: None,
            }),
            timestamp_writes: clock.pass("sprites"),
            occlusion_query_set: None,
            multiview_mask: None,
        });
        if !scene_pass_enabled {
            return;
        }
        for item in &self.items {
            match &item.kind {
                Kind::Sprites(draw) => self.sprites.draw(&mut pass, draw, textures, &self.programs, self.is_2d, stats),
                Kind::Mesh(draw) => self.meshes.draw(&mut pass, draw, &self.programs, false, stats),
                Kind::Effect(draw) => self.effects.draw(&mut pass, draw, &self.programs, false, stats),
                Kind::Particles(batch) => self.particles.iter().for_each(|particles| particles.draw(&mut pass, *batch, stats)),
            }
        }
    }
}

/// How sprites with a shader material are drawn.
pub(super) fn sprite_look(material: &str, is_2d: bool) -> Look {
    Look { shape: Shape::Sprite, material: Some(material.into()), blend: Blend::Over, double_sided: true, depth: is_2d }
}

/// Fail on what this host cannot draw yet.
pub(crate) fn ensure_supported(s: &WorldSnapshot) -> R<()> {
    meshes2d::ensure_supported(s)
}

/// Neighbouring runs of one picture draw together unless something is drawn between them.
fn join_sprites(items: &mut Vec<Item>) {
    items.dedup_by(|next, last| match (&mut last.kind, &next.kind) {
        (Kind::Sprites(last), Kind::Sprites(next)) => last.join(next),
        _ => false,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sprites(layer: i32, asset: &str, sprites: std::ops::Range<u32>) -> Item {
        let order = Order { over: true, order: layer, height: layer as f32 / 1000., born: 0 };
        Item { order, kind: Kind::Sprites(SpriteDraw { asset: asset.into(), sprites, material: None }) }
    }

    #[test]
    fn neighbouring_runs_of_one_picture_join() {
        let mut items = vec![sprites(0, "a", 0..2), sprites(1, "a", 2..3), sprites(1, "b", 3..4), sprites(2, "a", 4..5)];
        join_sprites(&mut items);
        let ranges = items.iter().map(|item| match &item.kind {
            Kind::Sprites(draw) => draw.sprites.clone(),
            _ => unreachable!(),
        });
        assert_eq!(ranges.collect::<Vec<_>>(), [0..3, 3..4, 4..5]);
    }

    #[test]
    fn meshes_and_effects_draw_between_the_layers_of_sprites() {
        let order = |order, height, born| Order { over: true, order, height, born };
        let mut drawn = [
            ("effect 5", order(5, 0.5, 1)),
            ("sprite 5", order(5, 0.005, 0)),
            ("sprite 6", order(6, 0.006, 0)),
            ("mesh 5", order(5, 1., 2)),
            ("older mesh 5", order(5, 1., 1)),
            ("solid", Order { over: false, order: 0, height: 0., born: 9 }),
        ];
        drawn.sort_by(|a, b| a.1.cmp(&b.1));
        assert_eq!(drawn.map(|d| d.0), ["solid", "sprite 5", "effect 5", "older mesh 5", "mesh 5", "sprite 6"]);
    }
}
