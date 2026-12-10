//! Typed transient edits (`enact`) applied to candidate Rust-owned runtime state.
//!
//! [`apply_operation`] picks the target from the selector (scene, entity, UI node, effect);
//! each target's function picks the change it supports and rejects the rest. Edits that
//! take more than one call have their own named function.
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::error;
use crate::{Diagnostic, Transform2DData, Vec2};
use crate::{systems::SystemSettings, ui::UiTree, world::World};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Selector {
    Entity { id: String },
    Ui { id: String },
    Scene,
    Effect { handle: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Change {
    SpawnParticle {
        effect: String,
        position: crate::Vec3,
        seed: u64,
    },
    StopParticle {
        handle: String,
    },
    SetParticleDefinition {
        effect: String,
        definition: crate::ParticleDefinition,
    },
    SetTransform3d {
        transform: crate::Transform3DData,
    },
    SetCamera3d {
        camera: crate::Camera3DData,
    },
    SetPosition {
        position: Vec2,
    },
    SetTransform2d {
        transform: Transform2DData,
    },
    SetVelocity {
        velocity: Vec2,
    },
    SetVisible {
        visible: bool,
    },
    PlayAnimation {
        animation: String,
        asset: Option<String>,
        looping: Option<bool>,
        speed: Option<f64>,
    },
    StopAnimation,
    SetText {
        text: String,
    },
    SetRect {
        rect: crate::UiRect,
    },
    SetCamera {
        position: Vec2,
        zoom: f64,
    },
    SpawnEffect {
        asset: String,
        position: Vec2,
        scale: Option<f64>,
        rotation: Option<f64>,
    },
    StopEffect,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct EnactOperation {
    pub selector: Selector,
    pub change: Change,
}

impl Change {
    /// The engine system this change edits, which the project must have enabled.
    fn required_system(&self) -> Option<&'static str> {
        match self {
            Change::SpawnParticle { .. }
            | Change::StopParticle { .. }
            | Change::SetParticleDefinition { .. } => Some("particle"),
            Change::SetCamera3d { .. } => Some("camera3d"),
            Change::PlayAnimation { .. } | Change::StopAnimation => Some("spine"),
            Change::SpawnEffect { .. } | Change::StopEffect => Some("effekseer"),
            Change::SetText { .. } | Change::SetRect { .. } => Some("ui"),
            Change::SetVelocity { .. } => Some("physics2d"),
            Change::SetCamera { .. } => Some("camera2d"),
            _ => None,
        }
    }
}

/// Runs only against candidate Rust state. No Lua callback, I/O or host side effect.
pub(crate) fn apply_operations(
    world: &mut World,
    ui: &mut Option<Arc<UiTree>>,
    systems: &SystemSettings,
    operations: &[EnactOperation],
) -> Result<Vec<Value>, Box<Diagnostic>> {
    if operations.is_empty() || operations.len() > 64 {
        return Err(error(
            "ENACT_INVALID",
            "operations must contain 1..64 entries",
        ));
    }
    let mut results = Vec::new();
    // Operations apply in order; the first rejected one ends the batch, and the caller
    // discards the candidate state the earlier ones already changed.
    for (index, operation) in operations.iter().enumerate() {
        if let Some(system) = operation.change.required_system()
            && !systems.is_enabled(system)
        {
            return Err(error(
                "SYSTEM_DISABLED",
                format!("Operation {index} requires {system}"),
            ));
        }
        let result = apply_operation(world, ui, operation);
        results.push(result.map_err(|detail| {
            let mut diagnostic = error("ENACT_INVALID", format!("Operation {index}: {detail}"));
            diagnostic.facts = json!({"operation_index": index, "selector": operation.selector});
            diagnostic
        })?);
    }
    Ok(results)
}

const UNSUPPORTED: &str = "Selector kind does not support this operation";

/// Applies one operation to the target its selector names. `Ok` is its result: a new
/// handle for spawns, otherwise `{}`. A change the target does not support is rejected.
fn apply_operation(
    world: &mut World,
    ui: &mut Option<Arc<UiTree>>,
    operation: &EnactOperation,
) -> Result<Value, String> {
    let change = &operation.change;
    match &operation.selector {
        Selector::Scene => edit_scene(world, change),
        Selector::Entity { id } => edit_entity(world, id, change).map(|()| json!({})),
        Selector::Ui { id } => edit_ui_node(ui, id, change).map(|()| json!({})),
        Selector::Effect { handle } => match change {
            Change::StopEffect => stop_effect(world, handle).map(|()| json!({})),
            _ => Err(UNSUPPORTED.into()),
        },
    }
}

fn edit_scene(world: &mut World, change: &Change) -> Result<Value, String> {
    match change {
        Change::SpawnParticle {
            effect,
            position,
            seed,
        } => {
            return world
                .particles
                .play(effect, *position, *seed, world.frame, 1.0)
                .map(|handle| json!({"handle":handle}));
        }
        Change::StopParticle { handle } => stop_particle(world, handle)?,
        Change::SetParticleDefinition { effect, definition } => {
            set_particle_definition(world, effect, definition)?
        }
        Change::SetCamera3d { camera } => set_camera3d(&mut world.camera, camera.clone())?,
        Change::SetCamera { position, zoom } => {
            world.camera.set_position2d(*position)?;
            world.camera.set_zoom(*zoom)?;
        }
        Change::SpawnEffect {
            asset,
            position,
            scale,
            rotation,
        } => {
            return world
                .spawn_effect(asset, *position, *scale, *rotation)
                .map(|handle| json!({"handle": handle}));
        }
        _ => return Err(UNSUPPORTED.into()),
    }
    Ok(json!({}))
}

fn edit_entity(world: &mut World, id: &str, change: &Change) -> Result<(), String> {
    match change {
        Change::SetTransform3d { transform } => world.set_transform3d(id, transform.clone())?,
        Change::SetPosition { position } => world.set_position(id, *position)?,
        Change::SetTransform2d { transform } => world.set_transform2d(id, transform.clone())?,
        Change::SetVelocity { velocity } => world.set_velocity(id, *velocity)?,
        Change::SetVisible { visible } => world.set_sprite_visible(id, *visible)?,
        Change::PlayAnimation {
            animation,
            asset,
            looping,
            speed,
        } => world.play_animation(id, animation, asset.clone(), *looping, *speed)?,
        Change::StopAnimation => world.stop_animation(id)?,
        _ => return Err(UNSUPPORTED.into()),
    }
    Ok(())
}

fn stop_particle(world: &mut World, handle: &str) -> Result<(), String> {
    if !world.particles.stop(handle) {
        return Err(format!("Particle instance {handle} not found"));
    }
    Ok(())
}

fn set_particle_definition(
    world: &mut World,
    effect: &str,
    definition: &crate::ParticleDefinition,
) -> Result<(), String> {
    definition.validate()?;
    if effect.trim().is_empty() {
        return Err("Particle ID must not be blank".into());
    }
    crate::Shared::make_mut(&mut world.particles.definitions)
        .insert(effect.to_string(), definition.clone());
    Ok(())
}

fn stop_effect(world: &mut World, handle: &str) -> Result<(), String> {
    if !world.stop_effect(handle)? {
        return Err(format!("Effect '{handle}' does not exist"));
    }
    Ok(())
}

/// Edits one published UI node's text or rect, then rebuilds the tree through the same
/// validation a published tree gets.
fn edit_ui_node(ui: &mut Option<Arc<UiTree>>, id: &str, change: &Change) -> Result<(), String> {
    if !matches!(change, Change::SetText { .. } | Change::SetRect { .. }) {
        return Err(UNSUPPORTED.into());
    }
    let tree = Arc::make_mut(ui.as_mut().ok_or("No UI tree is published")?);
    let node = tree
        .children
        .iter_mut()
        .find_map(|node| node.find_mut(id))
        .ok_or_else(|| format!("UI node '{id}' does not exist"))?;
    match (node, change) {
        (node, Change::SetText { text: value }) => {
            let text = node
                .text_mut()
                .ok_or_else(|| format!("UI node '{id}' does not expose editable text"))?;
            *text = value.clone();
        }
        (node, Change::SetRect { rect: value }) => *node.rect_mut() = *value,
        _ => unreachable!("UI change arm is guarded above"),
    }
    // Keep the viewport the tree was laid out for; `from_json` would assume 16:9.
    let aspect = tree.viewport_aspect;
    *tree = UiTree::from_json_for_viewport(serde_json::to_value(&*tree).map_err(|e| e.to_string())?, aspect)?;
    Ok(())
}

/// Sets the perspective camera after the validation a scene's camera3d gets,
/// rather than a second set of FOV rules.
fn set_camera3d(
    camera: &mut crate::world::CameraState,
    camera3d: crate::Camera3DData,
) -> Result<(), String> {
    crate::scene::validate_typed_scene(&crate::SceneFile {
        camera3d: Some(camera3d.clone()),
        ..crate::SceneFile::default()
    })
    .map_err(|diagnostic| diagnostic.explanation.clone())?;
    camera.set_perspective(camera3d)
}
