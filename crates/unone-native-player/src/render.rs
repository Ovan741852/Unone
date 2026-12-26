//! The native world renderer: the 3D world, 2D sprites, projected geometry,
//! the post chain and UI drawn to the window surface each frame.
mod assets;
mod batches;
mod capture;
mod clock;
mod decode_ahead;
mod effects2d;
mod gpu;
mod material_samplers;
mod meshes;
mod meshes2d;
mod particle_overlay;
mod pipeline;
mod post;
mod programs;
mod scene2d;
mod scene_pass;
mod sprites2d;
mod stats;
mod texture_decode;
mod textures;
mod world3d;

use unone_engine::{WindowsGpuMemory, WorldSnapshot};

use crate::{Package, asset_groups::AssetGroups, host::SharedWindow, sprite_resources::{Budget, TextureCatalog}};
use clock::GpuClock;
use gpu::{FrameTargets, Msaa, clear_color};
pub use gpu::{Gpu, Target};
use meshes::Meshes;
use particle_overlay::ParticleOverlay;
use pipeline::PipelineFrame;
pub(crate) use pipeline::srgb_to_linear;
use post::{PostChain, Sizes};
pub(crate) use scene2d::ensure_supported as ensure_scene_supported;
use scene2d::{Scene2d, Space};
use scene_pass::ScenePass;
use stats::Stats;
use textures::{TextureResidency, Textures, solid_texture};
use world3d::World3d;

type R<T> = Result<T, String>;

/// The most pixels to a point a 3D world is drawn with, as in the Web player.
const MOST_WORLD_PIXELS: f64 = 2.;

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
    /// Particles over the UI, the frame's last pass.
    overlay: ParticleOverlay,
    /// False while the projected world hides the 3D world. Sprites still
    /// draw, but they are not acknowledged as presented.
    world_visible: bool,
    /// The scene has no 3D camera: sprites draw on their own.
    is_2d: bool,
    pub(crate) stats: Stats,
    clock: GpuClock,
}

impl Renderer {
    pub async fn new(window: SharedWindow, package: &Package, memory_profile: WindowsGpuMemory, timed: bool) -> R<Self> {
        Self::with_gpu(Gpu::new(window, memory_profile, timed).await?, package)
    }

    /// Builds the pipelines and package resources on a GPU context that may
    /// already have drawn the startup screen.
    pub fn with_gpu(mut gpu: Gpu, package: &Package) -> R<Self> {
        let presentation_bloom = presentation_flag(package, "bloom");
        if presentation_bloom || pipeline::declares_post(package) {
            gpu.keep_bright_light();
        }
        // Explicit "antialias": true selects 4x MSAA for the world and sprite
        // passes. An adapter without 4x support for these formats keeps
        // single sampling.
        let samples = gpu.samples(presentation_flag(package, "antialias"));
        let msaa = (samples > 1).then(|| Msaa::new(&gpu.device, gpu.scene_size(), gpu.scene_format));
        let camera_layout = scene_pass::camera_layout(&gpu.device);
        let texture_layout = Textures::create_layout(&gpu.device);
        let pass = ScenePass::new(&gpu, &camera_layout, &texture_layout, samples);
        let scene = Scene2d::new(&gpu, &camera_layout, &texture_layout, samples);
        let assets = assets::read_manifest(package)?;
        let index = assets::index_assets(&assets)?;
        let environment_sources = assets::environment_sources(&assets, package)?;
        let mut textures = Textures::new(texture_layout, TextureCatalog::new(&assets)?);
        let mut meshes = Meshes::load(&gpu, &assets, &index, package, &mut textures)?;
        let builtin_texture = solid_texture(&gpu, &textures.layout, [230, 236, 245, 255]);
        let white_texture = solid_texture(&gpu, &textures.layout, [255, 255, 255, 255]);
        meshes.add_builtins(&gpu.device, builtin_texture);
        let targets = FrameTargets::new(&gpu.device, gpu.scene_size(), msaa);
        let post = presentation_bloom.then(|| new_post(&gpu, &targets));
        let particles = crate::particles::Particles::new(&gpu.device, gpu.scene_format, &camera_layout, &textures.layout, white_texture.clone(), crate::particles::PassTarget { samples, depth: true });
        let overlay = ParticleOverlay::new(&gpu, &camera_layout, &textures.layout, white_texture.clone());
        let projected = crate::projected::Projected::new(&gpu.device, gpu.config.format, &textures.layout);
        let budget = Budget::from_plan(package.files.get(crate::asset_groups::PLAN_PATH).map(Vec::as_slice))?;
        let groups = AssetGroups::new(package, &assets, budget)?;
        let ui = crate::ui::Surface::new(&gpu.device, gpu.config.format, package)?;
        Ok(Self {
            residency: TextureResidency::new(budget, groups),
            world: World3d::new(pass, meshes, particles, environment_sources, white_texture),
            clock: GpuClock::new(&gpu.device, &gpu.queue),
            gpu,
            targets,
            textures,
            scene,
            post,
            presentation_bloom,
            render_pipeline: None,
            projected,
            ui,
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
        self.targets.resize(&self.gpu.device, self.gpu.scene_size());
        if let Some(post) = &mut self.post {
            post.resize(&self.gpu.device, &self.gpu.queue, sizes(&self.gpu), &self.targets.depth);
        }
    }

    /// How large this frame's scene is drawn. A 3D world on a screen of three pixels to a point is as many again as on
    /// one of two, and nobody sees them; the UI keeps them all. Projected geometry is drawn over the finished picture
    /// with the scene's depth, so that needs its full size.
    fn size_scene(&mut self, s: &WorldSnapshot) {
        let shown_by_post = self.gpu.scene_format != self.gpu.config.format;
        let fewer = shown_by_post && s.camera3d.is_some() && s.projected_world_visible && s.projected_geometry.is_empty();
        let share = if fewer { world_share(self.gpu.pixel_ratio()) } else { 1. };
        if share != self.gpu.scene_share {
            self.gpu.scene_share = share;
            self.resize_targets();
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
        [self.gpu.config.width, self.gpu.config.height]
    }

    /// The adapter's description.
    pub fn adapter(&self) -> &str {
        &self.gpu.name
    }

    pub(crate) fn memory_profile(&self) -> WindowsGpuMemory {
        self.gpu.memory_profile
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

    pub fn cpu_phases(&self) -> [(&'static str, f64); 9] {
        let stats = &self.stats;
        [
            ("ui_raster",self.ui.raster_ms),
            ("prepare", stats.prepare_ms),
            ("classify", stats.classify_ms),
            ("instance_upload", stats.upload_ms),
            ("sprite_prepare", stats.sprite_prepare_ms),
            ("sprite_upload", stats.sprite_upload_ms),
            ("acquire", stats.acquire_ms),
            ("encode_submit", stats.submit_ms),
            ("present", stats.present_ms),
        ]
    }

    /// The GPU times of the frames that came back since the last call (`--gpu-times`), by pass.
    pub(crate) fn gpu_times(&mut self) -> Vec<std::collections::BTreeMap<&'static str, f64>> {
        self.clock.times(&self.gpu.device)
    }

    pub(crate) fn gpu_allocator_report(&self) -> Option<serde_json::Value> {
        let allocator = self.gpu.device.generate_allocator_report()?;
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

    #[cfg(target_os = "ios")]
    pub(crate) fn set_host_image(&mut self, id: &str, bytes: &[u8]) -> bool {
        self.ui.set_host_image(id, bytes)
    }
    /// The game's asset group requests; their revision tells what this renderer already has.
    pub(crate) fn asset_groups(&mut self) -> &mut AssetGroups {
        &mut self.residency.groups
    }

    pub fn sprite_feedback(&mut self,s:&WorldSnapshot)->unone_engine::PresentationResourceInput {
        self.residency.feedback(s)
    }

    /// The files of the pictures the last frame lacked because the app was still downloading them.
    #[cfg(any(target_os = "ios", test))]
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
        self.projected.prepare(&self.gpu.device,&self.gpu.queue,self.textures.bind_groups(),|id|self.textures.coming(id),&s.projected_geometry)?;
        self.stats.uploaded+=self.projected.uploaded;
        self.prepare_ui(s, package)?;
        self.stats.uploaded+=self.overlay.prepare(&self.gpu,s,&mut self.textures);
        self.stats.prepare_ms = started.elapsed().as_secs_f64() * 1000.;
        let started = std::time::Instant::now();
        let Some(output) = self.acquire()? else {
            return Ok(false);
        };
        self.stats.acquire_ms = started.elapsed().as_secs_f64() * 1000.;
        let started = std::time::Instant::now();
        let view = output.texture.create_view(&Default::default());
        let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
        self.draw(&mut encoder, &view);
        self.gpu.queue.submit([encoder.finish()]);
        self.clock.submitted(&self.gpu.device, &self.gpu.queue);
        self.residency.submitted(s,self.scene_visible());
        self.stats.submit_ms = started.elapsed().as_secs_f64() * 1000.;
        let started = std::time::Instant::now();
        self.gpu.queue.present(output);
        self.stats.present_ms = started.elapsed().as_secs_f64() * 1000.;
        Ok(true)
    }

    /// The surface texture to draw this frame; None to skip the frame.
    fn acquire(&mut self) -> R<Option<wgpu::SurfaceTexture>> {
        match self.gpu.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t)
            | wgpu::CurrentSurfaceTexture::Suboptimal(t) => Ok(Some(t)),
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => Ok(None),
            wgpu::CurrentSurfaceTexture::Outdated => {
                self.gpu.surface.configure(&self.gpu.device, &self.gpu.config);
                Ok(None)
            }
            wgpu::CurrentSurfaceTexture::Lost => {
                self.gpu.recreate_surface()?;
                Ok(None)
            }
            _ => Err("NATIVE_SURFACE_INVALID".into()),
        }
    }

    /// Prepare the world: hidden, the 2D path, or the 3D path after its sprites.
    fn prepare(&mut self, s: &WorldSnapshot) -> R<()> {
        self.world_visible=s.projected_world_visible;
        if !self.world_visible {
            self.is_2d=false;
            self.stats.begin_prepare();
            self.stats.lod_ms=0.;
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
        self.stats.lod_ms = 0.;
        self.world.clear_rows();
        self.prepare_scene(s, Space::Flat)
    }

    fn prepare_scene(&mut self, s: &WorldSnapshot, space: Space) -> R<()> {
        self.scene.prepare(&self.gpu, s, &mut self.textures, &self.residency, space, &mut self.stats)
    }

    fn prepare_ui(&mut self, s: &WorldSnapshot, package: &Package) -> R<()> {
        let (width, height) = (self.gpu.config.width, self.gpu.config.height);
        // Following components sit where their entities project this frame.
        let followed=s.ui.as_deref().filter(|tree|tree.has_follow()).map(|tree|{
            let view_height=(s.camera.view_height/s.camera.zoom).max(0.0001);
            let view_width=view_height*f64::from(width)/f64::from(height.max(1));
            tree.resolve_follow(|follow|s.entities.get(&follow.entity).map(|entity|(
                50.0+(entity.transform.x+follow.x-s.camera.position.x)/view_width*100.0,
                50.0+(entity.transform.y+follow.y-s.camera.position.y)/view_height*100.0)))
        });
        self.ui.prepare(&self.gpu.device,&self.gpu.queue,followed.as_ref().or(s.ui.as_deref()),&s.ui_image_batches,width,height,package)?;
        self.stats.uploaded+=self.ui.upload_bytes;
        Ok(())
    }

    fn draw(&mut self, encoder: &mut wgpu::CommandEncoder, view: &wgpu::TextureView) {
        // Capture redraws this same frame. Report its counts, not a sum of the
        // presentation and capture (the 2D path used to double them).
        self.stats.clear_draws();
        self.clock.begin();
        let frame = self.render_pipeline;
        match self.prepare_post(frame) {
            Some(scene_view) => {
                self.draw_scene(encoder, &scene_view);
                self.post.as_ref().expect("prepare_post returned its scene view").encode(encoder, view, &self.clock);
            }
            None => self.draw_scene(encoder, view),
        }
        self.finish_frame(encoder, view, frame);
    }

    /// The view the scene draws into when this frame goes through the post
    /// chain, or None to draw straight to the target. The chain is made the
    /// first time a frame needs it. A frame without a declared pipeline runs
    /// presentation Bloom with its own settings, or no post pass, whatever an
    /// earlier pipeline set. Runs inside `draw`, so a capture runs it too.
    fn prepare_post(&mut self, frame: Option<PipelineFrame>) -> Option<wgpu::TextureView> {
        let presentation = frame.is_none() && self.presentation_bloom;
        let settings = frame.map(|frame| frame.post).unwrap_or_default();
        // A scene in the target's own format is shown as it is; in any other the chain brings it there, with no pass on too.
        if !presentation && !settings.any() && self.gpu.scene_format == self.gpu.config.format {
            return None;
        }
        let post = self.post.get_or_insert_with(|| new_post(&self.gpu, &self.targets));
        if presentation {
            post.use_presentation(&self.gpu.queue);
        } else {
            post.configure(&self.gpu.queue, settings, self.world.lens(), !self.is_2d);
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
        let color = self.targets.color(view, wgpu::LoadOp::Clear(clear_color(self.gpu.scene_format)));
        self.world.draw(encoder, color, self.targets.pass_depth(), &self.scene, self.scene_visible(), &self.clock, &mut self.stats);
        self.targets.resolve_depth(encoder);
    }

    /// The sprites into `view`, cleared first on the 2D path.
    fn draw_sprites(&mut self, encoder: &mut wgpu::CommandEncoder, view: &wgpu::TextureView, clear: bool) {
        let load = if clear { wgpu::LoadOp::Clear(clear_color(self.gpu.scene_format)) } else { wgpu::LoadOp::Load };
        let scene_pass = self.scene_pass_enabled();
        self.scene.draw(encoder, self.targets.color(view, load), self.targets.pass_depth(), &self.textures, scene_pass, &self.clock, &mut self.stats);
    }

    /// Projected geometry, the UI and the particles over it, over the finished
    /// scene.
    fn finish_frame(&mut self, encoder: &mut wgpu::CommandEncoder, view: &wgpu::TextureView, frame: Option<PipelineFrame>) {
        if frame.is_none_or(|frame| frame.projected) {
            self.projected.draw(encoder,view,&self.targets.depth,self.is_2d,self.gpu.config.width,self.gpu.config.height);
            self.stats.draws+=self.projected.draws;self.stats.triangles+=self.projected.triangles;
            self.stats.submitted+=self.projected.draws;
        }
        if frame.is_none_or(|frame| frame.ui) && self.ui.draw(encoder,view,self.clock.pass("ui")){self.stats.draws+=1;}
        self.stats.draws+=self.overlay.draw(encoder,view,&self.clock);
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

/// How large a 3D world is drawn on a screen of so many pixels to a point, of the screen.
fn world_share(pixel_ratio: f64) -> f64 {
    (MOST_WORLD_PIXELS / pixel_ratio).min(1.)
}

fn sizes(gpu: &Gpu) -> Sizes {
    Sizes { scene: gpu.scene_size(), surface: [gpu.config.width, gpu.config.height] }
}

fn new_post(gpu: &Gpu, targets: &FrameTargets) -> PostChain {
    PostChain::new(&gpu.device, gpu.scene_format, gpu.config.format, sizes(gpu), &targets.depth)
}

/// A boolean option of content/presentation.json; false when absent or unreadable.
fn presentation_flag(package: &Package, key: &str) -> bool {
    package
        .get("content/presentation.json")
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(bytes).ok())
        .and_then(|value| value.get(key).and_then(serde_json::Value::as_bool))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_world_has_two_pixels_to_a_point_at_most() {
        assert_eq!([1., 2., 4.].map(super::world_share), [1., 1., 0.5]);
    }
}
