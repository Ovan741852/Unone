//! A measurement run with no window (`--offscreen`, macOS): the frames go to a Metal layer nobody shows. A Mac that is
//! locked, or reached over ssh, gives a window no frames, and its GPU is of the family the iPhone's is.
use std::{cell::Cell, ptr::NonNull, sync::Arc, time::{Duration, Instant}};

use objc2::{class, msg_send, runtime::AnyObject};
use winit::{
    dpi::PhysicalSize,
    event::WindowEvent,
    raw_window_handle::{AppKitDisplayHandle, AppKitWindowHandle, DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle, WindowHandle},
    window::{WindowAttributes, WindowId},
};

use crate::{App, R, frame_log::gpu_bytes, host::{HostLoop, PlayerWindow, SharedWindow}};

struct Unseen {
    view: NonNull<AnyObject>,
    size: PhysicalSize<u32>,
    scale: f64,
}
// The view stays on the thread that runs the player; wgpu only needs the handle to be Send + Sync.
unsafe impl Send for Unseen {}
unsafe impl Sync for Unseen {}

impl HasWindowHandle for Unseen {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        Ok(unsafe { WindowHandle::borrow_raw(RawWindowHandle::AppKit(AppKitWindowHandle::new(self.view.cast()))) })
    }
}
impl HasDisplayHandle for Unseen {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        Ok(unsafe { DisplayHandle::borrow_raw(RawDisplayHandle::AppKit(AppKitDisplayHandle::new())) })
    }
}
impl PlayerWindow for Unseen {
    fn id(&self) -> WindowId {
        WindowId::dummy()
    }
    fn inner_size(&self) -> PhysicalSize<u32> {
        self.size
    }
    fn scale_factor(&self) -> f64 {
        self.scale
    }
    fn request_redraw(&self) {}
    fn set_visible(&self, _: bool) {}
    fn set_pointer_visible(&self, _: bool) {}
    fn request_inner_size(&self, _: PhysicalSize<u32>) {}
}

struct Frames {
    window: SharedWindow,
    exited: Cell<bool>,
}
impl HostLoop for Frames {
    fn exit(&self) {
        self.exited.set(true);
    }
    fn create_window(&self, _: WindowAttributes) -> R<SharedWindow> {
        Ok(self.window.clone())
    }
}

/// Draws the run's frames, one after another, until it ends.
pub(crate) fn run(app: &mut App) -> R<()> {
    let settings = app.settings();
    let [width, height] = settings.window_size();
    let size = PhysicalSize::new(width, height);
    let view: *mut AnyObject = unsafe { msg_send![class!(NSView), new] };
    let view = NonNull::new(view).ok_or("OFFSCREEN_VIEW_UNAVAILABLE")?;
    let window = Arc::new(Unseen { view, size, scale: settings.pixel_ratio.unwrap_or(1.) });
    let mut away = settings.away;
    let frames = Frames { window, exited: Cell::new(false) };
    app.on_resumed(&frames);
    while !frames.exited.get() {
        if away.is_some_and(|after| app.drawn() >= after) {
            away = None;
            go_away(app, &frames);
        }
        draw(app, &frames);
    }
    app.error().map_or(Ok(()), |error| Err(error.to_owned()))
}

fn draw(app: &mut App, frames: &Frames) {
    objc2::rc::autoreleasepool(|_| app.on_window_event(frames, WindowId::dummy(), WindowEvent::RedrawRequested));
    app.on_about_to_wait();
}

/// `--away`: to the background and back, and what that costs. With UNONE_AWAY=offer the system may take the pictures, with
/// UNONE_AWAY=suspend nothing stays on the GPU. With UNONE_AWAY=short it goes on being played, and the system is short of memory. It stays away for UNONE_AWAY_SECONDS, for a look at its memory from outside.
fn go_away(app: &mut App, frames: &Frames) {
    let held = || gpu_bytes().unwrap_or_default() >> 20;
    let (after, before) = (app.drawn(), held());
    let way = std::env::var("UNONE_AWAY");
    objc2::rc::autoreleasepool(|_| match way.as_deref() {
        Ok("short") => app.offer_pictures(),
        Ok("suspend") => app.on_suspended(frames),
        Ok("offer") => {
            app.on_rested(frames);
            app.offer_pictures();
        }
        _ => app.on_rested(frames),
    });
    if let Some(seconds) = std::env::var("UNONE_AWAY_SECONDS").ok().and_then(|text| text.parse().ok()) {
        println!("UNONE_AWAY for {seconds} seconds");
        std::thread::sleep(Duration::from_secs(seconds));
    }
    let (mut away, begun) = (held(), Instant::now());
    let kept = way.as_deref() == Ok("short") || app.on_resumed(frames);
    draw(app, frames);
    if way.as_deref() == Ok("short") { away = held(); }
    println!("UNONE_AWAY after={after} gpu_mib={before} away_mib={away} kept={kept} first_frame_ms={:.1}", begun.elapsed().as_secs_f64() * 1000.);
}
