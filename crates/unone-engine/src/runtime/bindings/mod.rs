//! Luau API assembly. Namespace bindings own marshaling; subsystems own behavior.
use super::ApiState;
use crate::systems::SystemSettings;
use mlua::{Lua, Table, Value};
mod application;
mod assets;
mod assets_load;
#[cfg(feature = "audio")]
mod audio;
mod bytes;
#[cfg(any(feature = "camera2d", feature = "camera3d"))]
mod camera;
mod debug;
mod entity;
mod fx;
mod geometry3d;
mod heightfield;
mod host_time;
mod input;
#[cfg(feature = "jobs")]
mod jobs;
mod lighting;
mod log;
mod material;
mod namespace;
mod network;
mod observation;
#[cfg(any(feature = "physics2d", feature = "physics3d"))]
mod physics;
mod presentation;
mod profile;
mod projected;
mod projected_frame;
#[cfg(feature = "random")]
mod random;
mod render;
#[cfg(feature = "save")]
mod save;
mod shader;
mod spatial;
mod sprite;
mod texture;
mod tween;
#[cfg(feature = "ui")]
mod ui;
mod ui_cursor;
#[cfg(feature = "ui")]
mod ui_source;
pub(super) mod value;

/// Publish `$name` from `$build` when `$cfg` is compiled in, or else the stub
/// that names the missing feature. Members keep the order of the calls, which
/// is the order Luau `pairs` sees.
macro_rules! optional {
    ($api:ident, $lua:ident, $name:literal, #[cfg($($cfg:tt)*)] $build:expr, else $missing:literal) => {
        #[cfg($($cfg)*)]
        $api.set($name, $build)?;
        #[cfg(not($($cfg)*))]
        $api.set($name, unavailable($lua, $missing)?)?;
    };
}

pub(super) fn build_api(lua: &Lua, state: &ApiState, systems: &SystemSettings) -> mlua::Result<Table> {
    use namespace::Namespace;
    #[cfg(test)]
    lua.set_app_data(namespace::Registered::default());
    let api = lua.create_table()?;
    api.set("bytes", bytes::bind(lua)?)?;
    api.set("sprite", Namespace::ungated(lua, state, systems, "sprite")?.with(sprite::sprite)?)?;
    api.set("assets", Namespace::ungated(lua, state, systems, "assets")?.with(|ns| assets::assets(ns, assets_load::bind(lua, state)?))?)?;
    api.set("render", Namespace::ungated(lua, state, systems, "render")?.with(render::render)?)?;
    api.set("lighting", Namespace::ungated(lua, state, systems, "lighting")?.with(lighting::lighting)?)?;
    api.set("material", Namespace::ungated(lua, state, systems, "material")?.with(material::material)?)?;
    api.set("hostTime", Namespace::ungated(lua, state, systems, "hostTime")?.with(host_time::host_time)?)?;
    api.set("application", Namespace::ungated(lua, state, systems, "application")?.with(application::application)?)?;
    api.set("network", Namespace::ungated(lua, state, systems, "network")?.with(network::network)?)?;
    api.set("heightfield", Namespace::ungated(lua, state, systems, "heightfield")?.with(heightfield::heightfield)?)?;
    api.set("geometry3d", Namespace::ungated(lua, state, systems, "geometry3d")?.with(geometry3d::geometry3d)?)?;
    api.set("fx", Namespace::ungated(lua, state, systems, "fx")?.with(fx::fx)?)?;
    api.set("tween", Namespace::ungated(lua, state, systems, "tween")?.with(tween::tween)?)?;
    api.set("texture", Namespace::ungated(lua, state, systems, "texture")?.with(texture::texture)?)?;
    api.set("projected", projected::bind(lua, state)?)?;
    api.set("shader", Namespace::ungated(lua, state, systems, "shader")?.with(shader::shader)?)?;
    api.set("spatial", spatial::bind(lua, state)?)?;
    optional!(api, lua, "jobs", #[cfg(feature = "jobs")] Namespace::whole(lua, state, systems, "jobs", "jobs")?.with(jobs::jobs)?, else "jobs");
    api.set("instances3d", Namespace::ungated(lua, state, systems, "instances3d")?.with(presentation::instances3d)?)?;
    api.set("debug", debug::bind(lua, state)?)?;
    api.set("profile", Namespace::ungated(lua, state, systems, "profile")?.with(profile::profile)?)?;
    Namespace::root(lua, state, systems, &api).with(log::log)?;
    api.set("entity", Namespace::ungated(lua, state, systems, "entity")?.with(entity::entity)?)?;
    api.set("input", Namespace::ungated(lua, state, systems, "input")?.with(input::input)?)?;
    api.set("observation", Namespace::ungated(lua, state, systems, "observation")?.with(observation::observation)?)?;
    optional!(api, lua, "random", #[cfg(feature = "random")] Namespace::whole(lua, state, systems, "random", "random")?.with(random::random)?, else "random");
    optional!(api, lua, "physics", #[cfg(feature = "physics2d")] Namespace::whole(lua, state, systems, "physics", "physics2d")?.with(physics::physics)?, else "physics2d");
    optional!(api, lua, "physics3d", #[cfg(feature = "physics3d")] Namespace::whole(lua, state, systems, "physics3d", "physics3d")?.with(physics::physics3d)?, else "physics3d");
    optional!(api, lua, "camera", #[cfg(any(feature = "camera2d", feature = "camera3d"))] Namespace::per_function(lua, state, systems, "camera")?.with(camera::camera)?, else "camera");
    optional!(api, lua, "camera3d", #[cfg(feature = "camera3d")] Namespace::whole(lua, state, systems, "camera3d", "camera3d")?.with(camera::camera3d)?, else "camera3d");
    optional!(api, lua, "ui", #[cfg(feature = "ui")] disable_if_off(lua, systems, "ui", ui::bind(lua, state)?, "ui")?, else "ui");
    optional!(api, lua, "save", #[cfg(feature = "save")] Namespace::whole(lua, state, systems, "save", "save")?.with(save::save)?, else "save");
    optional!(api, lua, "animation", #[cfg(feature = "spine")] Namespace::whole(lua, state, systems, "animation", "spine")?.with(presentation::animation)?, else "spine");
    optional!(api, lua, "effect", #[cfg(feature = "effekseer")] Namespace::whole(lua, state, systems, "effect", "effekseer")?.with(presentation::effect)?, else "effekseer");
    optional!(api, lua, "particle", #[cfg(feature = "particle")] Namespace::whole(lua, state, systems, "particle", "particle")?.with(presentation::particle)?, else "particle");
    optional!(api, lua, "audio", #[cfg(feature = "audio")] Namespace::whole(lua, state, systems, "audio", "audio")?.with(audio::bind)?, else "audio");
    name_unknown_members(lua, &api, "api".to_string())?;
    Ok(api)
}

/// Make reading a member the API does not have name it.
///
/// A plain table answers nil, which surfaces as "attempt to call a nil value"
/// with no name at all, for the mistake AI authors make most: a method guessed
/// from another engine. Existing members are read directly, so this costs
/// nothing until the read that was about to fail anyway. Tables that already
/// answer unknown reads (api.debug, compiled-out systems) or are frozen keep
/// what they have.
fn name_unknown_members(lua: &Lua, table: &Table, path: String) -> mlua::Result<()> {
    let children: Vec<(String, Table)> = table
        .pairs::<Value, Value>()
        .filter_map(|pair| match pair {
            Ok((Value::String(name), Value::Table(child))) => Some(name.to_str().map(|name| (name.to_string(), child))),
            Ok(_) => None,
            Err(error) => Some(Err(error)),
        })
        .collect::<mlua::Result<_>>()?;
    for (name, child) in children {
        if child.metatable().is_none() && !child.is_readonly() {
            name_unknown_members(lua, &child, format!("{path}.{name}"))?;
        }
    }
    let meta = lua.create_table()?;
    meta.set(
        "__index",
        lua.create_function(move |_, (table, key): (Table, Value)| {
            let Value::String(name) = key else { return Ok(Value::Nil) };
            let name = name.to_str()?.to_string();
            Err(mlua::Error::RuntimeError(unknown_member_message(&path, &name, &table)?))
        })?,
    )?;
    table.set_metatable(Some(meta))
}

fn unknown_member_message(path: &str, name: &str, table: &Table) -> mlua::Result<String> {
    let mut members: Vec<String> = Vec::new();
    for pair in table.pairs::<Value, Value>() {
        if let (Value::String(member), _) = pair? {
            members.push(member.to_str()?.to_string());
        }
    }
    members.sort();
    let closest = crate::suggest::closest(name, members.iter().map(String::as_str), 3);
    let hint = if closest.is_empty() {
        let shown: Vec<&str> = members.iter().map(String::as_str).take(12).collect();
        format!("{path} has: {}", shown.join(", "))
    } else {
        let shown: Vec<String> = closest.iter().map(|member| format!("{path}.{member}")).collect();
        format!("Closest: {}", shown.join(", "))
    };
    Ok(format!(
        "API_UNKNOWN_MEMBER: {path}.{name} does not exist. {hint}. Find the right API with: game api search \"{}\"",
        crate::suggest::words(name).join(" ")
    ))
}

/// Reject option-table keys a binding does not read.
///
/// Hand-parsed Luau option tables otherwise ignore typos (`{loop=true}` for
/// `looping`, snake_case copies of camelCase fields) and silently use defaults,
/// unlike serde DTOs, which deny unknown fields.
pub(super) fn reject_unknown_keys(table: &Table, allowed: &[&str], context: &str) -> mlua::Result<()> {
    match unknown_key(table, allowed)? {
        Some(found) => Err(mlua::Error::RuntimeError(format!(
            "OPTION_UNKNOWN_FIELD: {context} does not accept {found}; allowed fields: {}",
            allowed.join(", ")
        ))),
        None => Ok(()),
    }
}

/// The first key of `table` outside `allowed`, as an error shows it:
/// `'name'`, or `a number key` for a key that is not a string.
fn unknown_key(table: &Table, allowed: &[&str]) -> mlua::Result<Option<String>> {
    for pair in table.pairs::<Value, Value>() {
        let (key, _) = pair?;
        return Ok(Some(match &key {
            Value::String(name) => {
                let name = name.to_str()?;
                if allowed.contains(&&*name) {
                    continue;
                }
                format!("'{}'", &*name)
            }
            other => format!("a {} key", other.type_name()),
        }));
    }
    Ok(None)
}

/// Refuse a simulation mutation from a host-driven UI view callback.
///
/// Hosts run virtual renderItem between fixed ticks (Web scroll requests), so
/// RNG draws, observations, saves or world edits there would happen on one host
/// and not in replay or on another host.
pub(super) fn ensure_not_view(depth: &std::cell::Cell<usize>, name: &str) -> mlua::Result<()> {
    if depth.get() == 0 {
        return Ok(());
    }
    Err(mlua::Error::RuntimeError(format!(
        "UI_PURE_VIEW: api.{name} changes simulation state and cannot run inside renderItem; do it in Game.update and pass the result to the view"
    )))
}

/// Keep a disabled system's API shape, but make every call say why it failed.
///
/// Removing the table would surface as "attempt to index nil", which tells a
/// game author nothing. A disabled call names the system, the function's full
/// path (`path` is the table's path from `api`) and the switch.
fn disable_if_off(lua: &Lua, systems: &SystemSettings, system: &'static str, table: Table, path: &str) -> mlua::Result<Table> {
    if systems.is_enabled(system) {
        return Ok(table);
    }
    let disabled = lua.create_table()?;
    let entries: Vec<(String, Value)> = table.pairs::<String, Value>().collect::<mlua::Result<_>>()?;
    for (name, value) in entries {
        let member = format!("{path}.{name}");
        if let Value::Table(child) = value {
            disabled.set(name, disable_if_off(lua, systems, system, child, &member)?)?;
            continue;
        }
        let message = namespace::Wording::Short.message(system, &member);
        disabled.set(name, lua.create_function(move |_, _: mlua::MultiValue| Err::<(), _>(mlua::Error::RuntimeError(message.clone())))?)?;
    }
    Ok(disabled)
}

// No backend or binding closures are constructed for a compiled-out capability.
#[allow(dead_code)] // Used only by feature-selected builds.
fn unavailable(lua: &Lua, system: &'static str) -> mlua::Result<Table> {
    let table = lua.create_table()?;
    let meta = lua.create_table()?;
    meta.set("__index", lua.create_function(move |_, _: mlua::MultiValue| {
        Err::<(), _>(mlua::Error::RuntimeError(format!(
            "SYSTEM_NOT_COMPILED: system '{system}' was excluded from this runtime. Enable it in project.unone.json and rebuild the player for that project."
        )))
    })?)?;
    table.set_metatable(Some(meta))?;
    Ok(table)
}
