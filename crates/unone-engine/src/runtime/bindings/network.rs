//! `api.network`: room connection requests the host carries out.
use super::namespace::{Arg, Namespace, Ungated};
use mlua::Table;

pub(super) fn network(ns: &Namespace<'_, Ungated>) -> mlua::Result<()> {
    // None of these has ever refused inside a UI view.
    ns.change_allowed_in_view("open", |sim, Room { room, url }: Room| {
        let mut world = sim.world_mut();
        let frame = world.frame;
        world.network.open(frame, room, url).map_err(mlua::Error::RuntimeError)
    })?;
    ns.change_allowed_in_view("send", |sim, data: String| {
        let mut world = sim.world_mut();
        let frame = world.frame;
        world.network.send(frame, data).map_err(mlua::Error::RuntimeError)
    })?;
    ns.change_allowed_in_view("close", |sim, (): ()| {
        let mut world = sim.world_mut();
        let frame = world.frame;
        world.network.close(frame).map_err(mlua::Error::RuntimeError)
    })
}

/// The option table of `open`: `room`, then `url`. Other keys are ignored,
/// as they always have been.
struct Room {
    room: String,
    url: Option<String>,
}

impl Arg for Room {
    type Raw = Table;
    fn decode(options: Table) -> mlua::Result<Self> {
        let room = options.get("room")?;
        let url = options.get("url")?;
        Ok(Room { room, url })
    }
}
