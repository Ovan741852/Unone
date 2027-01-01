//! The player's reactions to its host, shared by winit's event loop and
//! embed.rs: window lifecycle and input.
use winit::{
    application::ApplicationHandler,
    dpi::PhysicalSize,
    event::{ElementState, WindowEvent},
    event_loop::ActiveEventLoop,
    window::WindowId,
};

use super::{App, Display, display::Resting, sight};
use crate::{R, application, host::{HostLoop, SharedWindow, window_attributes}, keep_awake, render::Renderer, settings::tool_run};

impl App {
    /// True when the pictures of before are still there, the host's among them.
    pub(crate) fn on_resumed(&mut self, event_loop: &dyn HostLoop) -> bool {
        keep_awake();
        let kept = if self.display.is_some() { Ok(true) } else { self.open_display(event_loop) };
        if kept.is_ok() {
            // Back from a suspend (the window was dropped): leaving it paused froze
            // the game after the app returned to the foreground.
            self.pace.resume();
        }
        kept.unwrap_or_else(|error| {
            self.fail(error, event_loop);
            false
        })
    }

    /// Says whether the display goes on with the pictures of the last one.
    fn open_display(&mut self, event_loop: &dyn HostLoop) -> R<bool> {
        let mut attributes = window_attributes(self.settings.window_size());
        if cfg!(target_os = "windows") && self.game.is_replay() {
            attributes = attributes.with_active(false);
        }
        let window: SharedWindow = event_loop.create_window(attributes)?;
        if let Some(renderer) = self.resting.take().and_then(|resting| resting.back_in(window.clone())) {
            return self.adopt(window, renderer).map(|()| true);
        }
        let renderer = pollster::block_on(Renderer::new(window.clone(), self.game.package(), self.gpu_memory))?;
        self.adopt(window, renderer).map(|()| false)
    }

    /// The app went to the background, and its window may go: what takes long to make again stays on the GPU.
    pub(crate) fn on_rested(&mut self, event_loop: &dyn HostLoop) {
        if let Some(display) = self.leave_display(event_loop) {
            self.resting = Some(display.rest());
        }
    }

    /// The system is short of memory (`EmbeddedPlayer::offer_pictures` says what goes).
    #[cfg(any(embedded, target_os = "macos"))]
    pub(crate) fn offer_pictures(&mut self) {
        self.resting.iter_mut().for_each(Resting::offer_pictures);
        self.display.iter_mut().for_each(Display::let_go_of_idle);
    }

    /// The game is out of sight for longer, or the memory is needed: nothing of it stays on the GPU.
    pub(crate) fn on_suspended(&mut self, event_loop: &dyn HostLoop) {
        self.leave_display(event_loop);
        self.resting = None;
    }

    /// None as well when the game failed as it heard of it, which ends the run.
    fn leave_display(&mut self, event_loop: &dyn HostLoop) -> Option<Display> {
        let told = self.put_away();
        let display = self.display.take();
        told.map_or_else(|error| { self.fail(error, event_loop); None }, |()| display)
    }

    /// The game and its sound stand still until the player is back.
    fn put_away(&mut self) -> R<()> {
        let told = self.error.is_some() || self.pace.is_paused();
        self.controls.hidden(sight(&self.game, &self.display));
        self.pace.pause();
        self.audio.pause();
        if told {
            return Ok(());
        }
        let (window, renderer) = self.display.as_mut().map(|display| (display.view(), &mut display.renderer)).unzip();
        self.game.put_away(&mut self.controls, window, renderer, &self.settings)
    }

    /// A minimized window puts a game away that hears of it. Any other plays on, and so does a measurement.
    pub(super) fn on_minimized(&mut self, minimized: bool) -> R<()> {
        if minimized && self.game.hears_of_leaving() && !tool_run(&self.settings) {
            return self.put_away();
        }
        if !minimized && self.pace.is_paused() && let Some(display) = &self.display {
            self.controls.shown(display.view());
            self.audio.resume();
            self.pace.resume();
        }
        Ok(())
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
        // A game that keeps its design shape holds the window to it.
        let shaped = self.game.display().filter(|display| display.aspect == unone_engine::AspectMode::Keep && !self.game.is_replay());
        if let (Some(shaped), Some(display)) = (shaped, &self.display) {
            display.keep_shape(shaped.aspect_ratio(), size);
        }
        let told = self.on_minimized(size.width == 0 || size.height == 0);
        if let Err(error) = told.and_then(|()| self.game.set_viewport(size.width, size.height)) {
            self.fail(error, event_loop);
            return;
        }
        if let Some(display) = &mut self.display {
            display.renderer.resize(size.width, size.height);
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
        self.on_resumed(event_loop);
    }
    fn suspended(&mut self, event_loop: &ActiveEventLoop) {
        self.on_rested(event_loop)
    }
    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        self.on_window_event(event_loop, id, event)
    }
    fn about_to_wait(&mut self, _: &ActiveEventLoop) {
        self.on_about_to_wait()
    }
}
