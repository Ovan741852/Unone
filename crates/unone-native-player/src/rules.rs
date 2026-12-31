//! The game's rules on a thread of their own: its runtime and the save it keeps. The player asks and gets an answer, or
//! begins a tick and takes it over later, having drawn the one before meanwhile. A phone has a core free for that, and a
//! frame then takes as long as the longer of the two instead of both together.
//!
//! The runtime is made on that thread and never leaves it: its script VM and most of what it holds belong to one thread.
use std::{
    sync::mpsc::{Receiver, Sender, channel, sync_channel},
    thread::JoinHandle,
    time::{Duration, Instant},
};

use unone_engine::{EngineRuntime, InputFrame, WorldSnapshot};

use crate::{R, save::SaveFile};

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
                    while let Ok(work) = asked.recv() {
                        work(&mut kernel);
                    }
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

fn tick(kernel: &mut Kernel, turn: &Turn) -> R<Ticked> {
    let begun = Instant::now();
    unone_engine::set_host_presenting(turn.presenting);
    let snapshot = kernel.runtime.tick_with_input(&turn.input).map_err(|error| error.explanation)?;
    if turn.keeps_save {
        kernel.save.persist(&kernel.runtime)?;
    }
    Ok(Ticked { snapshot, took: begun.elapsed() })
}

/// The thread is gone, so it panicked, and said why.
fn lost() -> ! {
    panic!("NATIVE_RULES_THREAD_LOST: the game's thread ended")
}

/// Apple's systems give a thread nobody vouched for a slow core. The display waits for this one.
fn keep_up_with_the_display() {
    #[cfg(target_vendor = "apple")]
    unsafe {
        unsafe extern "C" {
            fn pthread_set_qos_class_self_np(class: u32, relative_priority: i32) -> i32;
        }
        const USER_INTERACTIVE: u32 = 0x21;
        pthread_set_qos_class_self_np(USER_INTERACTIVE, 0);
    }
}
