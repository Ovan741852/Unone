//! The asset ids the main scene names statically, and the limits of that scan.

use std::{collections::BTreeSet, fs};

use serde::Serialize;

use super::project_path_from_path;
use crate::{
    diagnostics::Diagnostic,
    project::ProjectPaths,
    scene::{parse_scene_file, scene_read_failed},
    shader::ShaderTextureSource,
    world::SceneFile,
};

#[derive(Debug, Clone, Serialize)]
pub struct AssetReference {
    pub id: String,
    pub entity: String,
    pub component: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct StaticReferenceScope {
    pub roots_inspected: Vec<String>,
    pub components_inspected: Vec<String>,
    pub dynamic_luau_assets_included: bool,
    pub limitations: Vec<String>,
}

fn read_main_scene(paths: &ProjectPaths) -> Result<Option<SceneFile>, Box<Diagnostic>> {
    let Some(scene_path) = paths.main_scene.as_deref() else {
        return Ok(None);
    };
    let scene_path = project_path_from_path(&paths.root, scene_path, "main scene")?;
    let text = fs::read_to_string(&scene_path).map_err(|error| scene_read_failed(&scene_path, error))?;
    parse_scene_file(&text, &scene_path).map(Some)
}

/// The textures the main scene's shader materials sample.
pub(super) fn read_shader_images(paths: &ProjectPaths) -> Result<BTreeSet<String>, Box<Diagnostic>> {
    let materials = read_main_scene(paths)?.map(|scene| scene.shader_materials).unwrap_or_default();
    Ok(materials
        .into_values()
        .flat_map(|material| material.samplers.into_values())
        .filter_map(|sampler| match sampler.source {
            Some(ShaderTextureSource::Asset(id)) => Some(id),
            _ => None,
        })
        .collect())
}

pub(crate) fn read_scene_references(paths: &ProjectPaths) -> Result<Vec<AssetReference>, Box<Diagnostic>> {
    let Some(scene) = read_main_scene(paths)? else {
        return Ok(Vec::new());
    };
    let mut references = Vec::new();
    for entity in scene.entities {
        if let Some(sprite) = entity.sprite {
            references.push(AssetReference { id: sprite.asset, entity: entity.id.clone(), component: "sprite".to_string() });
        }
        if let Some(mesh3d) = entity.mesh3d {
            references.push(AssetReference { id: mesh3d.asset, entity: entity.id.clone(), component: "mesh3d".to_string() });
        }
        if let Some(animation) = entity.animation {
            references.push(AssetReference { id: animation.asset, entity: entity.id, component: "animation".to_string() });
        }
    }
    // Image particles name their texture in the scene's particle_effects, so they are static references too.
    for (effect, definition) in &scene.particle_effects {
        for emitter in &definition.emitters {
            if let Some(texture) = &emitter.texture {
                references.push(AssetReference {
                    id: texture.clone(),
                    entity: format!("particle:{effect}/{}", emitter.id),
                    component: "particle_texture".to_string(),
                });
            }
        }
    }
    Ok(references)
}

pub(super) fn static_reference_scope(paths: &ProjectPaths) -> StaticReferenceScope {
    let mut roots_inspected = vec!["project.unone.json".to_string()];
    if paths.main_scene.is_some() {
        roots_inspected.push("main_scene".to_string());
    }
    if paths.asset_manifest.is_some() {
        roots_inspected.push("asset_manifest".to_string());
    }
    if paths.bundle_manifest.is_some() {
        roots_inspected.push("bundle_manifest".to_string());
    }
    StaticReferenceScope {
        roots_inspected,
        components_inspected: vec!["sprite".to_string(), "mesh3d".to_string(), "animation".to_string(), "particle_texture".to_string()],
        dynamic_luau_assets_included: false,
        limitations: vec![
            "Only main_scene static references are inspected.".to_string(),
            "Assets created or selected dynamically by Luau are not discoverable here.".to_string(),
            "Effect assets are spawned from Luau, so they are never a static scene reference.".to_string(),
        ],
    }
}
