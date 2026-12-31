//! Shader materials: their uniforms and the textures they sample.

use std::collections::BTreeMap;

use super::DataTextures;
use crate::{
    ShaderMaterialDefinition, Shared,
    geometry3d::Geometry3DMaterial,
    shader::{ShaderAttribute, ShaderSamplerType, ShaderTextureSource, ShaderUniform, sprite_material},
};

/// What the scene declares, as the game last set it. Shared with every
/// WorldSnapshot; a uniform or sampler change copies it.
#[derive(Debug, Clone, Default)]
pub(crate) struct ShaderMaterials(Shared<BTreeMap<String, ShaderMaterialDefinition>>);

impl ShaderMaterials {
    /// The materials a checked scene declares.
    pub(super) fn of_scene(materials: BTreeMap<String, ShaderMaterialDefinition>) -> Self {
        Self(Shared::new(materials))
    }

    #[cfg(test)]
    pub(crate) fn declare(&mut self, id: &str, material: ShaderMaterialDefinition) {
        Shared::make_mut(&mut self.0).insert(id.into(), material);
    }

    pub(crate) fn shared(&self) -> Shared<BTreeMap<String, ShaderMaterialDefinition>> {
        self.0.clone()
    }

    pub(crate) fn get(&self, id: &str) -> Option<&ShaderMaterialDefinition> {
        self.0.get(id)
    }

    /// The material `id`, when a sprite can use it.
    pub(crate) fn for_sprite(&self, id: &str) -> Result<&ShaderMaterialDefinition, String> {
        sprite_material(&self.0, id)
    }

    /// The attributes a mesh material's shader adds to each vertex (none without a shader).
    pub(super) fn mesh_attributes(&self, material: &Geometry3DMaterial) -> Result<&[ShaderAttribute], String> {
        let Some(shader) = &material.shader else { return Ok(&[]) };
        let declared = self.0.get(shader);
        Ok(&declared.ok_or_else(|| format!("SHADER_MATERIAL_UNKNOWN: '{shader}' is not declared in scene.shader_materials"))?.attributes)
    }

    /// Bytes per vertex of a mesh drawn with `material`.
    pub(crate) fn mesh_vertex_bytes(&self, material: &Geometry3DMaterial) -> Result<usize, String> {
        let attributes = self.mesh_attributes(material)?;
        Ok(material.layout(attributes.iter().map(|a| usize::from(a.size)).sum()).0)
    }

    /// The material and sampler that read data texture `id`, if one does.
    pub(super) fn reader_of(&self, id: &str) -> Option<(&str, &str)> {
        self.0.iter().find_map(|(material, declared)| {
            let reads = |source: &Option<ShaderTextureSource>| matches!(source, Some(ShaderTextureSource::Data(bound)) if bound == id);
            declared.samplers.iter().find(|(_, sampler)| reads(&sampler.source)).map(|(sampler, _)| (material.as_str(), sampler.as_str()))
        })
    }

    pub(crate) fn set_uniform(&mut self, material: &str, name: &str, value: ShaderUniform) -> Result<(), String> {
        if !value.valid() {
            return Err("SHADER_UNIFORM_INVALID: values must be finite f32-compatible numbers".into());
        }
        let definition = self.0.get(material).ok_or_else(|| format!("SHADER_MATERIAL_UNKNOWN: '{material}'"))?;
        let current =
            definition.uniforms.get(name).ok_or_else(|| format!("SHADER_UNIFORM_UNKNOWN: '{material}.{name}' is not declared"))?;
        if !current.same_type(&value) {
            return Err(format!("SHADER_UNIFORM_TYPE: '{material}.{name}' must retain its declared scalar/vector width"));
        }
        // Setting what is there already leaves the snapshots their shared copy.
        if *current != value {
            let changed = Shared::make_mut(&mut self.0).get_mut(material).and_then(|definition| definition.uniforms.get_mut(name));
            *changed.expect("checked above") = value;
        }
        Ok(())
    }

    /// Binds (or with `None` unbinds) what a declared sampler reads. A data
    /// texture must exist and match the sampler's type.
    pub(crate) fn bind(
        &mut self,
        material: &str,
        sampler: &str,
        source: Option<ShaderTextureSource>,
        textures: &DataTextures,
    ) -> Result<(), String> {
        let definition = self.0.get(material).ok_or_else(|| format!("SHADER_MATERIAL_UNKNOWN: '{material}'"))?;
        let declared =
            definition.samplers.get(sampler).ok_or_else(|| format!("SHADER_SAMPLER_UNKNOWN: '{material}.{sampler}' is not declared"))?;
        match &source {
            None => {}
            Some(ShaderTextureSource::Data(id)) => {
                let texture = textures.all().get(id).ok_or_else(|| format!("DATA_TEXTURE_MISSING: {id}"))?;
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
            Some(ShaderTextureSource::Scene(_)) if declared.kind != ShaderSamplerType::Float => {
                return Err(format!("SHADER_TEXTURE_TYPE: '{material}.{sampler}' needs a float sampler for the scene"));
            }
            Some(ShaderTextureSource::Asset(_) | ShaderTextureSource::Scene(_)) => {}
        }
        crate::Shared::make_mut(&mut self.0)
            .get_mut(material)
            .expect("checked above")
            .samplers
            .get_mut(sampler)
            .expect("checked above")
            .source = source;
        Ok(())
    }
}
