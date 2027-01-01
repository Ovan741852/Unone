//! What a renderer gives back: in the background, and when the system is short of memory.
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

    /// While the game is played: every picture it does not show goes, and is loaded when it is shown again.
    pub(crate) fn let_go_of_idle(&mut self) {
        let bytes = self.residency.groups_mut().let_go() + self.textures.let_go_of_idle() + self.ui.let_go_of_idle();
        println!("UNONE_PICTURES_LET_GO: {} MB", bytes >> 20);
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
