//! `api.application`: the Escape key policy, quit requests and whether the
//! host shows the coming tick.
use super::namespace::{Namespace, Ungated};

pub(super) fn application(ns: &Namespace<'_, Ungated>) -> mlua::Result<()> {
    ns.change("setEscapeBehavior", |sim, behavior: String| {
        sim.world_mut().application.set_escape_behavior(&behavior).map_err(mlua::Error::RuntimeError)
    })?;
    ns.change("requestQuit", |sim, (): ()| {
        sim.world_mut().application.request_quit();
        Ok(())
    })?;
    // Not simulation state: the host's hint for the coming tick, a
    // thread-local flag that crate::application owns and the host sets.
    // Reading it changes nothing, so it is a read that may run anywhere.
    ns.read("presenting", |_, (): ()| Ok(crate::application::host_presenting()))
}
