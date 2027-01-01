//! The window with what draws the game in it, and what stays of them while the app is in the background.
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

    pub(super) fn view(&self) -> physical::View {
        physical::View::of(&self.window)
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
