//! A game's programs built before the game is opened (crate::prepare). The device they are built for waits here with
//! them, and the player that opens that game next draws with it.
use std::sync::{Mutex, MutexGuard, PoisonError};

use super::gpu::Device;

/// The package that is made ready, or was made ready last.
struct Ready {
    /// Counts the packages made ready and those opened, so that who works on one sees that nobody waits for more.
    turn: u64,
    /// The package's digest; empty once a player took it.
    package: String,
    device: Option<Device>,
}

static READY: Mutex<Ready> = Mutex::new(Ready { turn: 0, package: String::new(), device: None });

fn ready() -> MutexGuard<'static, Ready> {
    READY.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The device made ready for the package that opens now, whose programs may still be on their way.
pub(crate) fn take(package: &str) -> Option<Device> {
    let mut ready = ready();
    if ready.package != package {
        return None;
    }
    let turn = ready.turn + 1;
    std::mem::replace(&mut *ready, Ready { turn, package: String::new(), device: None }).device
}

/// How many programs a device comes with.
#[cfg(test)]
pub(crate) fn built(device: &Device) -> usize {
    device.programs.count()
}

#[cfg(any(embedded, test))]
pub(crate) use building::{Ahead, Turn};

#[cfg(any(embedded, test))]
mod building {
    use std::collections::BTreeSet;

    use unone_engine::{WindowsGpuMemory, WorldSnapshot};

    use super::{Ready, ready};
    use crate::{
        Package,
        render::{
            R, declared::declared, effects2d,
            gpu::{Device, bright_format, samples},
            keeps_bright_light, meshes2d, presentation_flag,
            program_store::in_parallel,
            program_builder::{Builder, effect_tables_layout},
            programs::{BESIDE, Wanted},
            scene2d::sprite_look,
            textures::Textures,
        },
    };

    /// The format an iOS view is drawn in (Gpu::on takes the first sRGB one it offers).
    const VIEW_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8UnormSrgb;

    /// The programs `s` is drawn with, also those of what nobody sees yet or whose picture is not there, and then those it
    /// says it will need.
    fn wanted(s: &WorldSnapshot) -> R<Vec<Wanted<'_>>> {
        let mut wanted = effects2d::wanted(s)?;
        wanted.extend(meshes2d::wanted(s.geometry3d.values(), s));
        let materials: BTreeSet<&str> = s.entities.values().filter_map(|entity| entity.shader_material.as_deref()).collect();
        let is_2d = s.camera3d.is_none();
        wanted.extend(materials.into_iter().map(|id| Wanted { look: sprite_look(id, is_2d), material: s.shader_materials.get(id), seen: true }));
        wanted.extend(declared(s));
        Ok(wanted)
    }

    /// The turn of one package.
    pub(crate) struct Turn(u64);

    impl Turn {
        /// Begins with a package, by its digest, and ends the turn of another.
        pub(crate) fn begin(package: &str) -> Self {
            let mut ready = ready();
            *ready = Ready { turn: ready.turn + 1, package: package.into(), device: None };
            Self(ready.turn)
        }

        /// Whether a player opened the game, or another is made ready.
        pub(crate) fn over(&self) -> bool {
            ready().turn != self.0
        }
    }

    /// Builds the programs of a game that is not open.
    pub(crate) struct Ahead {
        builder: Builder,
        turn: Turn,
    }

    impl Ahead {
        /// Opens a device for `package` and leaves it for the player. None when the turn is over.
        pub(crate) fn open(package: &Package, turn: Turn) -> R<Option<Self>> {
            let device = pollster::block_on(Device::open(wgpu::Instance::default(), None, WindowsGpuMemory::default()))?;
            let bright = keeps_bright_light(package).then(|| bright_format(&device.adapter)).flatten();
            let format = bright.unwrap_or(VIEW_FORMAT);
            let samples = samples(&device.adapter, format, presentation_flag(package, "antialias"));
            let (pictures, tables) = (Textures::create_layout(&device.device), effect_tables_layout(&device.device));
            let builder = Builder::new(&device.device, device.programs.clone(), format, &pictures, &tables, samples);
            let mut ready = ready();
            if ready.turn != turn.0 {
                return Ok(None);
            }
            ready.device = Some(device.clone());
            drop(ready);
            if bright.is_some() {
                // The post chain's do not depend on what the game shows: built while it starts. Without a thread to spare
                // the player builds them.
                let build = move || drop(device.programs.post(&device.device, format, VIEW_FORMAT));
                let _ = std::thread::Builder::new().name("unone-program".into()).spawn(build);
            }
            Ok(Some(Self { builder, turn }))
        }

        /// Whether nobody waits for more: the player builds the rest itself.
        pub(crate) fn over(&self) -> bool {
            self.turn.over()
        }

        /// Builds what `s` shows, on every core.
        pub(crate) fn build_seen(&self, s: &WorldSnapshot) -> R<()> {
            let seen: Vec<_> = self.missing(s)?.into_iter().filter(|wanted| wanted.seen).collect();
            self.build(&seen, usize::MAX)
        }

        /// Builds the rest of what `s` has, a few at a time and only until the turn is over.
        pub(crate) fn build_rest(&self, s: &WorldSnapshot) -> R<()> {
            for few in self.missing(s)?.chunks(BESIDE) {
                if self.over() {
                    break;
                }
                self.build(few, BESIDE)?;
            }
            Ok(())
        }

        /// What `s` is drawn with and is not built, each once.
        fn missing<'a>(&self, s: &'a WorldSnapshot) -> R<Vec<Wanted<'a>>> {
            let mut missing: Vec<Wanted<'a>> = Vec::new();
            for wanted in wanted(s)? {
                match missing.iter_mut().find(|known| known.look == wanted.look) {
                    Some(known) => known.seen |= wanted.seen,
                    None if self.builder.has(&wanted.look, wanted.material) => {}
                    None => missing.push(wanted),
                }
            }
            Ok(missing)
        }

        fn build(&self, wanted: &[Wanted<'_>], workers: usize) -> R<()> {
            in_parallel(wanted.len(), workers, |i| self.builder.build(&wanted[i].look, wanted[i].material).map(drop)).into_iter().collect()
        }
    }
}
