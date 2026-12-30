//! Opaque VM-local sprite resource leases and atomic appearance commits.
//!
//! Every function is raw: a handle is userdata holding the resource's lease
//! (`Rc`, not `Send`), which a binding reads from or returns to Luau itself.
//! Each checks its argument count as its arguments are converted
//! ([`Counted`]), after the UI-view check.
use super::namespace::{Namespace, Sim, SimMut, Ungated};
use super::{Lua, Value};
use crate::lua::value::{json_to_lua, lua_value_to_json};
use crate::runtime::sprite_resources::Resource;
use mlua::{AnyUserData, FromLuaMulti, MetaMethod, MultiValue, UserData, UserDataFields, UserDataMethods};
use std::marker::PhantomData;
use std::rc::Rc;

struct SpriteHandle {
    resource: Rc<Resource>,
    _caller: Rc<()>,
}
impl UserData for SpriteHandle {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("id", |_, this| Ok(this.resource.id.clone()));
    }
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| Ok(format!("SpriteResource({})", this.resource.id)));
    }
}

fn string(value: &Value, name: &str) -> mlua::Result<String> {
    match value {
        Value::String(s) => Ok(s.to_str()?.to_owned()),
        _ => Err(mlua::Error::RuntimeError(format!("SPRITE_ARGUMENT_INVALID: {name} must be a string"))),
    }
}
fn handle(value: &Value) -> mlua::Result<Rc<Resource>> {
    let Value::UserData(data) = value else {
        return Err(mlua::Error::RuntimeError("SPRITE_HANDLE_INVALID: expected Core sprite resource userdata".into()));
    };
    data.borrow::<SpriteHandle>()
        .map(|h| h.resource.clone())
        .map_err(|_| mlua::Error::RuntimeError("SPRITE_HANDLE_INVALID: expected Core sprite resource userdata".into()))
}

/// How many arguments a sprite function takes, and its name for the error.
trait Arity {
    const NAME: &'static str;
    const MIN: usize;
    const MAX: usize;
}
struct Prepare;
struct Commit;
struct Status;
struct GetCommit;
struct Release;
impl Arity for Prepare {
    const NAME: &'static str = "prepare";
    const MIN: usize = 1;
    const MAX: usize = 2;
}
impl Arity for Commit {
    const NAME: &'static str = "commit";
    const MIN: usize = 3;
    const MAX: usize = 3;
}
impl Arity for Status {
    const NAME: &'static str = "status";
    const MIN: usize = 1;
    const MAX: usize = 1;
}
impl Arity for GetCommit {
    const NAME: &'static str = "getCommit";
    const MIN: usize = 1;
    const MAX: usize = 1;
}
impl Arity for Release {
    const NAME: &'static str = "release";
    const MIN: usize = 1;
    const MAX: usize = 1;
}

/// A sprite function's arguments, as they came, once their count is right.
struct Counted<F>(MultiValue, PhantomData<F>);

impl<F: Arity> FromLuaMulti for Counted<F> {
    fn from_lua_multi(args: MultiValue, _: &Lua) -> mlua::Result<Self> {
        if args.len() < F::MIN || args.len() > F::MAX {
            return Err(mlua::Error::RuntimeError(format!(
                "SPRITE_ARGUMENT_INVALID: api.sprite.{} expects {}..{} arguments",
                F::NAME,
                F::MIN,
                F::MAX
            )));
        }
        Ok(Counted(args, PhantomData))
    }
}

pub(super) fn sprite(ns: &Namespace<'_, Ungated>) -> mlua::Result<()> {
    ns.raw_change("prepare", prepare)?;
    ns.raw_change("commit", commit)?;
    ns.raw_read("status", status)?;
    ns.raw_read("getCommit", get_commit)?;
    ns.raw_change("release", |_, sim, Counted(args, _): Counted<Release>| {
        sim.sprite_resources_mut().release(&handle(&args[0])?).map_err(mlua::Error::RuntimeError)
    })
}

fn prepare(lua: &Lua, sim: &mut SimMut<'_>, Counted(args, _): Counted<Prepare>) -> mlua::Result<AnyUserData> {
    let asset = string(&args[0], "assetId")?;
    let material = args.get(1).filter(|v| !v.is_nil()).map(|v| string(v, "materialId")).transpose()?;
    let (resource, caller) = sim.sprite_resources_mut().prepare(&sim.world(), asset, material).map_err(mlua::Error::RuntimeError)?;
    lua.create_userdata(SpriteHandle { resource, _caller: caller })
}

fn commit(_: &Lua, sim: &mut SimMut<'_>, Counted(args, _): Counted<Commit>) -> mlua::Result<Option<f64>> {
    let entity = string(&args[0], "entityId")?;
    let resource = handle(&args[1])?;
    let json = lua_value_to_json(args[2].clone()).map_err(mlua::Error::RuntimeError)?;
    let appearance = serde_json::from_value(json).map_err(|e| mlua::Error::RuntimeError(format!("SPRITE_APPEARANCE_INVALID: {e}")))?;
    let (mut resources, mut world) = sim.sprite_resources_and_world_mut();
    resources
        .commit(&mut world, &entity, resource, appearance)
        .map(|revision| revision.map(|v| v as f64))
        .map_err(mlua::Error::RuntimeError)
}

fn status(lua: &Lua, sim: &Sim<'_>, Counted(args, _): Counted<Status>) -> mlua::Result<Value> {
    let status = sim.sprite_resources().status(&handle(&args[0])?).map_err(mlua::Error::RuntimeError)?;
    json_to_lua(lua, status)
}

fn get_commit(lua: &Lua, sim: &Sim<'_>, Counted(args, _): Counted<GetCommit>) -> mlua::Result<Value> {
    let status = sim.sprite_resources().get_commit(&sim.world(), &string(&args[0], "entityId")?).map_err(mlua::Error::RuntimeError)?;
    json_to_lua(lua, serde_json::to_value(status).map_err(mlua::Error::external)?)
}
