//! Work no frame waits for: done on threads of its own, by name, and fetched by a later frame. Pictures are decoded so
//! while a game runs (render::textures, ui::pictures).
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex, OnceLock, PoisonError, atomic::{AtomicUsize, Ordering}, mpsc::{Receiver, Sender, channel}},
    time::{Duration, Instant},
};

use crate::R;

/// A phone has two fast cores, and the game needs one.
const WORKERS: usize = 2;
/// Handed to the threads at once; the results of so many wait as pixels.
const QUEUE: usize = 4;
/// The same where the results are small.
const LONG_QUEUE: usize = 16;
/// Results nobody came for beyond this many are dropped.
const UNCLAIMED: usize = 16;

pub(crate) type Job<T> = Box<dyn FnOnce() -> T + Send>;

pub(crate) struct Beside<T> {
    /// None when no thread could start.
    jobs: Option<Sender<(String, Job<T>)>>,
    /// Locked by nobody: it lets several threads read what holds this.
    results: Mutex<Receiver<(String, T)>>,
    pending: BTreeSet<String>,
    done: BTreeMap<String, T>,
    queue: usize,
}

impl<T: Send + 'static> Beside<T> {
    pub(crate) fn new(name: &str) -> Self {
        let (jobs, work) = channel::<(String, Job<T>)>();
        let (send, results) = channel();
        let work = Arc::new(Mutex::new(work));
        // They end with the owner, when `jobs` is dropped.
        let started = (0..WORKERS).filter(|_| {
            let (work, send) = (work.clone(), send.clone());
            let next = move || work.lock().unwrap_or_else(PoisonError::into_inner).recv();
            let run = move || {
                while let Ok((id, job)) = next() {
                    if send.send((id, job())).is_err() {
                        return;
                    }
                }
            };
            std::thread::Builder::new().name(name.into()).spawn(run).is_ok()
        });
        let jobs = (started.count() > 0).then_some(jobs);
        Self { jobs, results: Mutex::new(results), pending: BTreeSet::new(), done: BTreeMap::new(), queue: QUEUE }
    }

    /// For work that comes in dozens and leaves little behind.
    pub(crate) fn many(name: &str) -> Self {
        Self { queue: LONG_QUEUE, ..Self::new(name) }
    }

    pub(crate) fn available(&self) -> bool {
        self.jobs.is_some()
    }

    /// The result of the work `id` once it is there; until then it is begun when there is room.
    pub(crate) fn take(&mut self, id: &str, job: impl FnOnce() -> R<Job<T>>) -> R<Option<T>> {
        while let Ok((id, result)) = self.results.get_mut().unwrap_or_else(PoisonError::into_inner).try_recv() {
            self.pending.remove(&id);
            if self.done.len() >= UNCLAIMED {
                self.done.clear();
            }
            self.done.insert(id, result);
        }
        if let Some(result) = self.done.remove(id) {
            return Ok(Some(result));
        }
        if self.pending.contains(id) || self.pending.len() >= self.queue {
            return Ok(None);
        }
        let job = job()?;
        match &self.jobs {
            Some(jobs) if jobs.send((id.to_owned(), job)).is_ok() => {
                self.pending.insert(id.to_owned());
            }
            _ => self.jobs = None,
        }
        Ok(None)
    }
}

/// The time a frame gives to work that could also wait for the next one.
#[derive(Default)]
pub(crate) struct Allowance {
    spent: Duration,
    endless: bool,
}

impl Allowance {
    const FRAME: Duration = Duration::from_millis(3);

    /// For work that this frame has to finish.
    pub(crate) fn endless() -> Self {
        Self { endless: true, ..Self::default() }
    }

    pub(crate) fn is_endless(&self) -> bool {
        self.endless
    }

    /// A new frame begins.
    pub(crate) fn renew(&mut self) {
        self.spent = Duration::ZERO;
    }

    pub(crate) fn is_spent(&self) -> bool {
        !self.endless && self.spent >= Self::FRAME
    }

    /// When work begun now has to stop.
    fn end(&self) -> Option<Instant> {
        (!self.endless).then(|| Instant::now() + Self::FRAME.saturating_sub(self.spent))
    }

    /// The work on each item, spread over the processor's cores, as far as the allowance reaches: None for an item that
    /// is left to a later frame.
    pub(crate) fn share<T: Sync, O: Send + Sync>(&mut self, items: &[T], one: impl Fn(&T) -> O + Sync) -> Vec<Option<O>> {
        let end = self.end();
        self.spend(|| share_while(items, || end.is_none_or(|end| Instant::now() < end), one))
    }

    pub(crate) fn spend<T>(&mut self, work: impl FnOnce() -> T) -> T {
        let begun = Instant::now();
        let done = work();
        self.spent += begun.elapsed();
        done
    }
}

/// Apple's systems give a thread nobody vouched for a slow core. The display waits for this one.
pub(crate) fn keep_up_with_the_display() {
    #[cfg(target_vendor = "apple")]
    unsafe {
        unsafe extern "C" {
            fn pthread_set_qos_class_self_np(class: u32, relative_priority: i32) -> i32;
        }
        const USER_INTERACTIVE: u32 = 0x21;
        pthread_set_qos_class_self_np(USER_INTERACTIVE, 0);
    }
}

/// The work on each item, spread over the processor's cores; results in item order.
pub(crate) fn share<T: Sync, O: Send + Sync>(items: &[T], one: impl Fn(&T) -> O + Sync) -> Vec<O> {
    share_while(items, || true, one).into_iter().map(|done| done.expect("every item was taken")).collect()
}

fn share_while<T: Sync, O: Send + Sync>(items: &[T], goes_on: impl Fn() -> bool + Sync, one: impl Fn(&T) -> O + Sync) -> Vec<Option<O>> {
    let next = AtomicUsize::new(0);
    let done: Vec<OnceLock<O>> = items.iter().map(|_| OnceLock::new()).collect();
    let work = || while goes_on() && let at = next.fetch_add(1, Ordering::Relaxed) && let Some(item) = items.get(at) {
        let _ = done[at].set(one(item));
    };
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get()).min(items.len());
    std::thread::scope(|scope| {
        for _ in 1..workers {
            scope.spawn(|| {
                keep_up_with_the_display();
                work();
            });
        }
        work();
    });
    done.into_iter().map(OnceLock::into_inner).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_is_fetched_later_and_only_so_much_waits() {
        let mut beside = Beside::new("test");
        let job = |value: u32| move || Ok(Box::new(move || value * 2) as Job<u32>);
        let mut wait = |id: &str, value| loop {
            match beside.take(id, job(value)).unwrap() {
                None => std::thread::sleep(Duration::from_millis(1)),
                Some(result) => return result,
            }
        };
        assert_eq!((wait("a", 1), wait("b", 2)), (2, 4));
        assert_eq!(beside.take("c", || Err("gone".into())), Err("gone".into()));
        for id in ["1", "2", "3", "4", "5", "6"] {
            assert!(beside.take(id, job(1)).unwrap().is_none());
        }
        assert!(beside.pending.len() <= QUEUE);
    }

    #[test]
    fn a_frame_gives_so_much_time() {
        let mut allowance = Allowance::default();
        allowance.spend(|| std::thread::sleep(Duration::from_millis(5)));
        assert!(allowance.is_spent());
        allowance.renew();
        assert!(!allowance.is_spent());
    }
}
