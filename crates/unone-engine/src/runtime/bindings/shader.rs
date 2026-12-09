//! `api.shader`: custom shader materials on entities, their uniforms and the
//! textures they sample.
use super::namespace::{Arg, Namespace, Ungated};
use super::Value;
use crate::{ShaderTextureSource, ShaderUniform};

pub(super) fn shader(ns: &Namespace<'_, Ungated>) -> mlua::Result<()> {
    // None of these has ever refused inside a UI view.
    ns.change_allowed_in_view("setMaterial", |sim, (entity, material): (String, String)| {
        sim.world_mut().set_shader_material(&entity, &material).map_err(mlua::Error::RuntimeError)
    })?;
    ns.change_allowed_in_view("clearMaterial", |sim, entity: String| {
        sim.world_mut().clear_shader_material(&entity).map_err(mlua::Error::RuntimeError)
    })?;
    ns.change_allowed_in_view("setUniform", |sim, (material, name, Uniform(value)): (String, String, Uniform)| {
        sim.world_mut().set_shader_uniform(&material, &name, value).map_err(mlua::Error::RuntimeError)
    })?;
    ns.change_allowed_in_view("setTexture", |sim, (material, sampler, Source(source)): (String, String, Source)| {
        sim.world_mut().set_shader_texture(&material, &sampler, source).map_err(mlua::Error::RuntimeError)
    })
}

/// A uniform value: a finite number or an array of 2, 3 or 4 of them.
struct Uniform(ShaderUniform);

impl Arg for Uniform {
    type Raw = Value;
    fn decode(value: Value) -> mlua::Result<Self> {
        let json = super::value::lua_value_to_json(value).map_err(mlua::Error::RuntimeError)?;
        let value = serde_json::from_value(json).map_err(|_| mlua::Error::RuntimeError("SHADER_UNIFORM_INVALID: expected a finite number or an array of 2, 3, or 4 finite numbers".into()))?;
        Ok(Uniform(value))
    }
}

/// What a sampler reads: nil unbinds; otherwise {asset = "texture://..."} or
/// {data = "<api.texture id>"}.
struct Source(Option<ShaderTextureSource>);

impl Arg for Source {
    type Raw = Value;
    fn decode(source: Value) -> mlua::Result<Self> {
        let source = match source {
            Value::Nil => None,
            value => {
                let json = super::value::lua_value_to_json(value).map_err(mlua::Error::RuntimeError)?;
                Some(serde_json::from_value(json).map_err(|_| mlua::Error::RuntimeError(
                    "SHADER_TEXTURE_INVALID: expected nil, {asset = id} or {data = id}".into()))?)
            }
        };
        Ok(Source(source))
    }
}
