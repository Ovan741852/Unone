//! What a scene draws besides its 3D world's own meshes: sprites, runtime meshes, timed effects and particles, in the
//! core's order (`unone_engine::picture`). With the 3D camera all but the sprites are part of the world pass.
use unone_engine::{
    WorldSnapshot,
    batch::Batches,
    picture::{Painter, What},
};
use unone_shader::Draw;

use crate::{lod::View, sprites::Run};
use super::{
    clock::GpuClock,
    Gpu, R, Stats,
    effects2d::{EffectDraw, Effects2d},
    flat_particles::FlatParticles,
    meshes2d::{self, MeshDraw, Meshes2d},
    program_builder::effect_tables_layout,
    programs::{Blend, Look, Programs, Shape},
    sprites2d::{SpriteDraw, Sprites2d},
    textures::{TextureResidency, Textures},
};

enum Item {
    Sprites(SpriteDraw),
    Mesh(MeshDraw),
    Effect(EffectDraw),
    /// One draw of the 2D camera's particles.
    Flat(usize),
    /// The 3D camera's particles, all of them.
    Particles,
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
    pub(super) stats: &'a mut Stats,
    /// The 3D camera; None for the 2D one.
    pub(super) view: Option<View>,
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
    batches: Batches,
    painter: Painter,
    items: Vec<Item>,
    /// What the 3D camera sees, drawn in the world pass.
    world_items: Vec<Item>,
    /// The first of `world_items` that reads the picture drawn before it.
    reader: Option<usize>,
    /// This frame has the 2D camera, and so a depth buffer.
    is_2d: bool,
}

impl Scene2d {
    /// `samples` is the world pass's MSAA sample count.
    pub(super) fn new(gpu: &Gpu, camera_layout: &wgpu::BindGroupLayout, texture_layout: &wgpu::BindGroupLayout, white: std::sync::Arc<wgpu::BindGroup>, samples: u32) -> Self {
        let tables = effect_tables_layout(gpu.device());
        Self {
            sprites: Sprites2d::new(gpu, camera_layout, texture_layout, samples),
            meshes: Meshes2d::default(),
            programs: Programs::new(gpu, texture_layout, &tables, samples),
            effects: Effects2d::new(gpu, tables),
            particles: None,
            layouts: [camera_layout.clone(), texture_layout.clone()],
            white,
            samples,
            batches: Batches::default(),
            painter: Painter::default(),
            items: Vec::new(),
            world_items: Vec::new(),
            reader: None,
            is_2d: false,
        }
    }

    /// Whether anything is drawn over the 3D world.
    pub(super) fn has_sprites(&self) -> bool {
        !self.items.is_empty()
    }

    /// The programs this frame stood still for: how long, and their materials.
    pub(super) fn waited_for_programs(&self) -> (f64, &[String]) {
        let waited = self.programs.waited();
        (waited.ms(), waited.materials())
    }

    /// Somebody plays: what the scene will need is built beside the frames.
    pub(super) fn build_programs_beside(&mut self) {
        self.programs.build_beside();
    }

    /// See `Programs::wait_for_all`.
    pub(super) fn wait_for_programs(&mut self, wait: bool) {
        self.programs.wait_for_all(wait);
    }

    /// Whether a mesh of the 3D camera reads the picture drawn before it.
    pub(super) fn reads_picture(&self) -> bool {
        self.reader.is_some()
    }

    pub(super) fn mesh_report(&self, s: &WorldSnapshot) -> serde_json::Value {
        self.meshes.report(s)
    }

    /// Whether small copies of meshes are drawn simpler.
    pub(super) fn set_levels(&mut self, enabled: bool) {
        self.meshes.set_levels(enabled);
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
        textures.keep_scene_copy(gpu, view.is_some() && reads_scene(s));
        self.sprites.prepare(gpu, s, textures, residency, stats)?;
        let Self { sprites, meshes, effects, programs, batches, painter, items, world_items, is_2d, .. } = self;
        let drawn = batches.drawn(&s.geometry3d, &s.shader_materials);
        let picture = painter.picture(s, &drawn);
        if *is_2d && !(s.particle_effects.is_empty() && s.particles.is_empty()) {
            let [camera, texture] = &self.layouts;
            let particles = self.particles.get_or_insert_with(|| FlatParticles::new(gpu, camera, texture, self.white.clone(), self.samples));
            particles.prepare(gpu, s, textures, &picture, stats);
        }
        let mut frame = Frame { gpu, textures, programs, stats, view };
        if !matches!(space, Space::Hidden) {
            effects.prepare(s, &mut frame)?;
            meshes.prepare(s, &drawn, &mut frame)?;
        }
        // What is not there yet, or out of sight, has no draw.
        let mut runs = sprites.runs().iter().peekable();
        for item in &picture.items {
            let world = if *is_2d { &mut *items } else { &mut *world_items };
            match &item.what {
                // First of all, in world3d.rs.
                What::World => {}
                What::Mesh(id) => world.extend(meshes.item(id, &drawn[&**id], s, &mut frame)?.map(Item::Mesh)),
                What::Effect(part) => world.extend(effects.item(*part as usize, s, &mut frame)?.map(Item::Effect)),
                What::Particles { layer: Some(layer), additive } => {
                    world.extend(self.particles.iter().flat_map(|particles| particles.items(*layer, *additive)).map(Item::Flat));
                }
                What::Particles { layer: None, .. } => {
                    if !matches!(world.last(), Some(Item::Particles)) {
                        world.push(Item::Particles);
                    }
                }
                What::Sprites(layer) => {
                    while let Some(run) = runs.next_if(|run| run.layer == *layer) {
                        items.push(Item::Sprites(sprite_draw(run, s, *is_2d, frame.programs)?));
                    }
                }
            }
        }
        join_sprites(items);
        self.reader = world_items.iter().position(|item| matches!(item, Item::Mesh(draw) if draw.reads_scene));
        self.programs.upload(gpu, stats);
        Ok(())
    }

    /// What the 3D camera sees, into the world pass; `particles` draws its particles. `after`: what is drawn from the first
    /// mesh on that reads the picture, or what comes before it.
    pub(super) fn draw_world(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        after: bool,
        stats: &mut Stats,
        particles: impl Fn(&mut wgpu::RenderPass<'_>, &mut Stats),
    ) {
        let (before, reading) = self.world_items.split_at(self.reader.unwrap_or(self.world_items.len()));
        for item in if after { reading } else { before } {
            match item {
                Item::Mesh(draw) => self.meshes.draw(pass, draw, &self.programs, true, stats),
                Item::Effect(draw) => self.effects.draw(pass, draw, &self.programs, true, stats),
                Item::Particles => particles(pass, stats),
                Item::Sprites(_) | Item::Flat(_) => {}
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
            match item {
                Item::Sprites(draw) => self.sprites.draw(&mut pass, draw, textures, &self.programs, self.is_2d, stats),
                Item::Mesh(draw) => self.meshes.draw(&mut pass, draw, &self.programs, false, stats),
                Item::Effect(draw) => self.effects.draw(&mut pass, draw, &self.programs, false, stats),
                Item::Flat(batch) => self.particles.iter().for_each(|particles| particles.draw(&mut pass, *batch, stats)),
                Item::Particles => {}
            }
        }
    }
}

fn sprite_draw(run: &Run, s: &WorldSnapshot, is_2d: bool, programs: &mut Programs) -> R<SpriteDraw> {
    let material = match &run.material {
        None => None,
        Some(id) => {
            let definition = s.shader_materials.get(id).ok_or_else(|| format!("SHADER_MATERIAL_UNKNOWN: {id}"))?;
            let pipeline = programs.pipeline_now(&sprite_look(id, is_2d), Some(definition))?;
            // A prepared appearance has values of its own (api.sprite); other sprites read the material's.
            let own = run.owner.as_ref().and_then(|entity| s.entities.get(entity)).map(|entity| &entity.sprite_uniforms);
            let draw = Draw { alpha_cutoff: -1., ..Default::default() };
            Some((pipeline, programs.block(draw, Some(definition), |name| own.and_then(|own| own.get(name)))))
        }
    };
    Ok(SpriteDraw::new(run.asset.clone(), run.start..run.start + run.count, material))
}

/// Whether a visible mesh has a material that reads the picture.
fn reads_scene(s: &WorldSnapshot) -> bool {
    let material = |mesh: &unone_engine::Geometry3D| s.shader_materials.get(mesh.material.shader.as_deref()?);
    s.geometry3d.values().any(|mesh| mesh.visible && material(mesh).is_some_and(|material| material.reads_scene()))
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
    items.dedup_by(|next, last| match (last, next) {
        (Item::Sprites(last), Item::Sprites(next)) => last.join(next),
        _ => false,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sprites(asset: &str, sprites: std::ops::Range<u32>) -> Item {
        Item::Sprites(SpriteDraw::new(asset.into(), sprites, None))
    }

    #[test]
    fn neighbouring_runs_of_one_picture_join() {
        let mut items = vec![sprites("a", 0..2), sprites("a", 2..3), sprites("b", 3..4), sprites("a", 4..5)];
        join_sprites(&mut items);
        let ranges = items.iter().map(|item| match item {
            Item::Sprites(draw) => draw.sprites(),
            _ => unreachable!(),
        });
        assert_eq!(ranges.collect::<Vec<_>>(), [0..3, 3..4, 4..5]);
    }
}
