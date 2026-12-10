//! The preview window's events: input goes to the runtime, each redraw runs
//! the fixed steps that are due and draws, and between frames the developer
//! panel's requests are served and a changed script reloads.
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use unone_engine::{EngineRuntime, Vec2};
use winit::{
    application::ApplicationHandler,
    event::{ElementState, KeyEvent, MouseButton, WindowEvent},
    event_loop::ActiveEventLoop,
    keyboard::{KeyCode, PhysicalKey},
    window::{Window, WindowId},
};

use super::{
    clock::NativeClock,
    renderer::{Renderer, normalize_window_pointer},
    tools::NativeTools,
};

pub(super) struct PreviewApp {
    clock: NativeClock,
    last_redraw: Option<Instant>,
    tools: NativeTools,
    runtime: Option<EngineRuntime>,
    window: Option<Arc<Window>>,
    renderer: Option<Renderer>,
    watch: bool,
}

impl PreviewApp {
    pub(super) fn new(runtime: EngineRuntime, watch: bool, tools: NativeTools) -> Self {
        Self {
            tools,
            clock: Default::default(),
            last_redraw: None,
            runtime: Some(runtime),
            window: None,
            renderer: None,
            watch,
        }
    }

    /// The pointer in world units, and in percent of the window (y up).
    fn on_cursor_moved(&mut self, x: f64, y: f64) {
        let Some(runtime) = &mut self.runtime else {
            return;
        };
        let Some(renderer) = &self.renderer else {
            return;
        };
        let pointer = renderer.screen_to_world(x, y, &runtime.observe());
        runtime.set_pointer_position(pointer);
        let normalized = normalize_window_pointer(renderer.window_size, x, y);
        runtime.set_screen_pointer_position(Vec2 {
            x: (normalized.x * 100.0).clamp(0.0, 100.0),
            y: (normalized.y * 100.0).clamp(0.0, 100.0),
        });
    }

    /// A/D and the arrow keys hold Left and Right; Escape closes the window.
    fn on_key(&mut self, event_loop: &ActiveEventLoop, event: &KeyEvent) {
        let Some(runtime) = &mut self.runtime else {
            return;
        };
        let pressed = event.state == ElementState::Pressed;
        match event.physical_key {
            PhysicalKey::Code(KeyCode::ArrowLeft | KeyCode::KeyA) => runtime.set_input("Left", pressed),
            PhysicalKey::Code(KeyCode::ArrowRight | KeyCode::KeyD) => runtime.set_input("Right", pressed),
            PhysicalKey::Code(KeyCode::Escape) if pressed => event_loop.exit(),
            _ => {}
        }
    }

    /// Run the fixed steps due since the last redraw (none while paused),
    /// then draw the newest snapshot. A failed step or draw closes the window.
    fn on_redraw(&mut self, event_loop: &ActiveEventLoop) {
        let Some(runtime) = &mut self.runtime else {
            return;
        };
        let now = Instant::now();
        let elapsed = self
            .last_redraw
            .replace(now)
            .map_or(Duration::ZERO, |last| now.saturating_duration_since(last));
        let steps = self.clock.advance(elapsed, self.tools.state.paused);
        self.tools.state.dropped_steps = self.clock.dropped_steps;
        let mut snapshot = None;
        for _ in 0..steps {
            match self.tools.state.tick(runtime) {
                Ok(value) => snapshot = Some(value),
                Err(err) => {
                    eprintln!("unone preview: {}: {}", err.code, err.explanation);
                    event_loop.exit();
                    return;
                }
            }
        }
        let snapshot = snapshot.unwrap_or_else(|| runtime.observe());
        let render_started = Instant::now();
        if let Some(renderer) = &mut self.renderer
            && let Err(err) = renderer.render(&snapshot)
        {
            eprintln!("unone preview: render failed: {err}");
            event_loop.exit();
        }
        self.tools.state.render_ms = Some(render_started.elapsed().as_secs_f64() * 1000.0);
    }
}

impl ApplicationHandler for PreviewApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attributes = Window::default_attributes()
            .with_title("Unone native preview")
            .with_inner_size(winit::dpi::LogicalSize::new(960.0, 540.0));
        let window = Arc::new(
            event_loop
                .create_window(attributes)
                .expect("create preview window"),
        );
        let renderer = match pollster::block_on(Renderer::new(Arc::clone(&window))) {
            Ok(renderer) => renderer,
            Err(err) => {
                eprintln!("unone preview: renderer init failed: {err}");
                event_loop.exit();
                return;
            }
        };
        self.window = Some(window);
        self.renderer = Some(renderer);
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        let Some(window) = &self.window else { return };
        if window.id() != window_id {
            return;
        }
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                if let Some(renderer) = &mut self.renderer {
                    renderer.resize(size.width, size.height);
                }
            }
            WindowEvent::CursorMoved { position, .. } => self.on_cursor_moved(position.x, position.y),
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                if let Some(runtime) = &mut self.runtime {
                    runtime.set_pointer_down(state == ElementState::Pressed);
                }
            }
            WindowEvent::KeyboardInput { event, .. } => self.on_key(event_loop, &event),
            WindowEvent::RedrawRequested => self.on_redraw(event_loop),
            _ => {}
        }
    }

    fn about_to_wait(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(runtime) = &mut self.runtime {
            let renderer = &mut self.renderer;
            self.tools.drain(runtime, |snapshot, request| {
                renderer.as_mut()
                    .ok_or_else(|| "CAPTURE_UNAVAILABLE: native renderer is not ready".to_string())?
                    .capture(snapshot, request)
            });
        }
        if self.watch
            && let Some(runtime) = &mut self.runtime
        {
            match runtime.reload_if_changed() {
                Ok(true) => eprintln!("unone preview: script reloaded"),
                Ok(false) => {}
                Err(err) => eprintln!(
                    "unone preview: reload rejected [{}] {}\n{}",
                    err.code, err.summary, err.explanation
                ),
            }
        }
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }
}
