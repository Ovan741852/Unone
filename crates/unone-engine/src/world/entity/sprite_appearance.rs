//! Validate the complete appearance before changing any entity field.
use super::super::ShaderMaterials;
use super::{Entities, SpriteAnimationState};
use crate::{
    ShaderUniform, SpriteAppearance, SpriteAppearanceMetadata, SpriteData,
    values::{Transform2DData, validate_transform2d},
};
use std::collections::BTreeMap;

pub(crate) struct AppliedAppearance {
    transform: Transform2DData,
    sprite: SpriteData,
    material: Option<String>,
    uniforms: BTreeMap<String, ShaderUniform>,
}

/// Everything an appearance replaces of an entity.
#[derive(Debug, Clone)]
pub(crate) struct Look {
    place: Transform2DData,
    sprite: Option<SpriteData>,
    material: Option<String>,
    uniforms: BTreeMap<String, ShaderUniform>,
    metadata: Option<SpriteAppearanceMetadata>,
    animation: Option<SpriteAnimationState>,
}

impl Entities {
    pub(crate) fn validate_sprite_appearance(
        &self,
        id: &str,
        asset: &str,
        material: Option<&str>,
        appearance: &SpriteAppearance,
        shaders: &ShaderMaterials,
    ) -> Result<AppliedAppearance, String> {
        validate_transform2d(
            appearance.transform.position,
            appearance.transform.rotation,
            appearance.transform.scale,
            "Sprite appearance transform",
        )
        .map_err(|d| d.explanation.clone())?;
        let entity = self.get(id).ok_or_else(|| format!("ENTITY_UNKNOWN: '{id}'"))?;
        if entity.transform3d.is_some() {
            return Err(format!("ENTITY_DIMENSION_MISMATCH: '{id}' has Transform3D"));
        }
        let sprite = SpriteData {
            asset: asset.into(),
            size: appearance.size,
            visible: appearance.visible,
            layer: appearance.layer,
            sheet: appearance.sheet,
            frame: appearance.frame,
            opacity: appearance.opacity,
            flip_x: appearance.flip_x,
            order: appearance.order,
        };
        if !crate::scene::sprite_size_valid(&sprite) {
            return Err("SPRITE_APPEARANCE_INVALID: size must be finite and positive".into());
        }
        if let Some(error) = crate::scene::sprite_frame_problem(&sprite) {
            return Err(format!("SPRITE_APPEARANCE_INVALID: {error}"));
        }
        let mut uniforms = match material {
            Some(id) => shaders.for_sprite(id)?.uniforms.clone(),
            None => BTreeMap::new(),
        };
        if appearance.uniforms.len() > crate::shader::MAX_SHADER_UNIFORMS {
            return Err("SHADER_UNIFORM_INVALID: at most 32 instance uniforms".into());
        }
        for (name, value) in &appearance.uniforms {
            let declared =
                uniforms.get(name).ok_or_else(|| format!("SHADER_UNIFORM_UNKNOWN: '{name}' is not declared by the prepared material"))?;
            if !value.valid() {
                return Err(format!("SHADER_UNIFORM_INVALID: '{name}' must be finite and f32-compatible"));
            }
            if !declared.same_type(value) {
                return Err(format!("SHADER_UNIFORM_TYPE: '{name}' must retain its declared width"));
            }
            uniforms.insert(name.clone(), value.clone());
        }
        Ok(AppliedAppearance { transform: appearance.transform.clone(), sprite, material: material.map(str::to_owned), uniforms })
    }

    pub(crate) fn matches_sprite_appearance(&self, id: &str, desired: &AppliedAppearance) -> bool {
        let e = self.get(id).expect("validated appearance entity");
        e.transform == desired.transform.position
            && e.rotation == desired.transform.rotation
            && e.scale == desired.transform.scale
            && e.sprite.as_ref() == Some(&desired.sprite)
            && e.shader_material == desired.material
            && e.sprite_uniforms == desired.uniforms
            && e.sprite_animation.is_none()
    }

    pub(crate) fn apply_sprite_appearance(&mut self, id: &str, desired: AppliedAppearance, metadata: SpriteAppearanceMetadata) {
        let e = self.get_mut(id).expect("validated appearance entity");
        e.transform = desired.transform.position;
        e.rotation = desired.transform.rotation;
        e.scale = desired.transform.scale;
        e.sprite = Some(desired.sprite);
        e.shader_material = desired.material;
        e.sprite_uniforms = desired.uniforms;
        e.sprite_appearance = Some(metadata);
        e.sprite_animation = None;
    }

    /// How an entity looks now, for [`Entities::restore_look`].
    pub(crate) fn look(&self, id: &str) -> Option<Look> {
        self.get(id).map(|e| Look {
            place: Transform2DData { position: e.transform, rotation: e.rotation, scale: e.scale },
            sprite: e.sprite.clone(),
            material: e.shader_material.clone(),
            uniforms: e.sprite_uniforms.clone(),
            metadata: e.sprite_appearance.clone(),
            animation: e.sprite_animation.clone(),
        })
    }

    /// Takes back every appearance applied since `look`, if the entity is still there.
    pub(crate) fn restore_look(&mut self, id: &str, look: Look) {
        let Some(e) = self.get_mut(id) else { return };
        e.transform = look.place.position;
        e.rotation = look.place.rotation;
        e.scale = look.place.scale;
        e.sprite = look.sprite;
        e.shader_material = look.material;
        e.sprite_uniforms = look.uniforms;
        e.sprite_appearance = look.metadata;
        e.sprite_animation = look.animation;
    }
}
