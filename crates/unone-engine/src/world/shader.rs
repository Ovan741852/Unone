//! Shader materials in the world: which one a sprite uses, and the uniforms
//! and textures a game sets.

use super::World;
use crate::shader::{ShaderSamplerType, ShaderTextureSource, ShaderUniform, sprite_material};

impl World {
    pub(crate) fn set_shader_material(&mut self, entity: &str, material: &str) -> Result<(), String> {
        sprite_material(&self.shader_materials, material)?;
        let target = self.entities.get_mut(entity).ok_or_else(|| format!("ENTITY_UNKNOWN: '{entity}'"))?;
        if target.sprite.is_none() {
            return Err(format!("SHADER_TARGET_UNSUPPORTED: '{entity}' must have a 2D sprite"));
        }
        target.shader_material = Some(material.into());
        target.sprite_uniforms.clear();
        target.sprite_appearance = None;
        Ok(())
    }

    pub(crate) fn clear_shader_material(&mut self, entity: &str) -> Result<(), String> {
        let target = self.entities.get_mut(entity).ok_or_else(|| format!("ENTITY_UNKNOWN: '{entity}'"))?;
        target.shader_material = None;
        target.sprite_uniforms.clear();
        target.sprite_appearance = None;
        Ok(())
    }

    pub(crate) fn set_shader_uniform(&mut self, material: &str, name: &str, value: ShaderUniform) -> Result<(), String> {
        if !value.valid() {
            return Err("SHADER_UNIFORM_INVALID: values must be finite f32-compatible numbers".into());
        }
        let definition = crate::Shared::make_mut(&mut self.shader_materials)
            .get_mut(material)
            .ok_or_else(|| format!("SHADER_MATERIAL_UNKNOWN: '{material}'"))?;
        let current =
            definition.uniforms.get_mut(name).ok_or_else(|| format!("SHADER_UNIFORM_UNKNOWN: '{material}.{name}' is not declared"))?;
        if !current.same_type(&value) {
            return Err(format!("SHADER_UNIFORM_TYPE: '{material}.{name}' must retain its declared scalar/vector width"));
        }
        *current = value;
        Ok(())
    }

    /// Binds (or with `None` unbinds) what a declared sampler reads. A data
    /// texture must exist and match the sampler's type.
    pub(crate) fn set_shader_texture(&mut self, material: &str, sampler: &str, source: Option<ShaderTextureSource>) -> Result<(), String> {
        let definition = self.shader_materials.get(material).ok_or_else(|| format!("SHADER_MATERIAL_UNKNOWN: '{material}'"))?;
        let declared =
            definition.samplers.get(sampler).ok_or_else(|| format!("SHADER_SAMPLER_UNKNOWN: '{material}.{sampler}' is not declared"))?;
        match &source {
            None => {}
            Some(ShaderTextureSource::Data(id)) => {
                let texture = self.data_textures.get(id).ok_or_else(|| format!("DATA_TEXTURE_MISSING: {id}"))?;
                if texture.format.integer() != (declared.kind == ShaderSamplerType::Int) {
                    return Err(format!(
                        "SHADER_TEXTURE_TYPE: '{material}.{sampler}' reads {:?} texels; '{id}' is {:?}",
                        declared.kind, texture.format
                    ));
                }
            }
            Some(ShaderTextureSource::Asset(asset))
                if declared.kind != ShaderSamplerType::Float || asset.is_empty() || asset.len() > 256 =>
            {
                return Err(format!(
                    "SHADER_TEXTURE_TYPE: '{material}.{sampler}' needs a float sampler and a 1..256 byte asset ID for an asset"
                ));
            }
            Some(ShaderTextureSource::Asset(_)) => {}
        }
        crate::Shared::make_mut(&mut self.shader_materials)
            .get_mut(material)
            .expect("checked above")
            .samplers
            .get_mut(sampler)
            .expect("checked above")
            .source = source;
        Ok(())
    }
}
