//! The player's reactions to its host, shared by winit's event loop and
//! embed.rs: window lifecycle and input.
use winit::{
    application::ApplicationHandler,
    dpi::PhysicalSize,
    event::{ElementState, WindowEvent},
    event_loop::ActiveEventLoop,
    window::WindowId,
};

use super::{App, sight};
use crate::{R, application, host::{HostLoop, SharedWindow, window_attributes}, keep_awake, render::Renderer};

impl App {
    pub(crate) fn on_resumed(&mut self, event_loop: &dyn HostLoop) {
        keep_awake();
        if self.display.is_none() && let Err(error) = self.open_display(event_loop) {
            self.fail(error, event_loop);
            return;
        }
        // Back from a suspend (the window was dropped): leaving it paused froze
        // the game after the app returned to the foreground.
        self.pace.resume();
    }

    fn open_display(&mut self, event_loop: &dyn HostLoop) -> R<()> {
        let mut attributes = window_attributes(self.settings.window_size());
        if cfg!(target_os = "windows") && self.game.is_replay() {
            attributes = attributes.with_active(false);
        }
        let window: SharedWindow = event_loop.create_window(attributes)?;
        let renderer = pollster::block_on(Renderer::new(window.clone(), self.game.package(), self.gpu_memory))?;
        self.adopt(window, renderer)
    }

    pub(crate) fn on_suspended(&mut self) {
        self.controls.hidden(sight(&self.game, &self.display));
        self.display = None;
        self.pace.pause();
        self.audio.pause();
    }

    pub(crate) fn on_window_event(&mut self, event_loop: &dyn HostLoop, id: WindowId, event: WindowEvent) {
        if self.display.as_ref().is_none_or(|display| display.window.id() != id) {
            return;
        }
        if self.stopped.is_some() {
            self.on_stopped_event(event_loop, event);
            return;
        }
        match event {
            WindowEvent::CloseRequested => self.quit(event_loop),
            WindowEvent::Resized(size) => self.on_resized(event_loop, size),
            WindowEvent::RedrawRequested => self.on_redraw(event_loop),
            // A replay hears no device.
            _ if self.game.is_replay() => {}
            event if self.quits(&event) => self.quit(event_loop),
            event => self.controls.event(event, sight(&self.game, &self.display)),
        }
    }

    /// Ends the run with its report.
    pub(super) fn quit(&mut self, event_loop: &dyn HostLoop) {
        self.finish();
        event_loop.exit();
    }

    /// Whether this is the Escape that ends a game which does not answer it itself.
    fn quits(&self, event: &WindowEvent) -> bool {
        let WindowEvent::KeyboardInput { event, .. } = event else { return false };
        application::escape_quits(&self.game.snapshot().application, event.physical_key, event.state == ElementState::Pressed)
    }

    /// After a failure, interactive play only keeps its error on screen.
    fn on_stopped_event(&mut self, event_loop: &dyn HostLoop, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                if let Some(display) = &mut self.display {
                    display.renderer.resize(size.width, size.height);
                }
                self.draw_stopped();
            }
            WindowEvent::RedrawRequested => self.draw_stopped(),
            _ => {}
        }
    }

    fn on_resized(&mut self, event_loop: &dyn HostLoop, size: PhysicalSize<u32>) {
        self.keep_shape(size);
        if let Err(error) = self.game.set_viewport(size.width, size.height) {
            self.fail(error, event_loop);
            return;
        }
        if let Some(display) = &mut self.display {
            display.renderer.resize(size.width, size.height);
        }
    }

    /// A game that keeps its design shape holds the window to it, following
    /// the side the user dragged (a height-only drag sets the width); the
    /// corrected size arrives as another Resized.
    fn keep_shape(&self, size: PhysicalSize<u32>) {
        let shaped = self.game.display().filter(|display| display.aspect == unone_engine::AspectMode::Keep);
        let (Some(shaped), Some(display)) = (shaped, &self.display) else { return };
        if size.width == 0 || size.height == 0 || self.game.is_replay() {
            return;
        }
        let aspect = shaped.aspect_ratio();
        let [was_width, was_height] = display.renderer.resolution();
        let (width, height) = if size.width.abs_diff(was_width) >= size.height.abs_diff(was_height) {
            (size.width, (f64::from(size.width) / aspect).round().max(1.0) as u32)
        } else {
            ((f64::from(size.height) * aspect).round().max(1.0) as u32, size.height)
        };
        if width.abs_diff(size.width) > 1 || height.abs_diff(size.height) > 1 {
            display.window.request_inner_size(PhysicalSize::new(width, height));
        }
    }

    pub(crate) fn on_about_to_wait(&mut self) {
        if !self.pace.is_paused() && self.stopped.is_none() && let Some(display) = &self.display {
            display.window.request_redraw();
        }
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        self.on_resumed(event_loop)
    }
    fn suspended(&mut self, _: &ActiveEventLoop) {
        self.on_suspended()
    }
    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        self.on_window_event(event_loop, id, event)
    }
    fn about_to_wait(&mut self, _: &ActiveEventLoop) {
        self.on_about_to_wait()
    }
}
