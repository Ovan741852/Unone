//! The player's reactions to its host, shared by winit's event loop and
//! embed.rs: window lifecycle, input and the frame loop.
use std::{ops::ControlFlow, time::{Duration, Instant}};

#[cfg(target_os = "windows")]
use winit::platform::windows::WindowAttributesExtWindows;
use winit::{
    application::ApplicationHandler,
    event::{ElementState, WindowEvent},
    event_loop::ActiveEventLoop,
    window::{Window, WindowId},
};

use crate::{App, R, application, host::HostLoop, keep_awake, keyboard::key_action, physical::Source, render, replay, report::emit_ready};

impl App {
    pub(crate) fn on_resumed(&mut self, event_loop: &dyn HostLoop) {
        keep_awake();
        if self.window.is_some() {
            self.paused = false;
            self.last = None;
            return;
        }
        let result = (|| -> R<_> {
            let mut attributes = Window::default_attributes().with_title("Unone Native Player");
            // A phone's window is its whole screen: on iOS a requested size shrinks it to a corner.
            if !cfg!(target_os = "ios") {
                attributes = attributes.with_inner_size(winit::dpi::PhysicalSize::new(
                    self.settings.width.unwrap_or(1280), self.settings.height.unwrap_or(720)));
            }
            // The native player has no file-import contract. Keep Windows OLE
            // drag/drop registration disabled; this does not affect rendering.
            #[cfg(target_os = "windows")]
            {
                attributes = attributes.with_drag_and_drop(false);
                if self.input_replay.is_some() {
                    attributes = attributes.with_active(false);
                }
            }
            let window = event_loop.create_window(attributes)?;
            let renderer =
                pollster::block_on(render::Renderer::new(window.clone(), &self.package, self.gpu_memory))?;
            Ok((window, renderer))
        })();
        match result.and_then(|(window, renderer)| self.adopt(window, renderer)) {
            // Back from a suspend (the window was dropped): play on from now, without
            // catching up the time spent in the background. Leaving paused set froze
            // the game after the app returned to the foreground.
            Ok(()) => {
                self.paused = false;
                self.last = None;
            }
            Err(e) => self.fail(e, event_loop),
        }
    }
    pub(crate) fn on_suspended(&mut self) {
        self.reset_input();
        if let Some(physical) = self.physical() {
            physical.focus(false);
            physical.reset("hidden");
        }
        self.renderer = None;
        self.window = None;
        self.last = None;
        self.tick_backlog = 0;
        self.paused = true;
        self.audio.pause();
    }
    pub(crate) fn on_window_event(&mut self, event_loop: &dyn HostLoop, id: WindowId, event: WindowEvent) {
        if self.window.as_ref().is_none_or(|w| w.id() != id) {
            return;
        }
        if self.stopped.is_some() {
            self.on_stopped_event(event_loop, event);
            return;
        }
        match event {
            WindowEvent::CloseRequested => {
                self.finish();
                event_loop.exit();
            }
            WindowEvent::Resized(s) => self.on_resized(event_loop, s),
            WindowEvent::KeyboardInput { event, .. } if self.input_replay.is_none() => self.on_key(event_loop, event),
            WindowEvent::CursorMoved { position, .. } if self.input_replay.is_none() => self.on_cursor_moved(position),
            WindowEvent::MouseInput {
                state,
                button: winit::event::MouseButton::Left,
                ..
            } if self.input_replay.is_none() => self.on_primary_button(state),
            WindowEvent::MouseInput {
                state,
                button: winit::event::MouseButton::Right,
                ..
            } if self.input_replay.is_none() => {
                // Do not send secondary clicks through the primary UI router.
                self.mouse_right_input.event(state == ElementState::Pressed, self.cursor);
                self.note_mouse_button(winit::event::MouseButton::Right, state);
            }
            WindowEvent::MouseInput {state,button:winit::event::MouseButton::Middle,..} if self.input_replay.is_none()=>{
                self.mouse_middle_input.event(state==ElementState::Pressed,self.cursor);
                self.note_mouse_button(winit::event::MouseButton::Middle, state);
            }
            WindowEvent::MouseInput { state, button, .. } if self.input_replay.is_none() => self.note_mouse_button(button, state),
            WindowEvent::MouseWheel { delta, .. } => if let Some(physical) = self.physical() { physical.wheel(delta) },
            WindowEvent::ModifiersChanged(now) => if let Some(physical) = self.physical() { physical.set_modifiers(now.state()) },
            WindowEvent::Touch(touch) if self.input_replay.is_none() => self.on_touch(touch),
            WindowEvent::Focused(focused) => {
                if !focused { self.reset_input(); }
                if let Some(physical) = self.physical() {
                    physical.focus(focused);
                    if !focused { physical.reset("blur"); }
                }
            }
            WindowEvent::RedrawRequested => self.on_redraw(event_loop),
            _ => {}
        }
    }
    /// After a failure, interactive play only keeps its error on screen.
    fn on_stopped_event(&mut self, event_loop: &dyn HostLoop, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                if let Some(renderer) = &mut self.renderer { renderer.resize(size.width, size.height); }
                self.draw_stopped();
            }
            WindowEvent::RedrawRequested => self.draw_stopped(),
            _ => {}
        }
    }
    fn on_resized(&mut self, event_loop: &dyn HostLoop, s: winit::dpi::PhysicalSize<u32>) {
        // A game that keeps its design shape holds the window to it, following
        // the side the user dragged (a height-only drag sets the width); the
        // corrected size arrives as another Resized.
        if let Some(display) = self.runtime.display().filter(|display| display.aspect == unone_engine::AspectMode::Keep)
            && s.width > 0 && s.height > 0 && self.input_replay.is_none()
        {
            let aspect = display.aspect_ratio();
            let [was_width, was_height] = self.renderer.as_ref().map_or([s.width, s.height], |r| r.resolution());
            let (width, height) = if s.width.abs_diff(was_width) >= s.height.abs_diff(was_height) {
                (s.width, (f64::from(s.width) / aspect).round().max(1.0) as u32)
            } else {
                ((f64::from(s.height) * aspect).round().max(1.0) as u32, s.height)
            };
            if (width.abs_diff(s.width) > 1 || height.abs_diff(s.height) > 1) && let Some(window) = &self.window {
                let _ = window.request_inner_size(winit::dpi::PhysicalSize::new(width, height));
            }
        }
        if let Err(e) = replay::update_runtime_viewport(&mut self.runtime,self.input_replay.is_some(),s.width,s.height) {
            self.fail(e, event_loop);
            return;
        }
        if let Some(r) = &mut self.renderer {
            r.resize(s.width, s.height);
        }
    }
    fn on_key(&mut self, event_loop: &dyn HostLoop, event: winit::event::KeyEvent) {
        let pressed = event.state == ElementState::Pressed;
        if application::escape_quits(&self.snapshot.application, event.physical_key, pressed) {
            self.finish();
            event_loop.exit();
            return;
        }
        if let Some(physical) = self.physical() { physical.key(&event); }
        let action = key_action(event.physical_key);
        if let Some(a) = action {
            // Always accept a release, including an Escape held while
            // the game switches back to the legacy quit policy.
            if a != "Escape" || self.snapshot.application.escape_behavior == unone_engine::EscapeBehavior::Action || !pressed {
                self.keyboard_input.event(a, pressed);
            }
        }
    }
    /// A mouse button the UI did not take, for the ordered rows.
    fn note_mouse_button(&mut self, button: winit::event::MouseButton, state: ElementState) {
        if let Some(physical) = self.physical() { physical.mouse_button(button, state.is_pressed(), false); }
    }
    fn on_cursor_moved(&mut self, position: winit::dpi::PhysicalPosition<f64>) {
        if let Some(physical) = self.physical() { physical.mouse_moved([position.x, position.y]); }
        let size = self.window.as_ref().unwrap().inner_size();
        self.cursor = [
            position.x / size.width.max(1) as f64 * 100.,
            100. - position.y / size.height.max(1) as f64 * 100.,
        ];
        if (!self.ui_input.move_pointer(0, self.cursor[0], self.cursor[1]) || self.ui_input.shares(0))
            && self.world_pointer_owner.is_none_or(|id| id == 0) {
            self.world_pointer(
                self.cursor[0],
                self.cursor[1],
                self.world_pointer_owner == Some(0),
                false,
            );
        }
    }
    /// The left mouse button: the UI's when it hits a control, else the world pointer's.
    fn on_primary_button(&mut self, state: ElementState) {
        if state == ElementState::Pressed {
            let captured = self.ui_input.down(
                self.snapshot.ui.as_deref(),
                0,
                self.cursor[0],
                self.cursor[1],
            );
            if let Some(physical) = self.physical() { physical.mouse_button(winit::event::MouseButton::Left, true, captured); }
            if (!captured || self.ui_input.shares(0)) && self.world_pointer_owner.is_none()
            {
                self.world_pointer_owner = Some(0);
                self.world_pointer(self.cursor[0], self.cursor[1], true, true);
            }
        } else {
            self.note_mouse_button(winit::event::MouseButton::Left, state);
            let shared = self.ui_input.shares(0);
            let captured = self.ui_input.up_at(0, self.cursor[0], self.cursor[1]);
            if (!captured || shared) && self.world_pointer_owner == Some(0) {
                self.world_pointer_owner = None;
                self.world_pointer(self.cursor[0], self.cursor[1], false, true);
            }
        }
    }
    fn on_touch(&mut self, touch: winit::event::Touch) {
        let size = self.window.as_ref().unwrap().inner_size();
        let x = touch.location.x / size.width.max(1) as f64 * 100.;
        let y = 100. - touch.location.y / size.height.max(1) as f64 * 100.;
        let id = touch.id.wrapping_add(1);
        let (finger, at) = (Source::Touch(touch.id), [touch.location.x, touch.location.y]);
        match touch.phase {
            winit::event::TouchPhase::Started => {
                let captured = self.ui_input.down(self.snapshot.ui.as_deref(), id, x, y);
                if let Some(physical) = self.physical() { physical.down(finger, (0, 1), at, captured); }
                if (!captured || self.ui_input.shares(id))
                    && self.world_pointer_owner.is_none()
                {
                    self.world_pointer_owner = Some(id);
                    self.world_pointer(x, y, true, true);
                }
            }
            winit::event::TouchPhase::Ended | winit::event::TouchPhase::Cancelled => {
                if let Some(physical) = self.physical() {
                    if touch.phase == winit::event::TouchPhase::Cancelled { physical.cancel(finger) } else { physical.up(finger, (0, 1), at) }
                }
                let shared = self.ui_input.shares(id);
                let captured = if touch.phase == winit::event::TouchPhase::Cancelled {
                    self.ui_input.cancel(id)
                } else { self.ui_input.up_at(id, x, y) };
                if (!captured || shared) && self.world_pointer_owner == Some(id) {
                    self.world_pointer_owner = None;
                    self.world_pointer(x, y, false, true);
                }
            }
            winit::event::TouchPhase::Moved => {
                if let Some(physical) = self.physical() { physical.moved(finger, at); }
                if (!self.ui_input.move_pointer(id, x, y) || self.ui_input.shares(id)) && self.world_pointer_owner == Some(id) {
                    self.world_pointer(x, y, true, false);
                }
            }
        }
    }
    fn on_redraw(&mut self, event_loop: &dyn HostLoop) {
        if self.paused {
            return;
        }
        // The UIKit safe rectangle can change while the drawable keeps the same size.
        #[cfg(target_os = "ios")]
        if self.input_replay.is_none()
            && let Some(safe) = self.window.as_ref().and_then(|window| window.system_safe_area())
            && self.settings.host_safe_area != Some(safe)
        {
            let [left, top, right, bottom] = safe;
            if let Err(e) = self.runtime.set_viewport_safe_area(left, top, right, bottom) {
                self.fail(e.explanation, event_loop);
                return;
            }
            self.settings.host_safe_area = Some(safe);
        }
        let now = Instant::now();
        let elapsed = self.last.replace(now).map_or(Duration::ZERO, |v| now - v);
        let steps = self.due_steps(elapsed);
        let measuring = self.drawn >= self.settings.warmup;
        if measuring {
            self.measured_initial_frame
                .get_or_insert(self.snapshot.frame);
        }
        let ticking = Instant::now();
        if let Err(error) = self.run_ticks(steps, measuring) {
            self.fail(error, event_loop);
            return;
        }
        let ticked = Instant::now();
        self.audio.sync(&self.snapshot);
        let sounded = Instant::now();
        self.note_unsupported_presentation();
        if let Err(error)=self.sync_sprite_resources() {
            self.fail(error,event_loop);return;
        }
        let loaded = Instant::now();
        if self.present(event_loop, elapsed, measuring).is_break() {
            return;
        }
        self.note_slow_frame(steps, [ticking, ticked, sounded, loaded]);
        if (self.settings.frames > 0
            && self.drawn >= self.settings.frames + self.settings.warmup)
            || (self.settings.measure_seconds > 0.
                && self.measured_ms >= self.settings.measure_seconds * 1000.)
        {
            self.finish();
            event_loop.exit();
            // winit cannot leave the iOS event loop: a finished measurement or
            // capture run would keep drawing and report again on every frame.
            #[cfg(target_os = "ios")]
            std::process::exit(0);
        }
    }
    /// With UNONE_SLOW_FRAME_MS set, say where a frame that worked longer spent its time.
    /// Waiting for the display (acquire) is not work.
    fn note_slow_frame(&self, steps: usize, [ticking, ticked, sounded, loaded]: [Instant; 4]) {
        static LIMIT: std::sync::LazyLock<Option<f64>> =
            std::sync::LazyLock::new(|| std::env::var("UNONE_SLOW_FRAME_MS").ok()?.parse().ok());
        let ms = |from: Instant, to: Instant| (to - from).as_secs_f64() * 1000.;
        let Some(limit) = *LIMIT else { return };
        let now = Instant::now();
        let phases: Vec<_> = self.renderer.iter().flat_map(|renderer| renderer.cpu_phases()).collect();
        let waited: f64 = phases.iter().filter(|(name, _)| *name == "acquire").map(|(_, ms)| ms).sum();
        let work = ms(ticking, now) - waited;
        if work < limit {
            return;
        }
        let phases: Vec<String> = phases.iter()
            .filter(|(_, ms)| *ms >= 0.5).map(|(name, ms)| format!("{name}={ms:.1}")).collect();
        println!("UNONE_SLOW_FRAME frame={} work={work:.1} ticks={steps} tick={:.1} audio={:.1} textures={:.1} draw={:.1} [{}]",
            self.snapshot.frame, ms(ticking, ticked), ms(ticked, sounded), ms(sounded, loaded), ms(loaded, now), phases.join(" "));
    }
    /// Ticks due for `elapsed` at 60 Hz: one per frame with --fixed-tick,
    /// otherwise at most five (the rest count as dropped); none while frozen,
    /// quitting or retrying a replay frame.
    fn due_steps(&mut self, elapsed: Duration) -> usize {
        self.tick_backlog += elapsed.as_nanos() * 60;
        let due = self.tick_backlog / 1_000_000_000;
        self.tick_backlog %= 1_000_000_000;
        if self.settings.freeze_simulation || self.snapshot.application.quit_requested {
            0
        } else if self.input_replay.is_some() && self.replay_pending_presentation {
            // Retry a lost/timeout surface without consuming another input.
            0
        } else if self.settings.fixed_tick {
            1
        } else {
            self.dropped += due.saturating_sub(5) as u64;
            due.min(5) as usize
        }
    }
    /// Advance `steps` ticks, stopping early once the game asks to quit.
    fn run_ticks(&mut self, steps: usize, measuring: bool) -> R<()> {
        for step in 0..steps {
            let t = Instant::now();
            // Only the last tick of a frame is seen: the game may leave out the drawing of those before it.
            unone_engine::set_host_presenting(step + 1 == steps);
            let advanced = self.advance_tick();
            unone_engine::set_host_presenting(true);
            advanced?;
            self.replay_pending_presentation = self.input_replay.is_some();
            if measuring {
                self.samples.tick_ms.push(t.elapsed().as_secs_f64() * 1000.);
            }
            if self.snapshot.application.quit_requested { break; }
        }
        Ok(())
    }
    /// Warn once about each presentation this host does not render.
    fn note_unsupported_presentation(&mut self) {
        for effect in &self.snapshot.effects {
            self.presentation_warnings.insert(format!(
                "NATIVE_PRESENTATION_UNSUPPORTED: Effekseer effect '{}' is not rendered by this host",
                effect.asset
            ));
        }
        for entity in self.snapshot.entities.values() {
            if let Some(animation) = &entity.animation {
                self.presentation_warnings.insert(format!(
                    "NATIVE_PRESENTATION_UNSUPPORTED: Spine animation '{}' on '{}' is not rendered by this host",
                    animation.animation, entity.id
                ));
            }
        }
    }
    /// Save this frame to --capture-dir: the one --capture-frame names, or one every 0.1 s of wall time.
    fn capture_frame(&mut self) -> R<()> {
        let Some(dir) = &self.settings.capture_dir else {
            return Ok(());
        };
        let now = Instant::now();
        let start = *self.capture_start.get_or_insert(now);
        let time = now.duration_since(start).as_secs_f64();
        let only = self.settings.capture_frame;
        if if only > 0 { self.drawn != only } else { self.captures.last().is_some_and(|(_, t)| time - *t < 0.1) } {
            return Ok(());
        }
        if self.captures.is_empty() {
            std::fs::create_dir(dir).map_err(|e| format!("CAPTURE_DIRECTORY: {e}"))?;
        }
        let name = format!("frame-{:06}.png", self.captures.len());
        self.renderer
            .as_mut()
            .ok_or("CAPTURE_REQUIRES_RENDERER")?
            .capture(&dir.join(&name))?;
        self.captures.push((name, time));
        Ok(())
    }
    /// Draw the frame. Break when the run stopped (failed or finished).
    fn present(&mut self, event_loop: &dyn HostLoop, elapsed: Duration, measuring: bool) -> ControlFlow<()> {
        let start = Instant::now();
        let rendered = self.renderer.as_mut().unwrap().render(&self.snapshot, &self.package);
        match rendered {
            Ok(true) => self.presented(event_loop, elapsed, start, measuring),
            Ok(false) => ControlFlow::Continue(()),
            Err(e) => {
                self.fail(e, event_loop);
                ControlFlow::Break(())
            }
        }
    }
    /// Count a frame that reached the screen: readiness, capture, samples and
    /// a quit the game asked for.
    fn presented(&mut self, event_loop: &dyn HostLoop, elapsed: Duration, start: Instant, measuring: bool) -> ControlFlow<()> {
        self.replay_pending_presentation = false;
        if !self.ready_emitted {
            emit_ready(&self.package.digest, self.renderer.as_ref().unwrap());
            self.ready_emitted = true;
        }
        self.drawn += 1;
        if let Err(e) = self.capture_frame() {
            self.fail(e, event_loop);
            return ControlFlow::Break(());
        }
        if measuring {
            for (name, ms) in self.renderer.as_ref().unwrap().cpu_phases() {
                self.samples
                    .renderer_phases
                    .entry(name)
                    .or_default()
                    .push(ms);
            }
            for frame in self.renderer.as_mut().unwrap().gpu_times() {
                for (pass, ms) in frame {
                    self.samples.gpu_passes.entry(pass).or_default().push(ms);
                }
            }
            self.measured_ms += elapsed.as_secs_f64() * 1000.;
            self.samples.interval_ms.push(elapsed.as_secs_f64() * 1000.);
            self.samples
                .render_submit_ms
                .push(start.elapsed().as_secs_f64() * 1000.);
        }
        if application::finish_requested(&self.snapshot.application, true, self.settings.headless) {
            self.quit_request_presented = true;
            self.finish();
            event_loop.exit();
            return ControlFlow::Break(());
        }
        ControlFlow::Continue(())
    }
    pub(crate) fn on_about_to_wait(&mut self) {
        if !self.paused && self.stopped.is_none() {
            if let Some(w) = &self.window {
                w.request_redraw();
            }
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
