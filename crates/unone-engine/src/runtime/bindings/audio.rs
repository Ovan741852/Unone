//! `api.audio`: sounds the world starts, changes and stops.
use super::namespace::{Arg, Fields, Namespace, Whole};
use crate::{
    audio::{AudioBus, AudioChange, AudioOptions},
    values::Vec2,
};
use mlua::Table;

type Start = fn(&mut AudioBus, &str, &AudioOptions, u64) -> Result<String, String>;

pub(super) fn bind(ns: &Namespace<'_, Whole>) -> mlua::Result<()> {
    let starts: [(&'static str, Start); 3] = [("play", AudioBus::play), ("loop", AudioBus::start_loop), ("voice", AudioBus::start_voice)];
    for (name, start) in starts {
        ns.change(name, move |sim, (asset, options): (String, Option<Options>)| {
            let options = options.map(|options| options.0).unwrap_or_default();
            let mut world = sim.world_mut();
            let frame = world.clock.frame();
            start(&mut world.audio, &asset, &options, frame).map_err(mlua::Error::RuntimeError)
        })?;
    }
    ns.change("set", |sim, (handle, Change(change)): (String, Change)| {
        sim.world_mut().audio.change(&handle, &change).map_err(mlua::Error::RuntimeError)
    })?;
    ns.change("stop", |sim, handle: String| {
        let mut world = sim.world_mut();
        let frame = world.clock.frame();
        Ok(world.audio.stop(&handle, frame))
    })?;
    ns.change("stopAll", |sim, (): ()| {
        let mut world = sim.world_mut();
        let frame = world.clock.frame();
        Ok(world.audio.stop_all(frame) as i64)
    })?;
    ns.change("pause", |sim, handle: String| Ok(sim.world_mut().audio.set_paused(&handle, true)))?;
    ns.change("resume", |sim, handle: String| Ok(sim.world_mut().audio.set_paused(&handle, false)))?;
    ns.change("pauseAll", |sim, (): ()| Ok(sim.world_mut().audio.set_all_paused(true) as i64))?;
    ns.change("resumeAll", |sim, (): ()| Ok(sim.world_mut().audio.set_all_paused(false) as i64))?;
    ns.change("setMasterVolume", |sim, volume: f64| sim.world_mut().audio.set_master_volume(volume).map_err(mlua::Error::RuntimeError))?;
    ns.read("getMasterVolume", |sim, (): ()| Ok(sim.world().audio.master_volume()))?;
    ns.change("setCategoryVolume", |sim, (category, volume): (String, f64)| {
        sim.world_mut().audio.set_category_volume(&category, volume).map_err(mlua::Error::RuntimeError)
    })?;
    ns.read("getCategoryVolume", |sim, category: String| Ok(sim.world().audio.category_volume(&category)))
}

/// The option table of `play`, `loop` and `voice`. A missing table means
/// defaults: the common call is a bare `api.audio.play("sfx://click")`.
struct Options(AudioOptions);

impl Arg for Options {
    type Raw = Table;
    fn decode(options: Table) -> mlua::Result<Self> {
        let options = Fields::checked(options, &["x", "y", "volume", "speed", "category", "entity", "pan"], "audio options")?;
        let position = position(&options)?;
        Ok(Options(AudioOptions {
            volume: options.get::<Option<f64>>("volume")?,
            speed: options.get::<Option<f64>>("speed")?,
            category: options.get::<Option<String>>("category")?,
            position,
            entity: options.get::<Option<String>>("entity")?,
            pan: options.get::<Option<f64>>("pan")?,
        }))
    }
}

/// The change table of `set`.
struct Change(AudioChange);

impl Arg for Change {
    type Raw = Table;
    fn decode(change: Table) -> mlua::Result<Self> {
        let change = Fields::checked(change, &["x", "y", "volume", "speed", "pan"], "audio.set change")?;
        let position = position(&change)?;
        Ok(Change(AudioChange {
            volume: change.get::<Option<f64>>("volume")?,
            speed: change.get::<Option<f64>>("speed")?,
            pan: change.get::<Option<f64>>("pan")?,
            position,
        }))
    }
}

/// `x` and `y`, read in that order; either one alone places the sound with
/// the other at 0.
fn position(table: &Fields) -> mlua::Result<Option<Vec2>> {
    let x = table.get::<Option<f64>>("x")?;
    let y = table.get::<Option<f64>>("y")?;
    Ok(match (x, y) {
        (None, None) => None,
        (x, y) => Some(Vec2 { x: x.unwrap_or(0.0), y: y.unwrap_or(0.0) }),
    })
}
