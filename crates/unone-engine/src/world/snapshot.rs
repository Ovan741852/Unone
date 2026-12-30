//! What one frame's observation holds. Recorded games compare the digest of
//! its serialized form byte for byte, so a new observed value follows rules
//! the compiler does not check:
//!
//! - Field order is the serialized order. Add a field at the end of its
//!   struct; `WorldSnapshot` keeps large static data first for prefix hashing.
//! - Skip the field while it holds its default (`skip_serializing_if`), so
//!   recordings made before it existed keep their digests.
//! - Round every number with `quantize_observation` (or `quantize_vec2`,
//!   `quantize_vec3`) in the owning part's `observed`. The world test
//!   `observed_numbers_are_rounded_except_the_listed_raw_ones` fails for a
//!   number it feeds that is not rounded; feed it the new number too.
//!
//! Shown as they are, so rounding them now would change digests: the 3D
//! camera's curvature (small coefficients matter), rect and handedness;
//! sprite data except the animated frame; sprite uniforms; 3D physics (f32
//! values from a solver built for cross-platform determinism); audio pan;
//! `time_seconds` (frame / 60); and data a scene or script sets and the world
//! only stores (lighting, materials, render pipeline, geometry, textures,
//! instances, projected data).

use std::collections::BTreeMap;

use serde::Serialize;

use crate::{
    audio::{AudioEvent, AudioLoop, AudioMix},
    scene::{Camera2DData, Camera3DData, Mesh3DData, RigidBodyType, SpriteData},
    ui::{UI_DESIGN_HEIGHT, UI_DESIGN_WIDTH, UiTree},
    values::{Transform3DData, Vec2},
};

use super::{Contact, EffectInstance, World};

#[derive(Debug, Clone, Serialize)]
pub struct EntitySnapshot {
    pub id: String,
    pub name: String,
    pub transform: Vec2,
    pub rotation: f64,
    pub scale: Vec2,
    pub transform3d: Option<Transform3DData>,
    pub sprite: Option<SpriteData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shader_material: Option<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub sprite_uniforms: BTreeMap<String, crate::ShaderUniform>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sprite_appearance: Option<crate::SpriteAppearanceMetadata>,
    pub mesh3d: Option<Mesh3DData>,
    pub rigidbody: Option<RigidBodySnapshot>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub animation: Option<AnimationSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AnimationSnapshot {
    pub asset: String,
    pub animation: String,
    #[serde(rename = "loop")]
    pub looping: bool,
    pub speed: f64,
    pub started_frame: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct RigidBodySnapshot {
    pub body_type: RigidBodyType,
    pub mass: f64,
    pub radius: f64,
    pub velocity: Vec2,
    pub restitution: f64,
}

fn shared_map_is_empty<T>(map: &crate::Shared<BTreeMap<String, T>>) -> bool {
    map.is_empty()
}

#[derive(Debug, Clone, Serialize)]
pub struct WorldSnapshot {
    // Static immutable artwork precedes receipt/application/frame metadata so
    // exact-byte prefix hashing can reuse it during pointer/input changes.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub ui_image_batches: BTreeMap<String, crate::UiImageBatchResource>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub physical_input_receipt: Option<crate::PhysicalReceipt>,
    #[serde(skip_serializing_if = "crate::ApplicationState::is_default")]
    pub application: crate::ApplicationState,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub projected_geometry: BTreeMap<String, crate::ProjectedBatch>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub projected_frame: Option<crate::ProjectedFrame>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub projected_viewport: Option<crate::ProjectedViewport>,
    #[serde(skip_serializing_if = "crate::projected::is_visible")]
    pub projected_world_visible: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spatial: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub heightfields: BTreeMap<String, crate::Heightfield>,
    /// Runtime world-space meshes, complete in canonical form.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub geometry3d: BTreeMap<String, crate::Geometry3D>,
    /// Placement of each runtime mesh, apart from its content.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub geometry3d_placements: BTreeMap<String, crate::Geometry3DPlacement>,
    /// Packed copies of runtime meshes (`geometry3d.setInstances`) by count and revision; their bytes travel on the wire.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub geometry3d_instances: BTreeMap<String, crate::Geometry3DInstances>,
    /// Runtime data textures by shape and revision; texels travel on the wire.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub data_textures: BTreeMap<String, crate::DataTexture>,
    #[serde(default, skip_serializing_if = "shared_map_is_empty")]
    pub shader_materials: crate::Shared<BTreeMap<String, crate::ShaderMaterialDefinition>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jobs: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub instances3d: BTreeMap<String, crate::instances3d::InstanceBatch3D>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub physics3d: Option<crate::rigid3d::Snapshot3D>,
    /// The world's particle registry, shared with the world (not copied per snapshot) until a scene load or a
    /// developer patch replaces it; `Shared::ptr_eq` means the same definitions. Like `shader_materials` it
    /// keeps its JSON, so an unchanged registry is not encoded again.
    #[serde(default, skip_serializing_if = "shared_map_is_empty")]
    pub particle_effects: crate::Shared<BTreeMap<String, crate::ParticleDefinition>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub particles: Vec<crate::ParticleSnapshot>,
    /// The scene's effect kinds, shared with the world like the particle registry.
    #[serde(default, skip_serializing_if = "shared_map_is_empty")]
    pub fx_kinds: crate::Shared<BTreeMap<String, crate::FxKind>>,
    /// Effect clocks and, per kind, how many pieces live and a hash of their inputs. The pieces themselves reach the
    /// official Web player as rows of numbers, not here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fx: Option<crate::fx::FxObservation>,
    /// What the official Web player draws effects from; never in observations or their digest.
    #[serde(skip)]
    pub fx_draw: Option<crate::fx::FxDraw>,
    pub frame: u64,
    pub time_seconds: f64,
    pub camera: Camera2DData,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera3d: Option<Camera3DData>,
    pub entities: BTreeMap<String, EntitySnapshot>,
    pub observations: crate::ObservationFields,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    /// Validated immutable publication. Clones retain this generation; mutating
    /// candidate UI uses copy-on-write instead of changing existing snapshots.
    pub ui: Option<std::sync::Arc<crate::ui::UiTree>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ui_cursor: Option<crate::UiCursor>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<EffectInstance>,
    /// Bodies that touched each other this frame.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contacts: Vec<Contact>,
    /// Bodies resting on or striking the ground plane this frame.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ground_contacts: Vec<String>,
    /// Sounds the game asked for on this frame.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub audio_events: Vec<AudioEvent>,
    /// What the game asked the host to send or open on the tick before this snapshot.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub network_commands: Vec<crate::NetworkCommand>,
    /// Loops the host should currently be playing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub audio_loops: Vec<AudioLoop>,
    /// Bus levels, present only once the game has moved one off its declared
    /// default. A game that never touches the mix observes what it always did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_mix: Option<AudioMix>,
    /// Present only when the project declares a render pipeline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub render_pipeline: Option<crate::RenderPipeline>,
    /// Present only when the scene declares lighting or api.lighting.set ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lighting: Option<crate::Lighting>,
    /// Surface materials, present once the scene or api.material.set adds one.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub materials: BTreeMap<String, crate::Material>,
    /// Errors a lenient host policy recovered from; absent under the strict
    /// default, so tool snapshots and their digests are unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovered_errors: Option<crate::RecoveredErrors>,
    /// How many tweens play and a hash of where they are, while there are any (docs/tween.md).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tweens: Option<crate::tween::TweenObservation>,
}

impl World {
    /// One frame's observation (rules at the top of this file). The order of
    /// the fields written here does not matter; the declaration's order does.
    pub(crate) fn snapshot(&self) -> WorldSnapshot {
        let (camera, camera3d) = self.camera.observed();
        #[cfg(feature = "particle")]
        let flat = camera3d.is_none();
        WorldSnapshot {
            render_pipeline: self.render_pipeline.clone(),
            lighting: self.lighting.clone(),
            materials: self.materials.clone(),
            physical_input_receipt: None,
            projected_geometry: self.projected_geometry.clone(),
            projected_frame: self.projected_frame.clone(),
            projected_viewport: if self.projected_geometry.is_empty() && self.projected_frame.is_none() {
                None
            } else {
                Some(self.projected_viewport.clone())
            },
            projected_world_visible: !self.projected_world_hidden,
            application: self.application.clone(),
            ui_image_batches: self.ui_image_batches.clone(),
            heightfields: self.heightfields.clone(),
            geometry3d: self.geometry3d.clone(),
            geometry3d_placements: self.geometry3d.iter().map(|(id, mesh)| (id.clone(), mesh.placement())).collect(),
            geometry3d_instances: self.geometry3d.iter().filter_map(|(id, mesh)| Some((id.clone(), mesh.instances.clone()?))).collect(),
            data_textures: self.data_textures.clone(),
            shader_materials: self.shader_materials.clone(),
            jobs: None,
            spatial: None,
            recovered_errors: None,
            instances3d: self.instances3d.clone(),
            #[cfg(feature = "physics3d")]
            physics3d: self.physics3d.as_ref().map(|p| p.snapshot()),
            #[cfg(not(feature = "physics3d"))]
            physics3d: None,
            frame: self.frame,
            time_seconds: self.time_seconds,
            camera,
            camera3d,
            entities: self.entities.iter().map(|(id, entity)| (id.clone(), entity.observed(self.frame))).collect(),
            observations: crate::ObservationFields::default(),
            ui: None,
            ui_cursor: self.ui_cursor.clone(),
            particle_effects: self.particles.definitions.clone(),
            #[cfg(feature = "particle")]
            particles: self.particles.snapshot(self.frame, flat),
            #[cfg(not(feature = "particle"))]
            particles: Vec::new(),
            fx_kinds: self.fx.kinds.clone(),
            fx: self.fx.observation(),
            fx_draw: self.fx.draw(),
            effects: self.effects.iter().map(EffectInstance::observed).collect(),
            contacts: self.physics2d.contacts.iter().map(Contact::observed).collect(),
            ground_contacts: self.physics2d.ground_contacts.clone(),
            network_commands: self.network.of_tick(self.frame.wrapping_sub(1)),
            audio_events: self.audio.observed_events(),
            audio_loops: self.audio.observed_loops(),
            audio_mix: self.audio.observed_mix(),
            tweens: self.tweens.observation(),
        }
    }
}

impl WorldSnapshot {
    /// The published UI as the hosts draw it this frame: every following component
    /// where its entity projects through the 2D camera at the UI's viewport aspect.
    /// Previews, strict checks and verification inspect this tree.
    ///
    /// That aspect is the tree's own: the runtime's viewport when the tree was
    /// validated, which is the host-reported shape, else the project's `display`,
    /// else 16:9. Every `UiTree` is built with a positive finite one.
    pub fn presented_ui(&self) -> Option<UiTree> {
        let tree = self.ui.as_deref()?;
        if !tree.has_follow() {
            return Some(tree.clone());
        }
        let height = (self.camera.view_height / self.camera.zoom).max(0.0001);
        let width = height * tree.viewport_aspect;
        Some(tree.resolve_follow(|follow| {
            self.entities.get(&follow.entity).map(|entity| {
                (
                    UI_DESIGN_WIDTH / 2.0 + (entity.transform.x + follow.x - self.camera.position.x) / width * UI_DESIGN_WIDTH,
                    UI_DESIGN_HEIGHT / 2.0 + (entity.transform.y + follow.y - self.camera.position.y) / height * UI_DESIGN_HEIGHT,
                )
            })
        }))
    }
}
