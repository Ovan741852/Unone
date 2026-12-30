//! `api.animation` (Spine), `api.particle`, `api.effect` (Effekseer) and
//! `api.instances3d`: what the host draws for the world, beyond sprites.
#[cfg(any(feature = "spine", feature = "particle", feature = "effekseer"))]
use super::Table;
#[cfg(feature = "particle")]
use super::namespace::Integer;
#[cfg(feature = "particle")]
use super::namespace::Xyz;
#[cfg(any(feature = "spine", feature = "particle", feature = "effekseer"))]
use super::namespace::{Arg, Fields, Whole};
use super::namespace::{Args, Decode, Namespace, Ungated};
#[cfg(feature = "particle")]
use super::{Lua, Value};
#[cfg(feature = "particle")]
use crate::particle::ParticlePlay;
#[cfg(feature = "effekseer")]
use crate::values::Vec2;
#[cfg(feature = "particle")]
use crate::values::Vec3;
#[cfg(feature = "particle")]
use mlua::IntoLua;

#[cfg(feature = "spine")]
pub(super) fn animation(ns: &Namespace<'_, Whole>) -> mlua::Result<()> {
    ns.change("play", |sim, (id, name, options): (String, String, Option<Clip>)| {
        let Clip { asset, looping, speed } = options.unwrap_or(Clip { asset: None, looping: None, speed: None });
        let mut world = sim.world_mut();
        let frame = world.clock.frame();
        world.entities.play_animation(&id, &name, asset, looping, speed, frame).map_err(mlua::Error::RuntimeError)
    })?;
    ns.change("stop", |sim, id: String| sim.world_mut().entities.stop_animation(&id).map_err(mlua::Error::RuntimeError))
}

/// The options of `animation.play`: asset, loop, then speed.
#[cfg(feature = "spine")]
struct Clip {
    asset: Option<String>,
    looping: Option<bool>,
    speed: Option<f64>,
}

#[cfg(feature = "spine")]
impl Arg for Clip {
    type Raw = Table;
    fn decode(options: Table) -> mlua::Result<Self> {
        let options = Fields::checked(options, &["asset", "loop", "speed"], "animation.play options")?;
        let asset = options.get::<Option<String>>("asset")?;
        let looping = options.get::<Option<bool>>("loop")?;
        let speed = options.get::<Option<f64>>("speed")?;
        Ok(Clip { asset, looping, speed })
    }
}

#[cfg(feature = "particle")]
pub(super) fn particle(ns: &Namespace<'_, Whole>) -> mlua::Result<()> {
    ns.change("play", |sim, (effect, Xyz(position), seed, play): (String, Xyz, Option<u64>, Option<ParticlePlay>)| {
        let mut world = sim.world_mut();
        let frame = world.clock.frame();
        world.particles.play_with(&effect, position, seed.unwrap_or(0), frame, play.unwrap_or_default()).map_err(mlua::Error::external)
    })?;
    ns.change("move", |sim, (handle, Xyz(position)): (String, Xyz)| {
        let mut world = sim.world_mut();
        let frame = world.clock.frame();
        world.particles.move_to(&handle, position, frame).map_err(mlua::Error::external)
    })?;
    ns.change("finish", |sim, handle: String| {
        let mut world = sim.world_mut();
        let frame = world.clock.frame();
        Ok(world.particles.finish(&handle, frame))
    })?;
    ns.change("stop", |sim, handle: String| Ok(sim.world_mut().particles.stop(&handle)))?;
    ns.change("play_batch", |sim, Batch { effect, positions, seed, play }: Batch| {
        let mut world = sim.world_mut();
        let frame = world.clock.frame();
        world.particles.check_batch(positions.len() / 12).map_err(mlua::Error::external)?;
        world.particles.play_batch(&effect, unpack(&positions), seed.unwrap_or(0), frame, play).map_err(mlua::Error::external)
    })?;
    ns.read("stats", |sim, (): ()| {
        let world = sim.world();
        let stats = world.particles.stats(world.clock.frame());
        let counts = stats.as_object().unwrap().iter().map(|(key, value)| (key.clone(), value.as_u64().unwrap())).collect();
        Ok(Stats(counts))
    })
}

/// `{scale = n, rotation = r, tint = {r, g, b}}`: the options of one play, as `ParticlePlay` explains them.
#[cfg(feature = "particle")]
fn read_play(options: Table, api: &str) -> mlua::Result<ParticlePlay> {
    let options = Fields::checked(options, &["scale", "rotation", "tint"], api)?;
    let ParticlePlay { scale, rotation, tint } = ParticlePlay::default();
    let scale = options.get::<Option<f64>>("scale")?.unwrap_or(scale);
    let rotation = options.get::<Option<f64>>("rotation")?.unwrap_or(rotation);
    let tint = match options.get::<Option<Table>>("tint")? {
        Some(tint) => {
            let tint = Fields::checked(tint, &["r", "g", "b"], &format!("{api}.tint"))?;
            let channel = |key| tint.get(key).map_err(|error| mlua::Error::runtime(format!("tint: {error}")));
            [channel("r")?, channel("g")?, channel("b")?]
        }
        None => tint,
    };
    Ok(ParticlePlay { scale, rotation, tint })
}

#[cfg(feature = "particle")]
impl Arg for ParticlePlay {
    type Raw = Table;
    fn decode(options: Table) -> mlua::Result<Self> {
        read_play(options, "particle.play options")
    }
}

/// The arguments of `play_batch`: the options are read before the packed
/// positions are checked, as they always were.
#[cfg(feature = "particle")]
struct Batch {
    effect: String,
    /// Packed f32le xyz, 12 bytes each, unpacked once the world has room.
    positions: Vec<u8>,
    seed: Option<u64>,
    play: ParticlePlay,
}

#[cfg(feature = "particle")]
fn unpack(positions: &[u8]) -> Vec<Vec3> {
    let axis = |p: &[u8], at: usize| f64::from(f32::from_le_bytes(p[at..at + 4].try_into().unwrap()));
    positions.chunks_exact(12).map(|p| Vec3 { x: axis(p, 0), y: axis(p, 4), z: axis(p, 8) }).collect()
}

#[cfg(feature = "particle")]
impl Args for Batch {
    type Raw = (String, mlua::Buffer, Option<Integer<u64>>, Option<Table>);
    fn decode((effect, positions, seed, options): Self::Raw, _: &Decode<'_>) -> mlua::Result<Self> {
        let seed = seed.map(|Integer(seed)| seed);
        let play = options.map(|options| read_play(options, "particle.play_batch options")).transpose()?.unwrap_or_default();
        if positions.is_empty() || positions.len() % 12 != 0 {
            return Err(mlua::Error::RuntimeError("PARTICLE_BATCH_INVALID: packed f32le xyz positions required".into()));
        }
        Ok(Batch { effect, positions: positions.to_vec(), seed, play })
    }
}

/// What `particle.stats` returns, in the order the counts come.
#[cfg(feature = "particle")]
struct Stats(Vec<(String, u64)>);

#[cfg(feature = "particle")]
impl IntoLua for Stats {
    fn into_lua(self, lua: &Lua) -> mlua::Result<Value> {
        let table = lua.create_table()?;
        for (key, value) in self.0 {
            table.set(key.as_str(), value)?;
        }
        Ok(Value::Table(table))
    }
}

#[cfg(feature = "effekseer")]
pub(super) fn effect(ns: &Namespace<'_, Whole>) -> mlua::Result<()> {
    ns.change("spawn", |sim, (asset, placement): (String, Option<Placement>)| {
        let Placement { position, scale, rotation } =
            placement.unwrap_or(Placement { position: Vec2::default(), scale: None, rotation: None });
        let mut world = sim.world_mut();
        let frame = world.clock.frame();
        world.effects.spawn(&asset, position, scale, rotation, frame).map_err(mlua::Error::RuntimeError)
    })?;
    ns.change("stop", |sim, handle: String| Ok(sim.world_mut().effects.stop(&handle)))
}

/// The options of `effect.spawn`: x, y, scale, then rotation.
#[cfg(feature = "effekseer")]
struct Placement {
    position: Vec2,
    scale: Option<f64>,
    rotation: Option<f64>,
}

#[cfg(feature = "effekseer")]
impl Arg for Placement {
    type Raw = Table;
    fn decode(options: Table) -> mlua::Result<Self> {
        let options = Fields::checked(options, &["x", "y", "scale", "rotation"], "effect.spawn options")?;
        let x = options.get::<Option<f64>>("x")?.unwrap_or(0.0);
        let y = options.get::<Option<f64>>("y")?.unwrap_or(0.0);
        let scale = options.get::<Option<f64>>("scale")?;
        let rotation = options.get::<Option<f64>>("rotation")?;
        Ok(Placement { position: Vec2 { x, y }, scale, rotation })
    }
}

pub(super) fn instances3d(ns: &Namespace<'_, Ungated>) -> mlua::Result<()> {
    ns.change("set", |sim, Instances { id, asset, bytes }: Instances| {
        sim.world_mut().instances3d.set(id, asset, bytes).map_err(mlua::Error::RuntimeError)
    })?;
    ns.change("remove", |sim, id: String| sim.world_mut().instances3d.remove(&id).map_err(mlua::Error::RuntimeError))
}

/// The arguments of `instances3d.set`: the id is checked before the
/// buffer's size, and the buffer is copied out of the VM after both.
struct Instances {
    id: String,
    asset: String,
    bytes: Vec<u8>,
}

impl Args for Instances {
    type Raw = (String, String, mlua::Buffer);
    fn decode((id, asset, buffer): Self::Raw, _: &Decode<'_>) -> mlua::Result<Self> {
        if id.is_empty() || id.len() > 128 {
            return Err(mlua::Error::RuntimeError("INSTANCE_INVALID: batch ID required (1..128 bytes)".into()));
        }
        if buffer.len() > 40 * 262_144 {
            return Err(mlua::Error::RuntimeError("INSTANCE_LIMIT: at most 262144 instances".into()));
        }
        Ok(Instances { id, asset, bytes: buffer.to_vec() })
    }
}
