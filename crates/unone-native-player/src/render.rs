//! The native world renderer: the 3D world, 2D sprites, projected geometry,
//! the post chain and UI drawn to the window surface each frame.
pub(crate) mod ahead;
pub(crate) mod memory;
mod away;
mod assets;
mod batches;
mod capture;
mod clock;
mod declared;
mod effects2d;
mod flat_particles;
mod gauge;
mod gpu;
mod material_samplers;
mod meshes;
mod meshes2d;
mod pace;
mod particle_overlay;
mod pipeline;
mod post;
mod program_builder;
mod program_store;
mod programs;
mod scene2d;
mod scene_copy;
mod scene_pass;
mod sprites2d;
mod stats;
mod texture_decode;
mod textures;
mod world3d;

use std::collections::BTreeMap;

use unone_engine::{WindowsGpuMemory, WorldSnapshot};

use crate::{Package, asset_groups::AssetGroups, host::SharedWindow, sprite_resources::{Budget, TextureCatalog}};
use clock::GpuClock;
use gpu::{FrameTargets, Msaa, clear_color};
pub use gpu::{Gpu, Target};
use meshes::Meshes;
use pace::Pace;
use particle_overlay::ParticleOverlay;
use pipeline::PipelineFrame;
pub(crate) use pipeline::srgb_to_linear;
#[cfg(target_os = "macos")]
pub(crate) use program_store::in_parallel;
use post::{PostChain, Sizes};
pub(crate) use scene2d::ensure_supported as ensure_scene_supported;
use scene2d::{Scene2d, Space};
use scene_pass::ScenePass;
use stats::{Counts, Phase, Stats};
use textures::{TextureResidency, Textures, solid_texture};
use world3d::{World3d, WorldTarget};

type R<T> = Result<T, String>;

/// A world that may shrink, and a maker who looks on, have one frame of so many timed.
const PACED_FRAMES: u64 = 4;

pub struct Renderer {
    gpu: Gpu,
    targets: FrameTargets,
    textures: Textures,
    residency: TextureResidency,
    world: World3d,
    /// Sprites, runtime meshes, and in 2D scenes timed effects between them.
    scene: Scene2d,
    /// Bloom, tone, grade, fog, vignette and FXAA. Present when presentation
    /// "bloom": true, or once a frame first needs it; it then stays for the
    /// renderer's life.
    post: Option<PostChain>,
    /// Presentation "bloom": true. Frames without a declared pipeline run
    /// the post chain only then.
    presentation_bloom: bool,
    /// This frame's declared render pipeline; None keeps the built-in passes.
    render_pipeline: Option<PipelineFrame>,
    projected: crate::projected::Projected,
    ui: crate::ui::Surface,
    /// Where the mouse is, in pixels; None off the window and for fingers.
    mouse: Option<[f64; 2]>,
    /// Particles over the UI, the frame's last pass.
    overlay: ParticleOverlay,
    /// False while the projected world hides the 3D world. Sprites still
    /// draw, but they are not acknowledged as presented.
    world_visible: bool,
    /// The scene has no 3D camera: sprites draw on their own.
    is_2d: bool,
    stats: Stats,
    clock: GpuClock,
    /// Somebody reads the times: one frame of so many is timed for it.
    timed: Option<u64>,
    /// The times of frames that came back and nobody has asked for yet.
    gpu_times: Vec<BTreeMap<&'static str, f64>>,
    pace: Pace,
    drawn: u64,
    /// Whether a player looks on (`play_live`).
    live: bool,
    /// At rest, and the system may have taken the pictures.
    offered: bool,
}

impl Renderer {
    pub async fn new(window: SharedWindow, package: &Package, memory_profile: WindowsGpuMemory) -> R<Self> {
        Self::with_gpu(Gpu::new(window, memory_profile, &package.code).await?, package)
    }

    /// Builds the pipelines and package resources on a GPU context that may
    /// already have drawn the startup screen.
    pub fn with_gpu(mut gpu: Gpu, package: &Package) -> R<Self> {
        let presentation_bloom = presentation_flag(package, "bloom");
        if keeps_bright_light(package) {
            gpu.keep_bright_light();
        }
        // Explicit "antialias": true selects 4x MSAA for the world and sprite
        // passes. An adapter without 4x support for these formats keeps
        // single sampling.
        let samples = gpu.samples(presentation_flag(package, "antialias"));
        let msaa = (samples > 1).then(|| Msaa::new(gpu.device(), gpu.scene_size(), gpu.scene_format()));
        let camera_layout = scene_pass::camera_layout(gpu.device());
        let texture_layout = Textures::create_layout(gpu.device());
        let pass = ScenePass::new(&gpu, &camera_layout, &texture_layout, samples);
        let white_texture = solid_texture(&gpu, &texture_layout, [255, 255, 255, 255]);
        let scene = Scene2d::new(&gpu, &camera_layout, &texture_layout, white_texture.clone(), samples);
        let assets = assets::read_manifest(package)?;
        let index = assets::index_assets(&assets)?;
        let environment_sources = assets::environment_sources(&assets, package)?;
        let mut textures = Textures::new(texture_layout, TextureCatalog::new(&assets)?);
        let mut meshes = Meshes::load(&gpu, &assets, &index, package, &mut textures)?;
        let builtin_texture = solid_texture(&gpu, textures.layout(), [230, 236, 245, 255]);
        meshes.add_builtins(gpu.device(), builtin_texture);
        let targets = FrameTargets::new(gpu.device(), gpu.scene_size(), msaa);
        let post = presentation_bloom.then(|| new_post(&gpu, &targets));
        let particles = crate::particles::Particles::new(gpu.device(), gpu.scene_format(), &camera_layout, textures.layout(), white_texture.clone(), crate::particles::PassTarget { samples, depth: true, flat: false });
        let overlay = ParticleOverlay::new(&gpu, &camera_layout, textures.layout(), white_texture.clone());
        let projected = crate::projected::Projected::new(gpu.device(), gpu.format(), textures.layout());
        let budget = Budget::from_plan(package.files.get(crate::asset_groups::PLAN_PATH).map(Vec::as_slice))?;
        let groups = AssetGroups::new(package, &assets, budget)?;
        let ui = crate::ui::Surface::new(gpu.device(), gpu.format(), package)?;
        Ok(Self {
            residency: TextureResidency::new(budget, groups),
            world: World3d::new(pass, meshes, particles, environment_sources, white_texture),
            clock: GpuClock::default(),
            timed: None,
            gpu_times: Vec::new(),
            pace: Pace::default(),
            drawn: 0,
            live: false,
            offered: false,
            gpu,
            targets,
            textures,
            scene,
            post,
            presentation_bloom,
            render_pipeline: None,
            projected,
            ui,
            mouse: None,
            overlay,
            world_visible: true,
            is_2d: false,
            stats: Stats::default(),
        })
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        self.gpu.resize(width, height);
        self.resize_targets();
    }

    fn resize_targets(&mut self) {
        self.targets.resize(self.gpu.device(), self.gpu.scene_size());
        if let Some(post) = &mut self.post {
            post.resize(self.gpu.device(), self.gpu.queue(), sizes(&self.gpu), self.targets.depth());
        }
    }

    /// How large this frame's scene is drawn: a 3D world as large as the game says (`scale` of the scene pass), and on a
    /// screen of three pixels to a point with the pixels of one of two, since nobody sees the others. The UI keeps them
    /// all. Projected geometry is drawn over the finished picture with the scene's depth, so that needs its full size.
    fn size_scene(&mut self, s: &WorldSnapshot) {
        let world = s.camera3d.is_some() && s.projected_world_visible && s.projected_geometry.is_empty();
        let range @ [least, most] = self.scale_range();
        let paced = world && least < most;
        if self.timed.is_some() || paced {
            self.clock.start(self.gpu.device(), self.gpu.queue());
        }
        // A post chain that runs anyway brings a smaller picture to the surface for nothing.
        let shown_by_post = self.gpu.scene_format() != self.gpu.format();
        let full = if world && shown_by_post { pace::world_share(self.gpu.pixel_ratio()) } else { 1. };
        // What else brings it there is built beside the frames; the world keeps its size until then.
        let own = if paced && (shown_by_post || self.gpu.post_is_ready()) { self.pace.scale(range) } else { most };
        let share = if world { full * own } else { 1. };
        if self.gpu.share_scene(share) {
            self.resize_targets();
        }
    }

    /// The least and the most of its full size the game has a 3D world drawn at on this screen.
    fn scale_range(&self) -> [f64; 2] {
        // Without a player who looks on, pictures are compared.
        let unsaid = if self.live { pace::UNSAID } else { [1.; 2] };
        pace::on_screen(self.render_pipeline.and_then(|frame| frame.scale).unwrap_or(unsaid), self.gpu.pixel_ratio())
    }

    /// Takes the GPU times that have come back: for a report, and to keep pace.
    fn take_gpu_times(&mut self) {
        let frames = self.clock.times(self.gpu.device(), self.gpu.queue());
        let range @ [least, most] = self.scale_range();
        self.pace.take(&frames, self.clock.under_way(), (least < most && !self.is_2d).then_some(range));
        if self.timed.is_some() {
            self.gpu_times.extend(frames);
        }
    }

    /// The window surface and device, for the startup screen's last frame and
    /// for the error screen of a game that stopped.
    pub fn target(&self) -> Target<'_> {
        self.gpu.target()
    }

    /// Make a lost window surface again (Gpu::recreate_surface).
    pub fn recreate_surface(&mut self) -> R<()> {
        self.gpu.recreate_surface()
    }

    pub fn resolution(&self) -> [u32; 2] {
        self.gpu.size()
    }

    /// How fast the GPU ran lately, of the fastest it can; None while nobody measures it.
    pub(crate) fn gpu_speed(&self) -> Option<f64> {
        self.pace.speed()
    }

    /// The share of the surface's width the world is drawn at now.
    pub(crate) fn world_share(&self) -> f64 {
        f64::from(self.gpu.scene_size()[0]) / f64::from(self.gpu.size()[0])
    }

    /// The adapter's description.
    pub fn adapter(&self) -> &str {
        self.gpu.name()
    }

    pub(crate) fn memory_profile(&self) -> WindowsGpuMemory {
        self.gpu.memory_profile()
    }

    pub fn set_lod_enabled(&mut self, enabled: bool) {
        self.world.set_lod_enabled(enabled);
        self.scene.set_levels(enabled);
    }

    /// Whether the post chain is allocated (reported as "bloom_enabled").
    pub fn bloom_enabled(&self) -> bool {
        self.post.is_some()
    }

    pub fn projected_buffer_bytes(&self)->usize {self.projected.retained_bytes()}

    /// What the last frame submitted.
    pub fn counts(&self) -> &Counts {
        self.stats.counts()
    }

    /// Milliseconds of CPU time by phase of the last frame.
    pub fn cpu_phases(&self) -> impl Iterator<Item = (&'static str, f64)> {
        [("ui_raster", self.ui.raster_ms()), ("programs", self.scene.waited_for_programs().0)].into_iter().chain(self.stats.phases())
    }

    /// The materials whose programs the last frame stood still for; the first few of many.
    pub(crate) fn waited_for(&self) -> &[String] {
        self.scene.waited_for_programs().1
    }

    /// The GPU times of the frames that came back since the last call (`--gpu-times`), by pass.
    pub(crate) fn gpu_times(&mut self) -> Vec<BTreeMap<&'static str, f64>> {
        std::mem::take(&mut self.gpu_times)
    }

    /// Have every frame timed (`--gpu-times`).
    pub(crate) fn time_frames(&mut self) {
        self.timed = Some(1);
    }

    /// Have as many of them timed as a world that may shrink does, which it then takes no more notice of.
    #[cfg(any(embedded, test))]
    pub(crate) fn time_some_frames(&mut self) {
        self.timed = Some(PACED_FRAMES);
    }

    /// What was drawn last: how large the world, and each visible mesh with its triangles.
    pub(crate) fn world_report(&self, s: &WorldSnapshot) -> serde_json::Value {
        serde_json::json!({"size": self.gpu.scene_size(), "meshes": self.scene.mesh_report(s)})
    }

    pub(crate) fn gpu_allocator_report(&self) -> Option<serde_json::Value> {
        let allocator = self.gpu.device().generate_allocator_report()?;
        Some(serde_json::json!({
            "reserved_bytes": allocator.total_reserved_bytes,
            "allocated_bytes": allocator.total_allocated_bytes,
            "block_count": allocator.blocks.len(),
            "startup_texture_allocations": allocator.allocations.iter().filter(|allocation| allocation.name == "startup screen").count(),
        }))
    }

    pub fn sprite_plan_revision(&self)->Option<u64> {self.residency.plan_revision()}

    pub fn sync_sprite_resources(&mut self,s:&WorldSnapshot,update:unone_engine::SpriteResourcePlanUpdate,package:&Package)->R<()> {
        self.residency.sync(&self.gpu, &mut self.textures, s, update, package)
    }

    #[cfg(embedded)]
    pub(crate) fn set_host_image(&mut self, id: &str, bytes: &[u8]) -> bool {
        self.ui.set_host_image(id, bytes)
    }
    /// The game's asset group requests; their revision tells what this renderer already has.
    pub(crate) fn asset_groups(&mut self) -> &mut AssetGroups {
        self.residency.groups_mut()
    }

    pub fn sprite_feedback(&mut self,s:&WorldSnapshot)->unone_engine::PresentationResourceInput {
        self.residency.feedback(s)
    }

    /// The files of the pictures the last frame lacked because the app was still downloading them.
    #[cfg(any(embedded, test))]
    pub(crate) fn pictures_coming(&self) -> Vec<String> {
        let mut files = self.textures.missed();
        files.extend(self.ui.pictures_coming());
        files
    }

    pub fn sprite_resource_report(&self)->serde_json::Value {
        self.residency.report(&self.textures)
    }

    // Full geometry hashes are evidence for reports, not rendering work. In
    // particular, animated multi-megabyte batches must not be hashed at 60 Hz.
    pub fn presentation_report(&self,s:&WorldSnapshot)->serde_json::Value {
        let mut rows=self.world.rows().as_array().cloned().unwrap_or_default();
        rows.extend(crate::projected::rows(&s.projected_geometry));
        serde_json::Value::Array(rows)
    }

    pub fn render(&mut self, s: &WorldSnapshot, package: &Package) -> R<bool> {
        crate::ensure_native_supported(s)?;
        self.render_pipeline = s.render_pipeline.as_ref().map(PipelineFrame::from_snapshot);
        let started = std::time::Instant::now();
        self.size_scene(s);
        self.prepare(s)?;
        self.projected.prepare(self.gpu.device(),self.gpu.queue(),self.textures.bind_groups(),|id|self.textures.coming(id),&s.projected_geometry)?;
        self.stats.upload(self.projected.uploaded());
        self.prepare_ui(s, package)?;
        self.stats.upload(self.overlay.prepare(&self.gpu,s,&mut self.textures));
        self.stats.ran(Phase::Prepare, started);
        let started = std::time::Instant::now();
        let Some(output) = self.gpu.acquire()? else {
            return Ok(false);
        };
        self.stats.ran(Phase::Acquire, started);
        let started = std::time::Instant::now();
        let view = output.texture.create_view(&Default::default());
        let mut encoder = self.gpu.device().create_command_encoder(&Default::default());
        self.draw(&mut encoder, &view);
        self.gpu.queue().submit([encoder.finish()]);
        self.clock.submitted(self.gpu.device(), self.gpu.queue());
        self.take_gpu_times();
        self.drawn += 1;
        if self.live && self.drawn == 1 {
            self.go_on_beside();
        }
        self.residency.submitted(s,self.scene_visible());
        self.stats.ran(Phase::EncodeSubmit, started);
        let started = std::time::Instant::now();
        self.gpu.queue().present(output);
        self.stats.ran(Phase::Present, started);
        Ok(true)
    }

    /// Prepare the world: hidden, the 2D path, or the 3D path after its sprites.
    fn prepare(&mut self, s: &WorldSnapshot) -> R<()> {
        self.world_visible=s.projected_world_visible;
        if !self.world_visible {
            self.is_2d=false;
            self.stats.begin_prepare();
            self.stats.batched(None);
            self.world.hide();
            return self.prepare_scene(s, Space::Hidden);
        }
        self.world.forget_removed_heightfields(s);
        let Some(camera) = &s.camera3d else {
            return self.prepare_2d(s);
        };
        self.is_2d = false;
        self.stats.begin_prepare();
        self.prepare_scene(s, Space::World(crate::lod::View::new(camera, self.gpu.aspect())))?;
        self.world.prepare(&self.gpu, s, camera, &self.textures, &mut self.stats)
    }

    fn prepare_2d(&mut self, s: &WorldSnapshot) -> R<()> {
        if !s.heightfields.is_empty() {
            return Err("NATIVE_HEIGHTFIELD_CAMERA3D_REQUIRED: heightfields require a perspective camera".into());
        }
        self.is_2d = true;
        self.stats.begin_prepare();
        self.stats.batched(None);
        self.world.clear_rows();
        self.prepare_scene(s, Space::Flat)
    }

    fn prepare_scene(&mut self, s: &WorldSnapshot, space: Space) -> R<()> {
        self.scene.prepare(&self.gpu, s, &mut self.textures, &self.residency, space, &mut self.stats)
    }

    /// Says that a player looks on: what is not ready once the game has begun comes a moment later instead of halting it.
    pub(crate) fn play_live(&mut self) {
        self.live = true;
        self.scene.build_programs_beside();
    }

    fn go_on_beside(&mut self) {
        self.textures.wait_for_pictures(false);
        self.scene.wait_for_programs(false);
        self.ui.whole_at_once(false);
    }

    pub(crate) fn leave_out_bad_pictures(&mut self, lenient: bool) {
        self.ui.leave_out_bad_pictures(lenient);
    }

    pub(crate) fn picture_errors(&self) -> crate::recovery::PictureErrors {
        self.ui.picture_errors()
    }

    /// What the player does to the next frame: where the mouse is, in pixels, and how far each list is scrolled.
    pub(crate) fn follow_player(&mut self, mouse: Option<[f64; 2]>, offsets: &crate::ui::Offsets) {
        self.mouse = mouse;
        self.ui.scrolled(offsets);
    }
    /// Whether the last frame showed something else, or nothing, in place of the system's mouse pointer.
    pub(crate) fn replaces_pointer(&self) -> bool {
        self.ui.replaces_pointer()
    }

    fn prepare_ui(&mut self, s: &WorldSnapshot, package: &Package) -> R<()> {
        let [width, height] = self.gpu.size();
        // Following components sit where their entities project this frame.
        let followed=s.ui.as_deref().filter(|tree|tree.has_follow()).map(|tree|{
            let view_height=s.camera.visible_height();
            let view_width=view_height*f64::from(width)/f64::from(height.max(1));
            tree.resolve_follow(|follow|s.entities.get(&follow.entity).map(|entity|(
                50.0+(entity.transform.x+follow.x-s.camera.position.x)/view_width*100.0,
                50.0+(entity.transform.y+follow.y-s.camera.position.y)/view_height*100.0)))
        });
        self.ui.prepare(self.gpu.device(),self.gpu.queue(),followed.as_ref().or(s.ui.as_deref()),&s.ui_image_batches,width,height,package)?;
        self.stats.upload(self.ui.upload_bytes());
        self.ui.point(self.gpu.device(), self.gpu.queue(), s.ui_cursor.as_ref(), self.mouse, [width, height], package)?;
        Ok(())
    }

    fn draw(&mut self, encoder: &mut wgpu::CommandEncoder, view: &wgpu::TextureView) {
        // Capture redraws this same frame. Report its counts, not a sum of the
        // presentation and capture (the 2D path used to double them).
        self.stats.clear_draws();
        self.clock.begin(self.drawn.is_multiple_of(self.timed.unwrap_or(PACED_FRAMES)) || self.pace.in_a_hurry());
        let frame = self.render_pipeline;
        let scene_view = self.prepare_post(frame);
        self.draw_scene(encoder, scene_view.as_ref().unwrap_or(view));
        self.finish_frame(encoder, view, frame, scene_view.is_some());
    }

    /// The view the scene draws into when this frame goes through the post
    /// chain, or None to draw straight to the target. The chain is made the
    /// first time a frame needs it. A frame without a declared pipeline runs
    /// presentation Bloom with its own settings, or no post pass, whatever an
    /// earlier pipeline set. Runs inside `draw`, so a capture runs it too.
    fn prepare_post(&mut self, frame: Option<PipelineFrame>) -> Option<wgpu::TextureView> {
        let presentation = frame.is_none() && self.presentation_bloom;
        let settings = frame.map(|frame| frame.post).unwrap_or_default();
        // A scene in the target's own format and size is shown as it is; any other the chain brings there, with no pass on too.
        // A picture that is read on its way cannot be the surface's.
        if !presentation && !settings.any() && self.gpu.scene_is_surface() && !self.scene.reads_picture() {
            return None;
        }
        let post = self.post.get_or_insert_with(|| new_post(&self.gpu, &self.targets));
        if presentation {
            post.use_presentation(self.gpu.queue());
        } else {
            post.configure(self.gpu.queue(), settings, self.world.lens(), !self.is_2d);
        }
        Some(post.scene_view().clone())
    }

    /// The world and the sprites over it; the sprites alone on the 2D path.
    fn draw_scene(&mut self, encoder: &mut wgpu::CommandEncoder, target: &wgpu::TextureView) {
        if self.is_2d {
            self.draw_sprites(encoder, target, true);
        } else {
            self.draw_world(encoder, target);
            // A pass brings the whole picture into the GPU and out again, also one that draws nothing.
            if self.scene.has_sprites() {
                self.draw_sprites(encoder, target, false);
            }
        }
    }

    fn draw_world(&mut self, encoder: &mut wgpu::CommandEncoder, view: &wgpu::TextureView) {
        // Bringing a picture out of the GPU's own memory costs a phone a good part of drawing it: only what is read again.
        let keep_depth = self.post.as_ref().is_some_and(PostChain::reads_depth) || self.projected.shows();
        let onto = WorldTarget { targets: &self.targets, view, clear: clear_color(self.gpu.scene_format()), keep_color: self.scene.has_sprites(), keep_depth, copy: self.textures.scene_copy() };
        self.world.draw(encoder, onto, &self.scene, self.scene_visible(), &self.clock, &mut self.stats);
        if keep_depth {
            self.targets.resolve_depth(encoder);
        }
    }

    /// The sprites into `view`, cleared first on the 2D path.
    fn draw_sprites(&mut self, encoder: &mut wgpu::CommandEncoder, view: &wgpu::TextureView, clear: bool) {
        let load = if clear { wgpu::LoadOp::Clear(clear_color(self.gpu.scene_format())) } else { wgpu::LoadOp::Load };
        let scene_pass = self.scene_pass_enabled();
        self.scene.draw(encoder, self.targets.color(view, load, false), self.targets.pass_depth(), &self.textures, scene_pass, &self.clock, &mut self.stats);
    }

    /// The post chain, then projected geometry, the UI, the particles over it and the mouse pointer. The UI is drawn in the chain's last pass
    /// where nothing comes between, so that the picture leaves the GPU once.
    fn finish_frame(&mut self, encoder: &mut wgpu::CommandEncoder, view: &wgpu::TextureView, frame: Option<PipelineFrame>, post: bool) {
        let post = self.post.as_ref().filter(|_| post);
        let ui = frame.is_none_or(|frame| frame.ui) && self.ui.shows();
        let particles = self.overlay.draw_calls();
        let pointer = self.ui.shows_pointer();
        self.stats.draw_uncounted(u64::from(ui) + particles + u64::from(pointer));
        let over = |mut pass: wgpu::RenderPass<'_>| {
            if ui {
                self.ui.draw(&mut pass);
            }
            self.overlay.draw(&mut pass);
            if pointer {
                self.ui.draw_pointer(&mut pass);
            }
        };
        let projected = frame.is_none_or(|frame| frame.projected) && self.projected.shows();
        if let Some(post) = post {
            let pass = post.encode(encoder, view, &self.clock);
            if !projected {
                over(pass);
                return;
            }
        }
        if projected {
            self.projected.draw(encoder,view,self.targets.depth(),self.is_2d,self.gpu.size());
            let (batches, triangles) = self.projected.drawn();
            self.stats.draw_batches(batches, triangles);
        }
        if ui || particles > 0 || pointer {
            over(crate::ui::Surface::over(encoder, view, self.clock.pass("ui")));
        }
    }

    /// Whether this frame runs the scene pass: always without a declared
    /// pipeline, else as the pipeline says. Sprites draw when it is on.
    fn scene_pass_enabled(&self) -> bool {
        self.render_pipeline.is_none_or(|frame| frame.scene)
    }

    /// Whether the world is drawn this frame: the scene pass is on and the
    /// projected world does not hide it.
    fn scene_visible(&self) -> bool {
        self.world_visible && self.scene_pass_enabled()
    }
}

fn sizes(gpu: &Gpu) -> Sizes {
    Sizes { scene: gpu.scene_size(), surface: gpu.size() }
}

fn new_post(gpu: &Gpu, targets: &FrameTargets) -> PostChain {
    PostChain::new(gpu.device(), gpu.programs().post(gpu.device(), gpu.scene_format(), gpu.format()), sizes(gpu), targets.depth())
}

/// A boolean option of content/presentation.json; false when absent or unreadable.
/// Whether the scene is drawn for a post chain (Gpu::keep_bright_light).
fn keeps_bright_light(package: &Package) -> bool {
    presentation_flag(package, "bloom") || pipeline::declares_post(package)
}

fn presentation_flag(package: &Package, key: &str) -> bool {
    package
        .get("content/presentation.json")
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .and_then(|value| value.get(key).and_then(serde_json::Value::as_bool))
        .unwrap_or(false)
}
