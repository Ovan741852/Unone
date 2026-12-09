//! What one frame's observation holds. Field order is the serialized order,
//! which the observation digest and the host protocol depend on.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::audio::{AudioEvent, AudioLoop, AudioMix};

use super::{
    Camera2DData, Camera3DData, CameraProjection, Contact, EffectInstance, Mesh3DData, RigidBodyType, SpriteData,
    Transform3DData, Vec2, World,
    math::{quantize_observation, quantize_vec2, quantize_vec3},
};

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

fn particle_registry_is_empty(registry: &std::sync::Arc<BTreeMap<String, crate::ParticleDefinition>>) -> bool {
    registry.is_empty()
}

#[derive(Debug, Clone, Serialize)]
pub struct WorldSnapshot {
    // Static immutable artwork precedes receipt/application/frame metadata so
    // exact-byte prefix hashing can reuse it during pointer/input changes.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub ui_image_batches: BTreeMap<String,crate::UiImageBatchResource>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub physical_input_receipt: Option<crate::PhysicalReceipt>,
    #[serde(skip_serializing_if = "crate::ApplicationState::is_default")]
    pub application: crate::ApplicationState,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub projected_geometry: BTreeMap<String,crate::ProjectedBatch>,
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
    /// Runtime data textures by shape and revision; texels travel on the wire.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub data_textures: BTreeMap<String, crate::DataTexture>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub shader_materials: BTreeMap<String, crate::ShaderMaterialDefinition>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jobs: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub instances3d: BTreeMap<String, crate::instances3d::InstanceBatch3D>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub physics3d: Option<crate::rigid3d::Snapshot3D>,
    /// The world's particle registry, shared with the world (not copied per snapshot) until a scene load or a
    /// developer patch replaces it; the same Arc means the same definitions.
    #[serde(default, skip_serializing_if = "particle_registry_is_empty")]
    pub particle_effects: std::sync::Arc<BTreeMap<String, crate::ParticleDefinition>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub particles: Vec<crate::ParticleSnapshot>,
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
    #[serde(default,skip_serializing_if="Option::is_none")]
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
}

impl World {
    pub(crate) fn snapshot(&self) -> WorldSnapshot {
        let entities =
            self.entities
                .iter()
                .map(|(id, entity)| {
                    (
                        id.clone(),
                        EntitySnapshot {
                            id: entity.id.clone(),
                            name: entity.name.clone(),
                            transform: Vec2 {
                                x: quantize_observation(entity.transform.x),
                                y: quantize_observation(entity.transform.y),
                            },
                            rotation: quantize_observation(entity.rotation),
                            scale: quantize_vec2(entity.scale),
                            transform3d: entity.transform3d.as_ref().map(|transform| {
                                Transform3DData {
                                    position: quantize_vec3(transform.position),
                                    rotation: quantize_vec3(transform.rotation),
                                    scale: quantize_vec3(transform.scale),
                                }
                            }),
                            sprite: entity.sprite.as_ref().map(|sprite| {
                                let mut sprite = sprite.clone();
                                if let Some(playing) = &entity.sprite_animation {
                                    sprite.frame = playing.at(self.frame).0;
                                }
                                sprite
                            }),
                            shader_material: entity.shader_material.clone(),
                            sprite_uniforms: entity.sprite_uniforms.clone(),
                            sprite_appearance: entity.sprite_appearance.clone(),
                            mesh3d: entity.mesh3d.clone(),
                            rigidbody: entity.rigidbody.as_ref().map(|body| RigidBodySnapshot {
                                body_type: body.body_type,
                                mass: quantize_observation(body.mass),
                                radius: quantize_observation(body.radius),
                                velocity: Vec2 {
                                    x: quantize_observation(body.velocity.x),
                                    y: quantize_observation(body.velocity.y),
                                },
                                restitution: quantize_observation(body.restitution),
                            }),
                            animation: entity.animation.as_ref().map(|animation| {
                                AnimationSnapshot {
                                    asset: animation.asset.clone(),
                                    animation: animation.animation.clone(),
                                    looping: animation.looping,
                                    speed: quantize_observation(animation.speed),
                                    started_frame: animation.started_frame,
                                }
                            }),
                        },
                    )
                })
                .collect();
        let camera = self.camera.orthographic_data();
        let camera = Camera2DData {
            position: Vec2 {
                x: quantize_observation(camera.position.x),
                y: quantize_observation(camera.position.y),
            },
            zoom: quantize_observation(camera.zoom),
            view_height: quantize_observation(camera.view_height),
        };
        let camera3d = (self.camera.projection == CameraProjection::Perspective).then(|| {
            let camera = self.camera.perspective_data();
            Camera3DData {
                position: quantize_vec3(camera.position),
                target: quantize_vec3(camera.target),
                fov_degrees: quantize_observation(camera.fov_degrees),
                // Small coefficients are meaningful; quantizing would erase them.
                curvature: camera.curvature,
                rect: camera.rect,
                handedness: camera.handedness,
            }
        });
        WorldSnapshot {
            render_pipeline: self.render_pipeline.clone(),
            lighting: self.lighting.clone(),
            materials: self.materials.clone(),
            physical_input_receipt:None,
            projected_geometry:self.projected_geometry.clone(),
            projected_frame:self.projected_frame.clone(),
            projected_viewport:if self.projected_geometry.is_empty()&&self.projected_frame.is_none() {None} else {Some(self.projected_viewport.clone())},
            projected_world_visible:!self.projected_world_hidden,
            application: self.application.clone(),
            ui_image_batches:self.ui_image_batches.clone(),
            heightfields: self.heightfields.clone(),
            geometry3d: self.geometry3d.clone(),
            geometry3d_placements: self.geometry3d.iter().map(|(id, mesh)| (id.clone(), mesh.placement())).collect(),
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
            entities,
            observations: crate::ObservationFields::default(),
            ui: None,
            ui_cursor:self.ui_cursor.clone(),
            particle_effects: self.particles.definitions.clone(),
            #[cfg(feature = "particle")]
            particles: self.particles.snapshot(self.frame),
            #[cfg(not(feature = "particle"))]
            particles: Vec::new(),
            effects: self
                .effects
                .iter()
                .map(|effect| EffectInstance {
                    handle: effect.handle.clone(),
                    asset: effect.asset.clone(),
                    position: Vec2 {
                        x: quantize_observation(effect.position.x),
                        y: quantize_observation(effect.position.y),
                    },
                    scale: quantize_observation(effect.scale),
                    rotation: quantize_observation(effect.rotation),
                    started_frame: effect.started_frame,
                })
                .collect(),
            contacts: self
                .physics2d
                .contacts
                .iter()
                .map(|contact| Contact {
                    a: contact.a.clone(),
                    b: contact.b.clone(),
                    normal: Vec2 {
                        x: quantize_observation(contact.normal.x),
                        y: quantize_observation(contact.normal.y),
                    },
                    penetration: quantize_observation(contact.penetration),
                    impulse: quantize_observation(contact.impulse),
                })
                .collect(),
            ground_contacts: self.physics2d.ground_contacts.clone(),
            network_commands: self.network.of_tick(self.frame.wrapping_sub(1)),
            audio_events: self
                .audio
                .events
                .iter()
                .map(|event| AudioEvent {
                    volume: quantize_observation(event.volume),
                    speed: quantize_observation(event.speed),
                    position: event.position.map(quantize_vec2),
                    ..event.clone()
                })
                .collect(),
            audio_loops: self
                .audio
                .loops
                .iter()
                .map(|source| AudioLoop {
                    volume: quantize_observation(source.volume),
                    speed: quantize_observation(source.speed),
                    position: source.position.map(quantize_vec2),
                    ..source.clone()
                })
                .collect(),
            audio_mix: {
                let mix = self.audio.mix();
                (!mix.is_default(&self.audio.config)).then(|| AudioMix {
                    master: quantize_observation(mix.master),
                    categories: mix
                        .categories
                        .into_iter()
                        .map(|(name, level)| (name, quantize_observation(level)))
                        .collect(),
                })
            },
        }
    }
}
