//! The programs of scene shader materials and timed effects (unone-shader), their pipelines, and the uniforms they read.
use std::{
    collections::HashMap,
    sync::Arc,
    thread::JoinHandle,
};

use unone_engine::{Geometry3DBlend, ShaderMaterialDefinition, ShaderUniform, WorldSnapshot};
use unone_shader::{Draw, FxDefines};

use super::{Gpu, R, Stats, declared::Plan, program_builder::Builder, program_store::in_parallel};
use crate::{gpu_code::{GpuDevice, Group}, lod::View};

/// The largest group 1 block: `Draw` and 32 vec4 uniforms, rounded up to an offset's alignment.
const DRAW_WINDOW: u64 = 768;
const DRAW_ALIGNMENT: usize = 256;

/// Whose vertices a program reads.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) enum Shape {
    Sprite,
    Mesh,
    Effect(FxDefines),
}

/// A pipeline: a shape's vertex stage, a material's stages, and how the result meets the picture.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub(super) struct Look {
    pub(super) shape: Shape,
    pub(super) material: Option<String>,
    pub(super) blend: Blend,
    pub(super) double_sided: bool,
    /// Whether the pass has a depth buffer (2D scenes do; sprites over a 3D world do not).
    pub(super) depth: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) enum Blend {
    /// Replaces the picture and writes depth.
    Opaque,
    /// The same, but for the fragments below the cutoff, which are dropped.
    Cutout,
    Over,
    Add,
}

impl Blend {
    pub(super) fn of(blend: Geometry3DBlend) -> Self {
        match blend {
            Geometry3DBlend::Opaque => Self::Opaque,
            Geometry3DBlend::Cutout => Self::Cutout,
            Geometry3DBlend::Transparent => Self::Over,
            Geometry3DBlend::Additive => Self::Add,
        }
    }

    /// Whether what is behind is hidden.
    pub(super) fn solid(self) -> bool {
        matches!(self, Self::Opaque | Self::Cutout)
    }

    pub(super) fn state(self) -> Option<wgpu::BlendState> {
        let add = wgpu::BlendComponent { dst_factor: wgpu::BlendFactor::One, ..wgpu::BlendState::ALPHA_BLENDING.color };
        match self {
            Self::Opaque | Self::Cutout => None,
            Self::Over => Some(wgpu::BlendState::ALPHA_BLENDING),
            Self::Add => Some(wgpu::BlendState { color: add, alpha: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, ..add } }),
        }
    }
}

/// The alpha below which a material drops a fragment.
pub(super) fn cutoff(blend: Geometry3DBlend, alpha_cutoff: f32) -> f32 {
    if blend == Geometry3DBlend::Cutout { alpha_cutoff } else { -1. }
}

pub(super) struct Programs {
    builder: Builder,
    /// The 2D camera and the 3D one, with the clock.
    frames: [(wgpu::Buffer, wgpu::BindGroup); 2],
    draw_layout: Group,
    draws: Option<(wgpu::Buffer, wgpu::BindGroup)>,
    /// This frame's group 1 blocks, and what the buffer holds.
    blocks: Vec<u8>,
    uploaded: Vec<u8>,
    /// The definition each material's pipelines were built from.
    built: HashMap<String, ShaderMaterialDefinition>,
    pipelines: HashMap<Look, Arc<wgpu::RenderPipeline>>,
    /// Those of meshes nobody sees yet, built beside the frames.
    coming: HashMap<Look, JoinHandle<R<wgpu::RenderPipeline>>>,
    /// What the scene will need and no mesh asked for yet.
    plan: Plan,
    /// Whether somebody plays, so that what comes later is built beside the frames, from the first one on.
    live: bool,
    /// Whether the game goes on without what can be seen through while its program is built.
    patient: bool,
    waited: Waited,
}

/// The programs this frame stood still for.
#[derive(Default)]
pub(super) struct Waited {
    ms: f64,
    /// Their materials, as many as fit in a line of a log.
    materials: Vec<String>,
}

impl Waited {
    const NAMED: usize = 6;

    pub(super) fn ms(&self) -> f64 {
        self.ms
    }

    pub(super) fn materials(&self) -> &[String] {
        &self.materials
    }

    fn add<'a>(&mut self, since: std::time::Instant, looks: impl Iterator<Item = &'a Look>) {
        self.ms += since.elapsed().as_secs_f64() * 1000.;
        for look in looks {
            if self.materials.len() < Self::NAMED {
                self.materials.push(look.material.clone().unwrap_or_else(|| format!("{:?}", look.shape)));
            }
        }
    }
}

/// How many programs are built beside the frames at once: a phone has two fast cores, and the game needs one.
const BESIDE: usize = 2;

impl Programs {
    pub(super) fn new(gpu: &Gpu, texture_layout: &Group, tables: &Group, samples: u32) -> Self {
        let device = gpu.device();
        Self::of(device, Builder::new(device, gpu.programs().clone(), gpu.scene_format(), texture_layout, tables, samples))
    }

    fn of(device: &GpuDevice, builder: Builder) -> Self {
        let [frame_layout, draw_layout, _] = &builder.groups;
        let frames = std::array::from_fn(|_| {
            let frame = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("native-shader-frame"),
                size: 160,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("native-shader-frame"),
                layout: frame_layout,
                entries: &[wgpu::BindGroupEntry { binding: 0, resource: frame.as_entire_binding() }],
            });
            (frame, group)
        });
        Self {
            draw_layout: draw_layout.clone(),
            builder,
            frames,
            draws: None,
            blocks: Vec::new(),
            uploaded: Vec::new(),
            built: HashMap::new(),
            pipelines: HashMap::new(),
            coming: HashMap::new(),
            plan: Plan::default(),
            live: false,
            patient: false,
            waited: Waited::default(),
        }
    }

    /// Whether every program is waited for, or what can be seen through comes a moment later than its program is asked
    /// for: a game that has begun would rather miss a flash for some frames than stand still. Ground, people and sprites
    /// are always waited for: where they should be there would be a hole.
    pub(super) fn wait_for_all(&mut self, wait: bool) {
        self.patient = !wait;
    }

    /// See `live`.
    pub(super) fn build_beside(&mut self) {
        self.live = true;
    }

    pub(super) fn waited(&self) -> &Waited {
        &self.waited
    }

    /// The cameras and clock of this frame; forgets the last frame's draws.
    pub(super) fn begin(&mut self, gpu: &Gpu, s: &WorldSnapshot, view: Option<&View>) {
        self.blocks.clear();
        self.waited = Waited::default();
        let [width, height] = gpu.scene_size().map(|side| side as f32);
        let view_height = s.camera.visible_height() as f32;
        let flat = camera_2d(s.camera.position.x as f32, s.camera.position.y as f32, view_height, width / height.max(1.));
        for ((buffer, _), camera) in self.frames.iter().zip([Some(flat), view.map(View::matrices)]) {
            let Some(camera) = camera else { continue };
            let mut frame = camera.to_vec();
            frame.extend([0., 0., width, height, s.time_seconds as f32, s.frame as f32, 0., 0.]);
            gpu.queue().write_buffer(buffer, 0, bytemuck::cast_slice(&frame));
        }
    }

    /// Keeps the uniforms of one draw; returns its offset for `bind`.
    pub(super) fn block<'a>(
        &mut self,
        draw: Draw,
        material: Option<&'a ShaderMaterialDefinition>,
        replaced: impl Fn(&str) -> Option<&'a ShaderUniform>,
    ) -> u32 {
        let at = self.blocks.len();
        self.blocks.extend(unone_shader::draw_bytes(draw, material, replaced));
        self.blocks.resize(self.blocks.len().next_multiple_of(DRAW_ALIGNMENT), 0);
        at as u32
    }

    /// Upload this frame's draws when they changed.
    pub(super) fn upload(&mut self, gpu: &Gpu, stats: &mut Stats) {
        if self.blocks.is_empty() || self.blocks == self.uploaded {
            return;
        }
        let needed = self.blocks.len() as u64 + DRAW_WINDOW;
        if self.draws.as_ref().is_none_or(|(buffer, _)| buffer.size() < needed) {
            let buffer = gpu.device().create_buffer(&wgpu::BufferDescriptor {
                label: Some("native-shader-draws"),
                size: needed.next_power_of_two(),
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let window = wgpu::BufferBinding { buffer: &buffer, offset: 0, size: wgpu::BufferSize::new(DRAW_WINDOW) };
            let group = gpu.device().create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("native-shader-draws"),
                layout: &self.draw_layout,
                entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::Buffer(window) }],
            });
            self.draws = Some((buffer, group));
        }
        gpu.queue().write_buffer(&self.draws.as_ref().expect("made above").0, 0, &self.blocks);
        stats.upload(self.blocks.len() as u64);
        self.uploaded.clone_from(&self.blocks);
    }

    /// Groups 0 and 1 for the draw `block` kept at `offset`, seen by the 2D camera or by the 3D one.
    pub(super) fn bind(&self, pass: &mut wgpu::RenderPass<'_>, offset: u32, in_3d: bool) {
        pass.set_bind_group(0, &self.frames[usize::from(in_3d)].1, &[]);
        pass.set_bind_group(1, &self.draws.as_ref().expect("uploaded in prepare").1, &[offset]);
    }

    /// The pipeline of `look`. None while it is built beside the frames.
    pub(super) fn pipeline(&mut self, look: &Look, material: Option<&ShaderMaterialDefinition>) -> R<Option<Arc<wgpu::RenderPipeline>>> {
        self.forget_changed(look, material);
        if self.patient && !look.blend.solid() && !self.pipelines.contains_key(look) && self.is_beside(look, material) {
            return Ok(None);
        }
        self.pipeline_now(look, material).map(Some)
    }

    /// The same, waited for: built the first time or after its material's stages changed.
    pub(super) fn pipeline_now(&mut self, look: &Look, material: Option<&ShaderMaterialDefinition>) -> R<Arc<wgpu::RenderPipeline>> {
        self.forget_changed(look, material);
        if let Some(pipeline) = self.pipelines.get(look) {
            return Ok(pipeline.clone());
        }
        let begun = std::time::Instant::now();
        let pipeline = Arc::new(match self.coming.remove(look) {
            Some(building) => arrived(building)?,
            None => self.builder.build(look, material)?,
        });
        self.waited.add(begun, std::iter::once(look));
        self.pipelines.insert(look.clone(), pipeline.clone());
        Ok(pipeline)
    }

    /// Whether a program is being built beside the frames, or begins to be, unless it is there. What is drawn now does
    /// not queue behind what nobody sees yet.
    fn is_beside(&mut self, look: &Look, material: Option<&ShaderMaterialDefinition>) -> bool {
        match self.coming.get(look) {
            Some(building) => !building.is_finished(),
            None if self.builder.has(look, material) => false,
            None => self.coming.len() >= 2 * BESIDE || self.begin_beside(look, material),
        }
    }

    /// False without a thread to spare: then it is built when it is first seen.
    fn begin_beside(&mut self, look: &Look, material: Option<&ShaderMaterialDefinition>) -> bool {
        let (builder, wanted, material) = (self.builder.clone(), look.clone(), material.cloned());
        let build = move || builder.build(&wanted, material.as_ref());
        let started = std::thread::Builder::new().name("unone-program".into()).spawn(build);
        started.map(|building| self.coming.insert(look.clone(), building)).is_ok()
    }

    /// Drops the pipelines of a material whose stages are no longer the ones they were built from.
    fn forget_changed(&mut self, look: &Look, material: Option<&ShaderMaterialDefinition>) {
        let (Some(id), Some(material)) = (&look.material, material) else { return };
        let built = self.built.get(id);
        if built.is_some_and(|built| same_stages(built, material)) {
            return;
        }
        if built.is_some() {
            self.pipelines.retain(|known, _| known.material != look.material);
            self.coming.retain(|known, _| known.material != look.material);
            self.builder.programs.forget(id);
            self.plan.again();
        }
        self.built.insert(id.clone(), material.clone());
    }

    /// Builds what `wanted` still lacks. What is seen this frame is built on every core at once, for a game's first
    /// picture may need dozens of programs and a phone's driver takes tens of milliseconds for each. The rest is built
    /// beside the frames, a few at a time, so that a game may make its meshes early without halting.
    pub(super) fn build_ahead(&mut self, wanted: &[Wanted<'_>]) -> R<()> {
        for wanted in wanted {
            self.forget_changed(&wanted.look, wanted.material);
        }
        let done: Vec<Look> = self.coming.iter().filter(|(_, building)| building.is_finished()).map(|(look, _)| look.clone()).collect();
        for look in done {
            let Some(building) = self.coming.remove(&look) else { continue };
            match arrived(building) {
                Ok(pipeline) => drop(self.pipelines.insert(look, Arc::new(pipeline))),
                Err(error) if wanted.iter().any(|wanted| wanted.look == look) => return Err(error),
                // Nothing is drawn with it yet: what draws it first says what is wrong.
                Err(_) => {}
            }
        }
        let mut missing: Vec<&Wanted<'_>> = Vec::new();
        let awaited = |wanted: &&Wanted<'_>| wanted.seen && !(self.patient && !wanted.look.blend.solid());
        for entry in wanted.iter().filter(awaited) {
            let look = &entry.look;
            if !self.pipelines.contains_key(look) && !self.coming.contains_key(look) && !missing.iter().any(|known| known.look == *look) {
                missing.push(entry);
            }
        }
        if missing.len() > 1 {
            let begun = std::time::Instant::now();
            let built = in_parallel(missing.len(), usize::MAX, |i| self.builder.build(&missing[i].look, missing[i].material));
            self.waited.add(begun, missing.iter().map(|wanted| &wanted.look));
            for (wanted, pipeline) in missing.into_iter().zip(built) {
                self.pipelines.insert(wanted.look.clone(), Arc::new(pipeline?));
            }
        }
        for Wanted { look, material, .. } in wanted.iter().filter(|wanted| !wanted.seen) {
            if self.pipelines.contains_key(look) || self.coming.contains_key(look) {
                continue;
            }
            if self.take_built(look, *material) {
                continue;
            }
            if self.coming.len() >= BESIDE {
                break;
            }
            self.begin_beside(look, *material);
        }
        Ok(())
    }
}

impl Programs {
    /// Builds what the scene will need, beside the frames of a game somebody plays and after what its meshes ask for.
    /// `shaded`: whether one of them has a shader. What fails to build is reported when something is drawn with it.
    pub(super) fn build_planned(&mut self, s: &WorldSnapshot, shaded: bool) {
        if !self.live {
            return;
        }
        self.plan.follow(s, shaded);
        while self.coming.len() < BESIDE {
            let Some(look) = self.plan.next() else { break };
            if self.pipelines.contains_key(&look) || self.coming.contains_key(&look) {
                continue;
            }
            let material = look.material.as_deref().and_then(|id| s.shader_materials.get(id));
            self.forget_changed(&look, material);
            if !self.take_built(&look, material) {
                self.begin_beside(&look, material);
            }
        }
    }

    /// Whether the program nobody sees yet was built before, or could not be: then what draws it first says what is wrong.
    fn take_built(&mut self, look: &Look, material: Option<&ShaderMaterialDefinition>) -> bool {
        let there = self.builder.has(look, material);
        if there && let Ok(pipeline) = self.builder.build(look, material) {
            self.pipelines.insert(look.clone(), Arc::new(pipeline));
        }
        there
    }
}

/// A program a mesh of this frame is drawn with, now (`seen`) or once it has copies in view.
pub(super) struct Wanted<'a> {
    pub(super) look: Look,
    pub(super) material: Option<&'a ShaderMaterialDefinition>,
    pub(super) seen: bool,
}

/// What a thread built.
fn arrived(building: JoinHandle<R<wgpu::RenderPipeline>>) -> R<wgpu::RenderPipeline> {
    building.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

/// The Web player's 2D camera as GLSL reads it, view then projection by column: 10 above the picture, seeing 1000 units
/// both ways.
fn camera_2d(x: f32, y: f32, view_height: f32, aspect: f32) -> [f32; 32] {
    let mut m = [0.; 32];
    for at in [0, 5, 10, 15, 31] {
        m[at] = 1.;
    }
    (m[12], m[13], m[14]) = (-x, -y, -10.);
    (m[16], m[21], m[26]) = (2. / (view_height * aspect.max(0.0001)), 2. / view_height, -0.001);
    m
}

/// Whether two definitions build the same programs: uniform values may differ, and which picture a sampler reads.
pub(super) fn same_stages(a: &ShaderMaterialDefinition, b: &ShaderMaterialDefinition) -> bool {
    let types = |m: &ShaderMaterialDefinition| -> Vec<(String, std::mem::Discriminant<ShaderUniform>)> {
        m.uniforms.iter().map(|(name, value)| (name.clone(), std::mem::discriminant(value))).collect()
    };
    let samplers = |m: &ShaderMaterialDefinition| -> Vec<_> { m.samplers.iter().map(|(name, sampler)| (name.clone(), sampler.kind)).collect() };
    a.fragment == b.fragment
        && a.vertex == b.vertex
        && a.attributes == b.attributes
        && a.varyings == b.varyings
        && samplers(a) == samplers(b)
        && types(a) == types(b)
}

/// A buffer that is written in place and made again only to grow.
#[derive(Default)]
pub(super) struct Retained(Option<wgpu::Buffer>);

impl Retained {
    pub(super) fn write(&mut self, gpu: &Gpu, usage: wgpu::BufferUsages, bytes: &[u8], stats: &mut Stats) {
        if bytes.is_empty() {
            return;
        }
        if self.0.as_ref().is_none_or(|buffer| buffer.size() < bytes.len() as u64) {
            self.0 = Some(gpu.device().create_buffer(&wgpu::BufferDescriptor {
                label: Some("native-shader-vertices"),
                size: bytes.len().next_power_of_two() as u64,
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
        }
        gpu.queue().write_buffer(self.0.as_ref().expect("made above"), 0, bytes);
        stats.upload(bytes.len() as u64);
    }

    pub(super) fn get(&self) -> &wgpu::Buffer {
        self.0.as_ref().expect("written before it is drawn")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_camera_places_what_it_sees_as_the_sprite_shader_does() {
        let m = camera_2d(3., -2., 10., 2.);
        let clip = |x: f32, y: f32, z: f32| {
            let view = [x + m[12], y + m[13], z + m[14]];
            [view[0] * m[16], view[1] * m[21], (view[2] * m[26] + 1.) * 0.5]
        };
        assert_eq!(clip(3., -2., 0.)[..2], [0., 0.]);
        assert_eq!(clip(13., 3., 0.)[..2], [1., 1.]);
        // sprite.wgsl: 0.505 - layer / 1000 / 2000.
        for layer in [-40f32, 0., 7., 900.] {
            assert!((clip(0., 0., layer / 1000.)[2] - (0.505 - layer / 1000. / 2000.)).abs() < 2e-7);
        }
    }

    fn device() -> crate::render::gpu::Device {
        use crate::render::gpu::Device;
        pollster::block_on(Device::open(wgpu::Instance::default(), None, unone_engine::WindowsGpuMemory::default(), &Default::default())).unwrap()
    }
    fn programs(gpu: &crate::render::gpu::Device) -> Programs {
        use crate::render::{program_builder::effect_tables_layout, textures::Textures};
        let (device, format) = (&gpu.device, wgpu::TextureFormat::Bgra8UnormSrgb);
        Programs::of(device, Builder::new(device, gpu.programs.clone(), format, &Textures::create_layout(device), &effect_tables_layout(device), 1))
    }

    #[test]
    #[ignore = "requires a native GPU; run explicitly on a verified host"]
    fn a_guess_that_cannot_be_built_ends_nothing() {
        let gpu = device();
        let s = crate::render::declared::tests::scene(serde_json::json!({
            "ground": {"fragment": "vec4 unoneShade(vec2 uv, vec4 color) { return color; }"},
            "smoke": {"fragment": "vec4 unoneShade(vec2 uv, vec4 color) { return color * fx_age; }"},
        }));
        let built = |mut programs: Programs| {
            programs.build_beside();
            programs.build_planned(&s, true);
            while !programs.coming.is_empty() {
                std::thread::sleep(std::time::Duration::from_millis(1));
                programs.build_ahead(&[]).unwrap();
                programs.build_planned(&s, true);
            }
            let mut looks: Vec<_> = programs.pipelines.keys().map(|look| (look.material.clone().unwrap(), look.blend.solid())).collect();
            looks.sort();
            looks
        };
        let ground = |solid| ("ground".to_owned(), solid);
        for player in ["the first", "one that finds in the store what could not be built"] {
            assert_eq!(built(programs(&gpu)), [ground(false), ground(true), ground(true)], "{player}");
        }
    }

    #[test]
    #[ignore = "requires a native GPU; run explicitly on a verified host"]
    fn a_running_game_goes_on_without_what_can_be_seen_through_until_its_program_is_there() {
        let gpu = device();
        let mut programs = programs(&gpu);
        let material: ShaderMaterialDefinition =
            serde_json::from_value(serde_json::json!({"fragment": "vec4 unoneShade(vec2 uv, vec4 color) { return color; }"})).unwrap();
        let look = |blend| Look { shape: Shape::Mesh, material: Some("storm".into()), blend, double_sided: true, depth: true };

        assert!(programs.pipeline(&look(Blend::Over), Some(&material)).unwrap().is_some(), "a tool run waits for all");
        programs.wait_for_all(false);
        assert!(programs.pipeline(&look(Blend::Opaque), Some(&material)).unwrap().is_some(), "ground is never missing");
        assert_eq!(programs.waited().materials(), ["storm", "storm"]);
        programs.pipeline_now(&Look { shape: Shape::Sprite, ..look(Blend::Over) }, Some(&material)).expect("nor is a sprite");
        assert!(programs.pipeline(&look(Blend::Add), Some(&material)).unwrap().is_none(), "the flash is not there yet");
        let begun = std::time::Instant::now();
        while programs.pipeline(&look(Blend::Add), Some(&material)).unwrap().is_none() {
            assert!(begun.elapsed().as_secs() < 30, "the flash never came");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    #[test]
    fn a_material_builds_again_for_new_stages_but_not_for_new_values_or_another_picture() {
        let whole = |fragment: &str, glow: serde_json::Value, floor: serde_json::Value| -> ShaderMaterialDefinition {
            let stages = serde_json::json!({"fragment": fragment, "uniforms": {"glow": glow}, "samplers": {"floor": floor}});
            serde_json::from_value(stages).unwrap()
        };
        let material = |fragment: &str, glow: serde_json::Value| whole(fragment, glow, serde_json::json!({"source": {"asset": "texture://meadow"}}));
        let first = material("a", 1.into());
        assert!(same_stages(&first, &material("a", 2.into())));
        assert!(!same_stages(&first, &material("b", 1.into())));
        assert!(!same_stages(&first, &material("a", serde_json::json!([1, 2]))));
        for picture in [serde_json::json!({"source": {"asset": "texture://swamp"}}), serde_json::json!({})] {
            assert!(same_stages(&first, &whole("a", 1.into(), picture)), "the next map's floor needs no other program");
        }
        assert!(!same_stages(&first, &whole("a", 1.into(), serde_json::json!({"type": "int"}))));
    }
}
