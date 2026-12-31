//! The game's rules on a thread of their own: its runtime and the save it keeps. The player asks and gets an answer, or
//! begins a tick and takes it over later, having drawn the one before meanwhile. A phone has a core free for that, and a
//! frame then takes as long as the longer of the two instead of both together.
//!
//! The runtime is made on that thread and never leaves it: its script VM and most of what it holds belong to one thread.
use std::{
    sync::mpsc::{Receiver, Sender, TryRecvError, channel, sync_channel},
    thread::JoinHandle,
    time::{Duration, Instant},
};

use unone_engine::{EngineRuntime, InputFrame, WorldSnapshot};

use crate::{R, beside::keep_up_with_the_display, save::SaveFile, thread_time::thread_time};

/// Scripts may need the stack a main thread has.
const STACK: usize = 8 << 20;

/// What stays on the rules' thread.
pub(crate) struct Kernel {
    pub(crate) runtime: EngineRuntime,
    pub(crate) save: SaveFile,
}

/// A tick that ran.
pub(crate) struct Ticked {
    pub(crate) snapshot: WorldSnapshot,
    pub(crate) took: Duration,
    /// What of that the processor worked for it.
    pub(crate) worked: Option<Duration>,
    /// What the scripts hold after it, garbage not yet collected included.
    pub(crate) heap: usize,
}

/// What a tick needs besides the game.
pub(crate) struct Turn {
    pub(crate) input: InputFrame,
    /// Whether what it publishes will be seen (`api.application.presenting()`).
    pub(crate) presenting: bool,
    /// Whether the save is written when the tick changed it.
    pub(crate) keeps_save: bool,
}

type Work = Box<dyn FnOnce(&mut Kernel) + Send>;

pub(crate) struct Rules {
    /// None once the thread is told to end.
    work: Option<Sender<Work>>,
    thread: Option<JoinHandle<()>>,
    /// The answer of a tick that was begun and not taken over.
    under_way: Option<Receiver<R<Ticked>>>,
}

impl Rules {
    /// Makes the game on its thread. What `make` tells besides comes back with it.
    pub(crate) fn start<T: Send + 'static>(make: impl FnOnce() -> R<(Kernel, T)> + Send + 'static) -> R<(Self, T)> {
        let (work, asked) = channel::<Work>();
        let (tell, told) = sync_channel(1);
        let thread = std::thread::Builder::new().name("unone-rules".into()).stack_size(STACK).spawn(move || {
            keep_up_with_the_display();
            match make() {
                Err(error) => drop(tell.send(Err(error))),
                Ok((mut kernel, told)) => {
                    let _ = tell.send(Ok(told));
                    serve(&asked, &mut kernel);
                }
            }
        }).map_err(|error| format!("NATIVE_RULES_THREAD_FAILED: {error}"))?;
        let rules = Self { work: Some(work), thread: Some(thread), under_way: None };
        let made = told.recv().unwrap_or_else(|_| lost())?;
        Ok((rules, made))
    }

    /// Asks the game something and waits for the answer. A tick under way ends first.
    pub(crate) fn ask<T: Send + 'static>(&self, question: impl FnOnce(&mut Kernel) -> T + Send + 'static) -> T {
        let (tell, told) = sync_channel(1);
        self.send(Box::new(move |kernel| drop(tell.send(question(kernel)))));
        told.recv().unwrap_or_else(|_| lost())
    }

    /// Begins a tick; `take` waits for it.
    pub(crate) fn begin(&mut self, turn: Turn) {
        debug_assert!(self.under_way.is_none(), "one tick at a time");
        let (tell, told) = sync_channel(1);
        self.send(Box::new(move |kernel| drop(tell.send(tick(kernel, &turn)))));
        self.under_way = Some(told);
    }

    pub(crate) fn is_ticking(&self) -> bool {
        self.under_way.is_some()
    }

    /// The tick under way, once it ran; None without one.
    pub(crate) fn take(&mut self) -> Option<R<Ticked>> {
        self.under_way.take().map(|told| told.recv().unwrap_or_else(|_| lost()))
    }

    fn send(&self, work: Work) {
        if self.work.as_ref().is_none_or(|to| to.send(work).is_err()) {
            lost();
        }
    }
}

impl Drop for Rules {
    /// Waits for the game to end: what it saved last is written then.
    fn drop(&mut self) {
        self.work = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Does what is asked, in order, until nobody can ask any more. While nothing is asked it collects the scripts' garbage,
/// so that a tick need not; what is asked meanwhile waits for one small part of that.
fn serve(asked: &Receiver<Work>, kernel: &mut Kernel) {
    loop {
        let next = match asked.try_recv() {
            Err(TryRecvError::Empty) if kernel.runtime.script_heap().collect_a_little() => continue,
            Err(TryRecvError::Empty) => asked.recv().ok(),
            now => now.ok(),
        };
        let Some(work) = next else { return };
        work(kernel);
    }
}

fn tick(kernel: &mut Kernel, turn: &Turn) -> R<Ticked> {
    let (begun, worked) = (Instant::now(), thread_time());
    unone_engine::set_host_presenting(turn.presenting);
    let snapshot = kernel.runtime.tick_with_input(&turn.input).map_err(|error| error.explanation)?;
    if turn.keeps_save {
        kernel.save.persist(&kernel.runtime)?;
    }
    Ok(Ticked { snapshot, took: begun.elapsed(), worked: thread_time().zip(worked).map(|(now, then)| now - then), heap: kernel.runtime.script_heap().bytes() })
}

/// The thread is gone, so it panicked, and said why.
fn lost() -> ! {
    panic!("NATIVE_RULES_THREAD_LOST: the game's thread ended")
}
