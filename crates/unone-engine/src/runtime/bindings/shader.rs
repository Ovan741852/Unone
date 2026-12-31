//! `api.shader`: custom shader materials on entities, their uniforms and the
//! textures they sample.
use super::Value;
use super::namespace::{Arg, Namespace, Ungated};
use crate::{ShaderTextureSource, ShaderUniform};

pub(super) fn shader(ns: &Namespace<'_, Ungated>) -> mlua::Result<()> {
    ns.change("setMaterial", |sim, (entity, material): (String, String)| {
        sim.world_mut().set_shader_material(&entity, &material).map_err(mlua::Error::RuntimeError)
    })?;
    ns.change("clearMaterial", |sim, entity: String| {
        sim.world_mut().entities.clear_shader_material(&entity).map_err(mlua::Error::RuntimeError)
    })?;
    ns.change("setUniform", |sim, (material, name, Uniform(value)): (String, String, Uniform)| {
        sim.world_mut().shader_materials.set_uniform(&material, &name, value).map_err(mlua::Error::RuntimeError)
    })?;
    ns.change("setTexture", |sim, (material, sampler, Source(source)): (String, String, Source)| {
        sim.world_mut().set_shader_texture(&material, &sampler, source).map_err(mlua::Error::RuntimeError)
    })
}

/// A uniform value: a finite number or an array of 2, 3 or 4 of them.
struct Uniform(ShaderUniform);

impl Arg for Uniform {
    type Raw = Value;
    fn decode(value: Value) -> mlua::Result<Self> {
        let json = crate::lua::value::lua_value_to_json(value).map_err(mlua::Error::RuntimeError)?;
        let value = serde_json::from_value(json).map_err(|_| {
            mlua::Error::RuntimeError("SHADER_UNIFORM_INVALID: expected a finite number or an array of 2, 3, or 4 finite numbers".into())
        })?;
        Ok(Uniform(value))
    }
}

/// What a sampler reads: nil unbinds; otherwise {asset = "texture://..."},
/// {data = "<api.texture id>"} or {scene = "color" | "depth"}.
struct Source(Option<ShaderTextureSource>);

impl Arg for Source {
    type Raw = Value;
    fn decode(source: Value) -> mlua::Result<Self> {
        let source = match source {
            Value::Nil => None,
            value => {
                let json = crate::lua::value::lua_value_to_json(value).map_err(mlua::Error::RuntimeError)?;
                Some(serde_json::from_value(json).map_err(|_| {
                    mlua::Error::RuntimeError(
                        "SHADER_TEXTURE_INVALID: expected nil, {asset = id}, {data = id} or {scene = \"color\" | \"depth\"}".into(),
                    )
                })?)
            }
        };
        Ok(Source(source))
    }
}
