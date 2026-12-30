//! `api.assets`: data assets (`load` and `registerLoader` come from
//! assets_load.rs), on-demand data requests, and image groups.
use super::assets_load::Loaders;
use super::namespace::{Arg, Namespace, Ungated};
use super::{Lua, Table, Value};
use crate::ImageGroupRequest;
use mlua::IntoLua;
use std::collections::BTreeMap;

pub(super) fn assets(ns: &Namespace<'_, Ungated>, loaders: Loaders) -> mlua::Result<()> {
    ns.unmigrated("load", loaders.load)?;
    ns.change("fetchBundle", |sim, name: String| sim.image_groups_mut().fetch_bundle(&name).map_err(mlua::Error::RuntimeError))?;
    ns.change("request", |sim, id: String| sim.data_assets_mut().on_demand_mut().request(&id).map_err(mlua::Error::RuntimeError))?;
    ns.change("release", |sim, id: String| sim.data_assets_mut().on_demand_mut().release(&id).map_err(mlua::Error::RuntimeError))?;
    ns.read("status", |sim, id: String| sim.data_assets().on_demand().status(&id).map(DeferredStatus).map_err(mlua::Error::RuntimeError))?;
    ns.unmigrated("registerLoader", loaders.register)?;
    ns.nested("imageGroups", &["imagePreloads", "groups"], image_groups)
}

/// What `status` returns: `{state}`, plus `error` when the state is failed.
struct DeferredStatus(&'static str);

impl IntoLua for DeferredStatus {
    fn into_lua(self, lua: &Lua) -> mlua::Result<Value> {
        let status = lua.create_table()?;
        status.set("state", self.0)?;
        if self.0 == "failed" {
            status.set("error", "DEFERRED_DATA_FAILED")?;
        }
        Ok(Value::Table(status))
    }
}

/// `api.assets.groups` (also `imageGroups` and `imagePreloads`): ask the host to
/// warm, hold or drop a declared group of pictures and sounds. Requests and reports stay outside
/// World (see image_groups.rs), and rollback keeps them.
fn image_groups(ns: &Namespace<'_, Ungated>) -> mlua::Result<()> {
    for (key, request) in
        [("preload", ImageGroupRequest::Preload), ("load", ImageGroupRequest::Load), ("unload", ImageGroupRequest::Unload)]
    {
        ns.change(key, move |sim, name: String| sim.image_groups_mut().request(&name, request).map_err(mlua::Error::RuntimeError))?;
    }
    ns.change("setOwner", |sim, (owner, Demands(demands)): (String, Demands)| {
        sim.image_groups_mut().set_owner(&owner, demands).map_err(mlua::Error::RuntimeError)
    })?;
    ns.change("retry", |sim, name: String| sim.image_groups_mut().retry(&name).map_err(mlua::Error::RuntimeError))?;
    ns.change("releaseOwner", |sim, owner: String| {
        sim.image_groups_mut().set_owner(&owner, Default::default()).map_err(mlua::Error::RuntimeError)
    })?;
    ns.read("owners", |sim, group: String| {
        let registry = sim.image_groups();
        let owners = registry.owners(&group).map_err(mlua::Error::RuntimeError)?;
        Ok(Owners(owners.map(|(owner, request)| (owner.to_owned(), request.as_str())).collect()))
    })?;
    ns.read("status", |sim, name: String| {
        let registry = sim.image_groups();
        let status = registry.status(&name).map_err(mlua::Error::RuntimeError)?;
        Ok(GroupStatus {
            name: status.name.to_owned(),
            state: status.state,
            requested: status.requested.map(ImageGroupRequest::as_str),
            total: status.total,
            ready: status.ready,
            bytes: status.bytes as f64,
            error: status.error.map(str::to_owned),
        })
    })
}

/// What `setOwner` wants held: group name to preload or load, checked in
/// `pairs` order, at most `MAX_ACTIVE_SELECTORS` groups.
struct Demands(BTreeMap<String, ImageGroupRequest>);

impl Arg for Demands {
    type Raw = Table;
    fn decode(desired: Table) -> mlua::Result<Self> {
        let mut demands = BTreeMap::new();
        for pair in desired.pairs::<Value, Value>() {
            let (Value::String(name), Value::String(mode)) = pair? else {
                return Err(mlua::Error::runtime("IMAGE_GROUP_OWNER_INVALID: expected a table of group names to preload or load"));
            };
            let demand = match mode.to_str()?.as_ref() {
                "load" => ImageGroupRequest::Load,
                "preload" => ImageGroupRequest::Preload,
                _ => return Err(mlua::Error::runtime("IMAGE_GROUP_OWNER_INVALID: use preload or load; omit a group to release it")),
            };
            demands.insert(name.to_str()?.to_owned(), demand);
            if demands.len() > crate::image_groups::MAX_ACTIVE_SELECTORS {
                return Err(mlua::Error::runtime("IMAGE_PRELOAD_ACTIVE_LIMIT: at most 4096 selectors per owner"));
            }
        }
        Ok(Demands(demands))
    }
}

/// What `owners` returns: owner to request, in the registry's order.
struct Owners(Vec<(String, &'static str)>);

impl IntoLua for Owners {
    fn into_lua(self, lua: &Lua) -> mlua::Result<Value> {
        let result = lua.create_table()?;
        for (owner, request) in self.0 {
            result.raw_set(owner, request)?;
        }
        Ok(Value::Table(result))
    }
}

/// What `status` returns, its fields set in this order.
struct GroupStatus {
    name: String,
    state: &'static str,
    requested: Option<&'static str>,
    total: u32,
    ready: u32,
    bytes: f64,
    error: Option<String>,
}

impl IntoLua for GroupStatus {
    fn into_lua(self, lua: &Lua) -> mlua::Result<Value> {
        let table = lua.create_table()?;
        table.set("name", self.name)?;
        table.set("state", self.state)?;
        table.set("requested", self.requested)?;
        table.set("total", self.total)?;
        table.set("ready", self.ready)?;
        table.set("bytes", self.bytes)?;
        table.set("error", self.error)?;
        Ok(Value::Table(table))
    }
}
