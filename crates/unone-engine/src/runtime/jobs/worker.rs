//! Running one job: a fresh VM under a safe-point budget, inline or on
//! the native thread pool, and the host executor request.
use super::*;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ExecuteRequest {
    id: String,
    path: String,
    source: String,
    input: Vec<u8>,
}

pub(in crate::runtime) fn execute_host(request: serde_json::Value) -> Result<serde_json::Value, String> {
    let r: ExecuteRequest =
        serde_json::from_value(request).map_err(|e| format!("JOB_EXECUTE_INVALID: {e}"))?;
    if r.id.len() > 64
        || r.path.len() > 256
        || r.source.is_empty()
        || r.source.len() > MAX_SOURCE
        || r.input.len() > MAX_BYTES
    {
        return Err(err("JOB_EXECUTE_LIMIT"));
    }
    let reply = execute(Work {
        id: r.id,
        path: r.path,
        source: r.source.into(),
        input: r.input,
        cancelled: Arc::new(AtomicBool::new(false)),
    });
    Ok(match reply.output {
        Ok(output) => {
            serde_json::json!({"kind":"complete","id":reply.id,"output":output,"error":null,"run_ms":reply.run_ms,"profile":reply.profile})
        }
        Err(error) => {
            serde_json::json!({"kind":"complete","id":reply.id,"output":null,"error":error,"run_ms":reply.run_ms,"profile":reply.profile})
        }
    })
}

pub(super) struct Work {
    pub(super) id: String,
    pub(super) path: String,
    pub(super) source: Arc<str>,
    pub(super) input: Vec<u8>,
    pub(super) cancelled: Arc<AtomicBool>,
}

pub(super) struct Reply {
    pub(super) id: String,
    pub(super) output: Result<Vec<u8>, String>,
    pub(super) run_ms: f64,
    pub(super) profile: program_cache::Profile,
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) struct Pool {
    send: Option<std::sync::mpsc::SyncSender<(Work, std::sync::mpsc::Sender<Reply>)>>,
    threads: Vec<std::thread::JoinHandle<()>>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Pool {
    pub(super) fn new(workers: usize) -> Result<Self, String> {
        let (send, receive) =
            std::sync::mpsc::sync_channel::<(Work, std::sync::mpsc::Sender<Reply>)>(MAX_JOBS);
        let receive = Arc::new(std::sync::Mutex::new(receive));
        let mut pool = Self {
            send: Some(send),
            threads: Vec::new(),
        };
        for _ in 0..workers {
            let receive = Arc::clone(&receive);
            pool.threads.push(
                std::thread::Builder::new()
                    .name("unone-job".into())
                    .spawn(move || {
                        loop {
                            let next = receive.lock().expect("job receiver mutex").recv();
                            let Ok((work, reply)) = next else { break };
                            let id = work.id.clone();
                            let result =
                                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                    execute(work)
                                }));
                            // A native panic is an executor failure, never a substituted result.
                            let result = result.unwrap_or(Reply {
                                id,
                                output: Err(err("JOB_EXECUTOR_PANIC")),
                                run_ms: 0.,
                                profile: Default::default(),
                            });
                            let _ = reply.send(result);
                        }
                    })
                    .map_err(|e| format!("JOB_EXECUTOR_UNAVAILABLE: {e}"))?,
            );
        }
        Ok(pool)
    }

    /// Queues `work` for a worker thread; its reply goes to `reply`.
    pub(super) fn submit(&self, work: Work, reply: std::sync::mpsc::Sender<Reply>) -> Result<(), String> {
        self.send
            .as_ref()
            .unwrap()
            .send((work, reply))
            .map_err(|_| err("JOB_EXECUTOR_DISCONNECTED"))
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for Pool {
    fn drop(&mut self) {
        self.send.take();
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}

/// Runs one job and reports its output or failure with its timings.
pub(super) fn execute(work: Work) -> Reply {
    let started = Instant::now();
    let mut profile = program_cache::Profile::default();
    let result = run(&work, &mut profile);
    Reply {
        id: work.id.clone(),
        output: result.map_err(|e| failure_message(&work.id, &e)),
        run_ms: started.elapsed().as_secs_f64() * 1000.0,
        profile,
    }
}

/// Runs `work` in a fresh job VM under its safe-point budget, timing each
/// phase into `profile`.
fn run(work: &Work, profile: &mut program_cache::Profile) -> Result<Vec<u8>, String> {
    if work.cancelled.load(Ordering::Relaxed) {
        return Err(err("JOB_CANCELLED"));
    }
    let phase = Instant::now();
    let lua = crate::runtime::determinism::new_job_vm().map_err(|e| e.explanation)?;
    lua.set_memory_limit(VM_BYTES).map_err(|e| e.to_string())?;
    let counter = std::cell::Cell::new(0u64);
    let cancelled = Arc::clone(&work.cancelled);
    lua.set_interrupt(move |_| {
        counter.set(counter.get() + 1);
        if cancelled.load(Ordering::Relaxed) || counter.get() > SAFE_POINTS {
            return Err(mlua::Error::RuntimeError(
                "JOB_BUDGET_EXCEEDED_OR_CANCELLED".into(),
            ));
        }
        Ok(mlua::VmState::Continue)
    });
    profile.vm_ms = phase.elapsed().as_secs_f64() * 1000.;
    let phase = Instant::now();
    let (code, hit, bytes) =
        program_cache::get(&work.source).map_err(|e| format!("{}: {e}", work.path))?;
    profile.compile_ms = phase.elapsed().as_secs_f64() * 1000.;
    profile.cache_hit = hit;
    profile.cache_bytes = bytes;
    let phase = Instant::now();
    let function: Function = lua
        .load(code.as_ref())
        .set_mode(mlua::ChunkMode::Binary)
        .set_name(&work.path)
        .eval()
        .map_err(|e| e.to_string())?;
    profile.load_ms = phase.elapsed().as_secs_f64() * 1000.;
    let phase = Instant::now();
    let input = lua.create_buffer(&work.input).map_err(|e| e.to_string())?;
    let output: Buffer = function.call(input).map_err(|e| e.to_string())?;
    if output.len() > MAX_BYTES {
        return Err(err("JOB_OUTPUT_TOO_LARGE"));
    }
    let output = output.to_vec();
    profile.call_copy_ms = phase.elapsed().as_secs_f64() * 1000.;
    Ok(output)
}

/// A job failure as reported: its id and at most 2048 characters of the
/// error, within 4096 bytes.
fn failure_message(id: &str, error: &str) -> String {
    let mut message = format!(
        "JOB_EXECUTION_FAILED [{}]: {}",
        id,
        error.chars().take(2048).collect::<String>()
    );
    while message.len() > 4096 {
        message.pop();
    }
    message
}
