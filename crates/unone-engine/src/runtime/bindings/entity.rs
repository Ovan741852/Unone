//! `api.entity`: spawning entities, their transforms, velocity and sprites.
use super::namespace::{Arg, Namespace, Ungated, Xy, Xyz, field, only_keys, within};
use super::{Lua, Table, Value};
use crate::lua::value::lua_value_to_json;
use crate::scene::{SpriteAnimationData, SpriteData};
use crate::values::{Transform2DData, Transform3DData};
use mlua::IntoLua;

pub(super) fn entity(ns: &Namespace<'_, Ungated>) -> mlua::Result<()> {
    ns.change("spawn", |sim, (name, components): (String, Option<Components>)| match components {
        None => Ok(sim.world_mut().entities.spawn(&name)),
        Some(Components(components)) => sim.world_mut().spawn_with(&name, components).map_err(mlua::Error::RuntimeError),
    })?;
    ns.read("getPosition", |sim, id: String| {
        let transform = sim.world().entities.transform2d(&id).map_err(mlua::Error::RuntimeError)?;
        Ok(Xy(transform.position))
    })?;
    ns.change("setPosition", |sim, (id, Xy(position)): (String, Xy)| {
        sim.world_mut().entities.set_position(&id, position).map_err(mlua::Error::RuntimeError)
    })?;
    ns.read("getTransform2D", |sim, id: String| sim.world().entities.transform2d(&id).map(Transform2d).map_err(mlua::Error::RuntimeError))?;
    ns.change("setTransform2D", |sim, (id, Transform2d(transform)): (String, Transform2d)| {
        sim.world_mut().entities.set_transform2d(&id, transform).map_err(mlua::Error::RuntimeError)
    })?;
    ns.read("getTransform3D", |sim, id: String| sim.world().entities.transform3d(&id).map(Transform3d).map_err(mlua::Error::RuntimeError))?;
    ns.change("setTransform3D", |sim, (id, Transform3d(transform)): (String, Transform3d)| {
        sim.world_mut().set_transform3d(&id, transform).map_err(mlua::Error::RuntimeError)
    })?;
    ns.read("getVelocity", |sim, id: String| sim.world().entities.velocity(&id).map(Xy).map_err(mlua::Error::RuntimeError))?;
    ns.change("setVelocity", |sim, (id, Xy(velocity)): (String, Xy)| {
        sim.world_mut().entities.set_velocity(&id, velocity).map_err(mlua::Error::RuntimeError)
    })?;
    ns.change("despawn", |sim, id: String| sim.world_mut().despawn(&id).map_err(mlua::Error::RuntimeError))?;
    ns.change("setSpriteVisible", |sim, (id, visible): (String, bool)| {
        sim.world_mut().entities.set_sprite_visible(&id, visible).map_err(mlua::Error::RuntimeError)
    })?;
    ns.change("setSprite", |sim, (id, sprite): (String, Option<Sprite>)| {
        sim.world_mut().entities.set_sprite(&id, sprite.map(|Sprite(sprite)| sprite)).map_err(mlua::Error::RuntimeError)
    })?;
    ns.change("setSpriteFrame", |sim, (id, frame): (String, f64)| {
        if frame.fract() != 0.0 || !(0.0..=f64::from(u32::MAX)).contains(&frame) {
            return Err(mlua::Error::RuntimeError(format!(
                "SPRITE_FRAME_INVALID: frame must be a whole sheet cell number from 0, got {frame}"
            )));
        }
        sim.world_mut().entities.set_sprite_frame(&id, frame as u32).map_err(mlua::Error::RuntimeError)
    })?;
    ns.change("playSpriteAnimation", |sim, (id, Clip(clip)): (String, Clip)| {
        let mut world = sim.world_mut();
        let shown = world.clock.first_shown();
        world.entities.play_sprite_animation(&id, clip, shown).map_err(mlua::Error::RuntimeError)
    })?;
    ns.read("getSpriteFrame", |sim, id: String| {
        let world = sim.world();
        world.entities.sprite_frame(&id, world.clock.frame()).map_err(mlua::Error::RuntimeError)
    })
}

/// The components `spawn` starts an entity with, as JSON.
struct Components(serde_json::Value);

impl Arg for Components {
    type Raw = Value;
    fn decode(components: Value) -> mlua::Result<Self> {
        lua_value_to_json(components).map(Components).map_err(mlua::Error::RuntimeError)
    }
}

/// A 2D transform. As an argument it refuses any key but `position`,
/// `rotation` and `scale`, reads the `position` and `scale` tables, then
/// position x and y, `rotation`, then scale x and y.
struct Transform2d(Transform2DData);

impl Arg for Transform2d {
    type Raw = Table;
    fn decode(value: Table) -> mlua::Result<Self> {
        only_keys(&value, &["position", "rotation", "scale"])?;
        let position: Table = field(&value, "position")?;
        let scale: Table = field(&value, "scale")?;
        let Xy(position) = within("position", Xy::decode(position))?;
        let rotation = field(&value, "rotation")?;
        let Xy(scale) = within("scale", Xy::decode(scale))?;
        Ok(Transform2d(Transform2DData { position, rotation, scale }))
    }
}

impl IntoLua for Transform2d {
    fn into_lua(self, lua: &Lua) -> mlua::Result<Value> {
        let result = lua.create_table()?;
        let position = Xy(self.0.position).into_lua(lua)?;
        let scale = Xy(self.0.scale).into_lua(lua)?;
        result.set("position", position)?;
        result.set("rotation", self.0.rotation)?;
        result.set("scale", scale)?;
        Ok(Value::Table(result))
    }
}

/// A 3D transform. As an argument it refuses any key but `position`,
/// `rotation` and `scale`, reads those tables, then x, y and z of each in
/// that order.
struct Transform3d(Transform3DData);

impl Arg for Transform3d {
    type Raw = Table;
    fn decode(value: Table) -> mlua::Result<Self> {
        only_keys(&value, &["position", "rotation", "scale"])?;
        let position: Table = field(&value, "position")?;
        let rotation: Table = field(&value, "rotation")?;
        let scale: Table = field(&value, "scale")?;
        let Xyz(position) = within("position", Xyz::decode(position))?;
        let Xyz(rotation) = within("rotation", Xyz::decode(rotation))?;
        let Xyz(scale) = within("scale", Xyz::decode(scale))?;
        Ok(Transform3d(Transform3DData { position, rotation, scale }))
    }
}

impl IntoLua for Transform3d {
    fn into_lua(self, lua: &Lua) -> mlua::Result<Value> {
        let result = lua.create_table()?;
        let position = Xyz(self.0.position).into_lua(lua)?;
        let rotation = Xyz(self.0.rotation).into_lua(lua)?;
        let scale = Xyz(self.0.scale).into_lua(lua)?;
        result.set("position", position)?;
        result.set("rotation", rotation)?;
        result.set("scale", scale)?;
        Ok(Value::Table(result))
    }
}

/// The sprite of `setSprite`; a missing one removes it.
struct Sprite(SpriteData);

impl Arg for Sprite {
    type Raw = Value;
    fn decode(sprite: Value) -> mlua::Result<Self> {
        let value = lua_value_to_json(sprite).map_err(mlua::Error::RuntimeError)?;
        serde_json::from_value::<SpriteData>(value)
            .map(Sprite)
            .map_err(|error| mlua::Error::RuntimeError(format!("ENTITY_SPRITE_INVALID: {error}")))
    }
}

/// The clip of `playSpriteAnimation`.
struct Clip(SpriteAnimationData);

impl Arg for Clip {
    type Raw = Value;
    fn decode(clip: Value) -> mlua::Result<Self> {
        sprite_clip(clip).map(Clip)
    }
}

/// Read a clip straight from its Lua table. Games are told to call
/// playSpriteAnimation every update for their current state, and a JSON round
/// trip there cost about 1 µs per call.
fn sprite_clip(clip: mlua::Value) -> mlua::Result<SpriteAnimationData> {
    let invalid = |detail: String| {
        mlua::Error::RuntimeError(format!("SPRITE_ANIMATION_INVALID: expected {{frames={{0,1,...}}, fps=12, loop=true}}: {detail}"))
    };
    let mlua::Value::Table(clip) = clip else {
        return Err(invalid(format!("got a {}", clip.type_name())));
    };
    // One walk collects the known fields; a misspelled one stops it and is
    // reported with the shared OPTION_UNKNOWN_FIELD wording.
    let (mut list, mut fps, mut looping, mut misspelled) = (None, None, true, false);
    for pair in clip.pairs::<mlua::Value, mlua::Value>() {
        let (key, value) = pair?;
        let mlua::Value::String(name) = &key else {
            misspelled = true;
            break;
        };
        let name = name.as_bytes();
        match (&*name, value) {
            (b"frames", mlua::Value::Table(cells)) => list = Some(cells),
            (b"fps", mlua::Value::Number(value)) => fps = Some(value),
            (b"fps", mlua::Value::Integer(value)) => fps = Some(value as f64),
            (b"loop", mlua::Value::Boolean(value)) => looping = value,
            (b"frames" | b"fps" | b"loop", other) => {
                return Err(invalid(format!("{} must not be a {}", String::from_utf8_lossy(&name), other.type_name())));
            }
            _ => {
                misspelled = true;
                break;
            }
        }
    }
    if misspelled {
        super::reject_unknown_keys(&clip, &["frames", "fps", "loop"], "entity.playSpriteAnimation clip")?;
    }
    let list = list.ok_or_else(|| invalid("missing field `frames` (a list of sheet cells)".into()))?;
    let fps = fps.ok_or_else(|| invalid("missing field `fps`".into()))?;
    let mut frames = Vec::with_capacity(list.raw_len());
    for cell in list.sequence_values::<mlua::Value>() {
        frames.push(match cell? {
            mlua::Value::Integer(cell) if u32::try_from(cell).is_ok() => cell as u32,
            mlua::Value::Number(cell) if cell.fract() == 0.0 && (0.0..=f64::from(u32::MAX)).contains(&cell) => cell as u32,
            other => return Err(invalid(format!("frames must be whole sheet cell numbers from 0, got {other:?}"))),
        });
    }
    Ok(SpriteAnimationData { frames, fps, looping })
}
