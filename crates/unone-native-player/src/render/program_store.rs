//! Programs by what they are built from. Whoever asks first builds one, and who asks meanwhile waits for that: a game
//! that starts while its programs are being built ahead (super::ahead) builds none of them twice.
use std::{
    collections::HashMap,
    num::NonZero,
    sync::{
        Arc, Mutex, MutexGuard, OnceLock, PoisonError,
        atomic::{AtomicUsize, Ordering},
    },
};

use unone_engine::ShaderMaterialDefinition;

use crate::gpu_code::GpuDevice;
use super::{
    R,
    post::PostPrograms,
    programs::{Look, same_stages},
};

/// The look, and what it is drawn into.
type Key = (Look, wgpu::TextureFormat, u32);
type Slot = Arc<OnceLock<R<wgpu::RenderPipeline>>>;
/// The programs of each key, one for each set of stages its material had.
type Slots = HashMap<Key, Vec<(Option<ShaderMaterialDefinition>, Slot)>>;

#[derive(Default)]
pub(super) struct ProgramStore {
    materials: Mutex<Slots>,
    /// The post chain's, by the scene's format and the surface's.
    post: Mutex<HashMap<[wgpu::TextureFormat; 2], Arc<OnceLock<PostPrograms>>>>,
}

fn lock<T>(store: &Mutex<T>) -> MutexGuard<'_, T> {
    // Nothing is left half done under a lock.
    store.lock().unwrap_or_else(PoisonError::into_inner)
}

impl ProgramStore {
    /// The program of `key` and `material`, from `build` unless it is there or on its way.
    pub(super) fn program(&self, key: Key, material: Option<&ShaderMaterialDefinition>, build: impl FnOnce() -> R<wgpu::RenderPipeline>) -> R<wgpu::RenderPipeline> {
        let slot = {
            let mut slots = lock(&self.materials);
            let known = slots.entry(key).or_default();
            match known.iter().find(|(made_from, _)| same(made_from.as_ref(), material)) {
                Some((_, slot)) => slot.clone(),
                None => {
                    let slot = Slot::default();
                    known.push((material.cloned(), slot.clone()));
                    slot
                }
            }
        };
        slot.get_or_init(build).clone()
    }

    /// Whether the program is there, so that asking for it takes no time.
    pub(super) fn has(&self, key: &Key, material: Option<&ShaderMaterialDefinition>) -> bool {
        lock(&self.materials).get(key).is_some_and(|known| known.iter().any(|(made_from, slot)| slot.get().is_some() && same(made_from.as_ref(), material)))
    }

    /// The post chain's programs, built unless they are there or on their way.
    pub(super) fn post(&self, device: &GpuDevice, scene_format: wgpu::TextureFormat, surface_format: wgpu::TextureFormat) -> PostPrograms {
        let slot = lock(&self.post).entry([scene_format, surface_format]).or_default().clone();
        slot.get_or_init(|| PostPrograms::new(device, scene_format, surface_format)).clone()
    }

    /// Whether the post chain's programs are there. The first who asks has them built beside the frames.
    pub(super) fn post_is_ready(&self, device: &GpuDevice, scene_format: wgpu::TextureFormat, surface_format: wgpu::TextureFormat) -> bool {
        let (begun, slot) = {
            let (mut post, formats) = (lock(&self.post), [scene_format, surface_format]);
            (post.contains_key(&formats), post.entry(formats).or_default().clone())
        };
        if !begun {
            let (slot, device) = (slot.clone(), device.clone());
            let build = move || { slot.get_or_init(|| PostPrograms::new(&device, scene_format, surface_format)); };
            // Without a thread to spare the frame that needs them builds them.
            return std::thread::Builder::new().name("unone-program".into()).spawn(build).is_err();
        }
        slot.get().is_some()
    }

    /// Drops the programs of a material whose stages changed.
    pub(super) fn forget(&self, material: &str) {
        lock(&self.materials).retain(|(look, ..), _| look.material.as_deref() != Some(material));
    }

    #[cfg(test)]
    pub(super) fn count(&self) -> usize {
        lock(&self.materials).values().flatten().filter(|(_, slot)| slot.get().is_some_and(Result::is_ok)).count()
    }
}

fn same(a: Option<&ShaderMaterialDefinition>, b: Option<&ShaderMaterialDefinition>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => same_stages(a, b),
        (a, b) => a.is_none() && b.is_none(),
    }
}

/// `work` for each number below `count`, spread over the cores, `most` at once; the results keep their order.
pub(crate) fn in_parallel<T: Send>(count: usize, most: usize, work: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let next = AtomicUsize::new(0);
    let take = || {
        let numbers = std::iter::repeat_with(|| next.fetch_add(1, Ordering::Relaxed)).take_while(|&i| i < count);
        numbers.map(|i| (i, work(i))).collect::<Vec<_>>()
    };
    let workers = std::thread::available_parallelism().map_or(1, NonZero::get).min(count).min(most);
    let mut done = std::thread::scope(|scope| {
        let others: Vec<_> = (1..workers).map(|_| scope.spawn(take)).collect();
        let mut done = take();
        for other in others {
            done.extend(other.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic)));
        }
        done
    });
    done.sort_unstable_by_key(|&(i, _)| i);
    done.into_iter().map(|(_, result)| result).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parallel_work_keeps_its_order_and_does_everything_once() {
        let calls = AtomicUsize::new(0);
        let squares = in_parallel(100, usize::MAX, |i| {
            calls.fetch_add(1, Ordering::Relaxed);
            i * i
        });
        assert_eq!(squares, (0..100).map(|i| i * i).collect::<Vec<_>>());
        assert_eq!(calls.into_inner(), 100);
        assert!(in_parallel(0, 2, |i| i).is_empty());
    }
}
