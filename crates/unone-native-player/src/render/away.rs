//! A game in the background: what its renderer keeps, and how it goes on.
use super::Renderer;
use crate::{R, host::SharedWindow, purgeable};

impl Renderer {
    /// Lets go of the window and of what every frame draws anew. Pictures, text and programs stay, which would hold up
    /// the first frame after it.
    pub(crate) fn leave_window(&mut self) {
        // The decoders hand work to the GPU too.
        self.textures.stop_decoding();
        self.ui.stop_decoding();
        self.gpu.leave_window();
        self.textures.keep_scene_copy(&self.gpu, false);
        self.resize_targets();
    }

    /// From now on the system may take the pictures, until `enter_window`.
    pub(crate) fn offer_pictures(&mut self) {
        self.offered |= self.gpu.wait() && purgeable::offer(self.pictures());
    }

    /// The game is back, in `window`. After an error this renderer cannot draw there, and a new one has to.
    pub(crate) fn enter_window(&mut self, window: SharedWindow) -> R<()> {
        if std::mem::take(&mut self.offered) && !purgeable::take_back(self.pictures()) {
            return Err("the system needed the memory of the pictures".into());
        }
        self.gpu.enter_window(window)?;
        self.resize_targets();
        Ok(())
    }

    fn pictures(&self) -> impl Iterator<Item = &wgpu::Texture> + Clone {
        self.textures.resident().chain(self.ui.pictures())
    }
}
