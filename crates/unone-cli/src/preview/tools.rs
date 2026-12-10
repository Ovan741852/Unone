//! Loopback companion panel for the actual native runtime. No second game VM.
//! A server thread takes the panel's requests (http) and queues them; the
//! event loop drains the queue between frames and runs each (requests).
use serde_json::{Value, json};
use std::{
    net::TcpListener,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use unone_engine::{EngineRuntime, WorldSnapshot};

mod http;
mod requests;
pub use requests::State;


pub struct Pending {
    request: Value,
    reply: mpsc::SyncSender<Value>,
    deadline: Instant,
}
pub struct NativeTools {
    pending: mpsc::Receiver<Pending>,
    running: Arc<AtomicBool>,
    pub state: State,
}
impl Drop for NativeTools {
    fn drop(&mut self) {
        self.running.store(false, Ordering::Relaxed);
    }
}
impl NativeTools {
    pub fn start(port: u16, proxy: winit::event_loop::EventLoopProxy<()>) -> anyhow::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", port))?;
        listener.set_nonblocking(true)?;
        let address = listener.local_addr()?;
        let origin = format!("http://{address}");
        eprintln!("Unone native tools: {origin}/ (the panel controls this native process)");
        let (tx, pending) = mpsc::sync_channel::<Pending>(16);
        let running = Arc::new(AtomicBool::new(true));
        let alive = Arc::clone(&running);
        std::thread::spawn(move || {
            while alive.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut socket, _)) => {
                        let _ = http::serve(&mut socket, &origin, &tx, &proxy);
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5))
                    }
                    Err(_) => break,
                }
            }
        });
        Ok(Self {
            pending,
            running,
            state: State::default(),
        })
    }
    pub fn drain(
        &mut self,
        runtime: &mut EngineRuntime,
        mut capture: impl FnMut(
            &WorldSnapshot,
            super::renderer::CaptureRequest,
        ) -> Result<Value, String>,
    ) {
        for _ in 0..16 {
            let Ok(pending) = self.pending.try_recv() else {
                break;
            };
            let result = if Instant::now() > pending.deadline {
                failure("REQUEST_EXPIRED", "Native request expired before execution")
            } else if pending.request["method"] == "screenshot" {
                match serde_json::from_value::<super::renderer::CaptureRequest>(
                    pending.request,
                )
                .map_err(|e| e.to_string())
                .and_then(|request| capture(&runtime.observe(), request))
                {
                    Ok(value) => json!({"ok":true,"value":value,"diagnostics":[],"effects":[]}),
                    Err(message) => failure("CAPTURE_FAILED", &message),
                }
            } else {
                self.state.request(runtime, pending.request)
            };
            let _ = pending.reply.send(result);
        }
    }
}
fn failure(code: &str, explanation: &str) -> Value {
    json!({"ok":false,"value":null,"diagnostics":[{"code":code,"explanation":explanation}],"effects":[]})
}
