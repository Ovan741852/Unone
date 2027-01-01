//! The window with what draws the game in it, and what stays of them while the app is in the background.
use std::{sync::LazyLock, time::{Duration, Instant}};

use unone_engine::WindowsGpuMemory;
use winit::dpi::PhysicalSize;

use super::Display;
use crate::{R, Settings, host::SharedWindow, physical, render::Renderer};

impl Display {
    /// A lenient game goes on without the pictures that cannot be read.
    pub(super) fn new(mut renderer: Renderer, window: SharedWindow, settings: &Settings, lenient: bool, memory: WindowsGpuMemory) -> R<Self> {
        if renderer.memory_profile() != memory {
            return Err("WINDOWS_GPU_MEMORY_MISMATCH: startup and game device settings differ".into());
        }
        renderer.set_lod_enabled(!settings.disable_lod);
        renderer.leave_out_bad_pictures(lenient);
        if settings.goes_on_beside() {
            renderer.play_live();
        }
        if settings.gpu_times {
            renderer.time_frames();
        }
        window.set_pointer_visible(true);
        Ok(Self { renderer, window, system_pointer: true })
    }

    /// The system's pointer, unless the game has one of its own or wants none.
    pub(super) fn show_pointer(&mut self, shown: bool) {
        if self.system_pointer != shown {
            self.system_pointer = shown;
            self.window.set_pointer_visible(shown);
        }
    }

    /// With UNONE_SLOW_FRAME_MS set, say where a frame that worked longer spent its time.
    pub(super) fn note_slow_frame(&self, frame: u64, steps: usize, waited: Duration, [ticking, ticked, loaded, sounded]: [Instant; 4]) {
        static LIMIT: LazyLock<Option<f64>> = LazyLock::new(|| std::env::var("UNONE_SLOW_FRAME_MS").ok()?.parse().ok());
        let ms = |from: Instant, to: Instant| (to - from).as_secs_f64() * 1000.;
        let Some(limit) = *LIMIT else { return };
        let now = Instant::now();
        let work = ms(ticking, now) - waited.as_secs_f64() * 1000.;
        if work < limit {
            return;
        }
        let phases: Vec<String> = self.renderer.cpu_phases()
            .filter(|(_, ms)| *ms >= 0.5).map(|(name, ms)| format!("{name}={ms:.1}")).collect();
        println!("UNONE_SLOW_FRAME frame={} work={work:.1} ticks={steps} tick={:.1} audio={:.1} textures={:.1} draw={:.1} [{}]",
            frame, ms(ticking, ticked), ms(loaded, sounded), ms(ticked, loaded), ms(sounded, now), phases.join(" "));
    }

    pub(super) fn view(&self) -> physical::View {
        physical::View::of(&self.window)
    }

    /// How long the last drawing waited for the screen, which is not work.
    pub(super) fn waited(&self) -> Duration {
        let phases = self.renderer.cpu_phases();
        Duration::from_secs_f64(phases.filter(|(name, _)| *name == "acquire").map(|(_, ms)| ms / 1000.).sum())
    }

    /// Holds the window to the shape of its game, following the side the user
    /// dragged to `size` (a height-only drag sets the width); the corrected
    /// size arrives as another Resized.
    pub(super) fn keep_shape(&self, aspect: f64, size: PhysicalSize<u32>) {
        if size.width == 0 || size.height == 0 {
            return;
        }
        let [was_width, was_height] = self.renderer.resolution();
        let (width, height) = if size.width.abs_diff(was_width) >= size.height.abs_diff(was_height) {
            (size.width, (f64::from(size.width) / aspect).round().max(1.0) as u32)
        } else {
            ((f64::from(size.height) * aspect).round().max(1.0) as u32, size.height)
        };
        if width.abs_diff(size.width) > 1 || height.abs_diff(size.height) > 1 {
            self.window.request_inner_size(PhysicalSize::new(width, height));
        }
    }

    pub(super) fn let_go_of_idle(&mut self) {
        self.renderer.let_go_of_idle();
    }

    /// The app goes to the background, and its window may go.
    pub(super) fn rest(mut self) -> Resting {
        self.renderer.leave_window();
        Resting(self.renderer)
    }
}

/// What takes long to make again, still on the GPU.
pub(super) struct Resting(Renderer);

impl Resting {
    pub(super) fn offer_pictures(&mut self) {
        self.0.offer_pictures();
    }

    /// None when it cannot go on, and everything has to be made again.
    pub(super) fn back_in(mut self, window: SharedWindow) -> Option<Renderer> {
        let back = self.0.enter_window(window);
        if let Err(error) = &back {
            println!("UNONE_RENDERER_ANEW: {error}");
        }
        back.is_ok().then_some(self.0)
    }
}
