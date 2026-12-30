//! `api.network`: room connection requests the host carries out.
use super::namespace::{Arg, Fields, Namespace, Ungated};
use mlua::Table;

pub(super) fn network(ns: &Namespace<'_, Ungated>) -> mlua::Result<()> {
    ns.change("open", |sim, Room { room, url }: Room| {
        let mut world = sim.world_mut();
        let frame = world.clock.frame();
        world.network.open(frame, room, url).map_err(mlua::Error::RuntimeError)
    })?;
    ns.change("send", |sim, data: String| {
        let mut world = sim.world_mut();
        let frame = world.clock.frame();
        world.network.send(frame, data).map_err(mlua::Error::RuntimeError)
    })?;
    ns.change("close", |sim, (): ()| {
        let mut world = sim.world_mut();
        let frame = world.clock.frame();
        world.network.close(frame).map_err(mlua::Error::RuntimeError)
    })
}

/// The option table of `open`: any other key is refused first, then `room`
/// and `url` are read.
struct Room {
    room: String,
    url: Option<String>,
}

impl Arg for Room {
    type Raw = Table;
    fn decode(options: Table) -> mlua::Result<Self> {
        let options = Fields::checked(options, &["room", "url"], "network.open options")?;
        let room = options.get("room")?;
        let url = options.get("url")?;
        Ok(Room { room, url })
    }
}
