//! The simulation's state: one value that rollback checkpoints, hot reload and
//! developer edits clone whole.
//!
//! It is made of parts. A part owns one kind of state: its fields are private,
//! its methods keep its rules and budgets, and it knows nothing of the world or
//! of other parts (what else a method needs is an argument). Callers go straight
//! to the part (`world.meshes.set_visible(..)`). `World` itself has a method only
//! where a rule spans parts: spawning checks materials, removing a texture asks
//! the shader materials, tweens move entities. A new kind of thing a game may
//! change is a new part here (docs/code-structure.md).
//!
//! The parts' data types belong to other modules (`crate::geometry3d`,
//! `crate::shader`, ...), which know nothing of the world. What a scene file says
//! is `crate::scene`, plain vectors and transforms are `crate::values`.
#[cfg(feature = "dev-tools")]
use crate::scene::parse_scene_file;
#[cfg(feature = "dev-tools")]
use std::{fs, path::Path};

use crate::{
    audio::AudioBus,
    diagnostics::Diagnostic,
    geometry3d::Geometry3DContent,
    scene::{SceneEntity, SceneFile, validate_typed_scene},
    shader::ShaderTextureSource,
    tween::{Goal, Spec},
    values::Transform3DData,
};

mod camera;
mod clock;
mod data_texture;
mod effects;
mod entity;
mod geometry3d;
mod heightfield;
mod instances3d;
mod material;
mod physics2d;
#[cfg(feature = "physics3d")]
mod physics3d;
mod projection;
mod shader;
mod shader_looks;
mod snapshot;
mod tweens;
mod ui_images;

pub(crate) use camera::CameraState;
use clock::Clock;
use data_texture::DataTextures;
pub use effects::EffectInstance;
use effects::Effects;
pub(crate) use entity::Look;
pub use entity::{AnimationSnapshot, EntitySnapshot, RigidBodySnapshot};
use entity::{Entities, EntityState};
use geometry3d::Meshes;
use heightfield::Heightfields;
use instances3d::InstanceBatches;
use material::Materials;
pub use physics2d::Contact;
use physics2d::Physics2D;
use projection::Projection;
use shader::ShaderMaterials;
pub use snapshot::WorldSnapshot;
use tweens::{Stage, Tweens};
use ui_images::UiImages;

#[derive(Debug, Clone, Default)]
pub(crate) struct World {
    pub clock: Clock,
    pub entities: Entities,
    /// One active camera. Legacy camera fields are derived only when crossing
    /// the scene/snapshot boundary; they are never independently mutable.
    pub camera: CameraState,
    pub physics2d: Physics2D,
    #[cfg(feature = "physics3d")]
    pub physics3d: Option<crate::rigid3d::PhysicsWorld3D>,
    pub meshes: Meshes,
    pub instances3d: InstanceBatches,
    pub heightfields: Heightfields,
    pub data_textures: DataTextures,
    pub materials: Materials,
    pub shader_materials: ShaderMaterials,
    pub projection: Projection,
    pub particles: crate::particle::ParticleWorld,
    pub fx: crate::fx::FxWorld,
    pub effects: Effects,
    pub tweens: Tweens,
    pub audio: AudioBus,
    pub network: crate::network::NetworkState,
    pub application: crate::ApplicationState,
    pub ui_images: UiImages,
    pub ui_cursor: Option<crate::UiCursor>,
    /// The declared render pipeline as api.render.setPass last left it.
    pub render_pipeline: Option<crate::RenderPipeline>,
    /// The scene's lighting as api.lighting.set last left it.
    pub lighting: Option<crate::Lighting>,
}

/// Scenes.
impl World {
    #[cfg(feature = "dev-tools")]
    pub fn load_scene(&mut self, path: &Path) -> Result<(), Box<Diagnostic>> {
        let text = fs::read_to_string(path).map_err(|err| crate::scene::scene_read_failed(path, err))?;
        let scene = parse_scene_file(&text, path)?;
        self.apply_scene(scene);
        Ok(())
    }

    pub(crate) fn load_scene_data(&mut self, scene: SceneFile) -> Result<(), Box<Diagnostic>> {
        validate_typed_scene(&scene)?;
        self.apply_scene(scene);
        Ok(())
    }

    /// Replace what a scene declares. Hosts only load into a fresh world, so
    /// what this keeps matters only to tests and to the rules it states:
    /// entities merge (same id replaces, others stay), revision counters keep
    /// rising, and application state, frame, time, network, effects, audio,
    /// playing particles, the render pipeline and 2D contacts are left as they
    /// are. Everything assigned or cleared below is the scene's.
    fn apply_scene(&mut self, scene: SceneFile) {
        self.ui_cursor = None;
        self.ui_images.clear();
        self.projection.clear();
        self.heightfields.clear();
        self.meshes.clear();
        self.data_textures.clear();
        self.instances3d.clear();
        self.particles.set_definitions(scene.particle_effects);
        self.fx.set_kinds(scene.fx_kinds, &scene.shader_materials);
        self.tweens = Tweens::default();
        self.shader_materials = ShaderMaterials::of_scene(scene.shader_materials);
        self.physics2d.set_scene(scene.physics);
        self.lighting = scene.lighting;
        self.materials = Materials::of_scene(scene.materials);
        self.camera = match scene.camera3d {
            Some(camera) => CameraState::from_perspective(camera),
            None => CameraState::from_orthographic(scene.camera),
        };
        for entity in scene.entities {
            entity.shader_material.iter().for_each(|material| self.shader_materials.drawn_on_sprite(material));
            self.entities.add(entity, &self.clock);
        }
        #[cfg(feature = "physics3d")]
        {
            self.physics3d = scene.physics3d.map(|physics| physics3d::of_scene(physics, &self.entities));
        }
    }
}

/// Entities, where another part has a say.
impl World {
    /// Create an entity from the same component fields a scene entity declares
    /// (sprite, mesh3d, transform, transform3d, rigidbody, animation, ...).
    /// spawn assigns `id` and `name`; unknown fields and invalid values fail
    /// exactly as they would in scene JSON, and nothing is created on failure.
    pub(crate) fn spawn_with(&mut self, name: &str, components: serde_json::Value) -> Result<String, String> {
        let mut fields = match components {
            serde_json::Value::Object(fields) => fields,
            serde_json::Value::Array(values) if values.is_empty() => serde_json::Map::new(),
            _ => return Err("ENTITY_COMPONENTS_INVALID: components must be a table of scene entity fields".into()),
        };
        for reserved in ["id", "name"] {
            if fields.contains_key(reserved) {
                return Err(format!(
                    "ENTITY_COMPONENTS_INVALID: '{reserved}' is assigned by entity.spawn; pass the name as its first argument"
                ));
            }
        }
        let id = self.entities.free_id(name);
        fields.insert("id".into(), serde_json::Value::String(id.clone()));
        fields.insert("name".into(), serde_json::Value::String(name.to_string()));
        let entity: SceneEntity =
            serde_json::from_value(serde_json::Value::Object(fields)).map_err(|error| format!("ENTITY_COMPONENTS_INVALID: {error}"))?;
        crate::scene::validate_runtime_entity(&entity).map_err(|diagnostic| format!("{}: {}", diagnostic.code, diagnostic.explanation))?;
        if let Some(material) = entity.mesh3d.as_ref().and_then(|mesh| mesh.material.as_ref())
            && self.materials.get(material).is_none()
        {
            return Err(format!(
                "MATERIAL_UNKNOWN: Entity '{id}' mesh3d names material '{material}', which no scene declaration or api.material.set added"
            ));
        }
        if let Some(material) = &entity.shader_material
            && (entity.sprite.is_none() || self.shader_materials.get(material).is_none())
        {
            return Err(format!(
                "SHADER_MATERIAL_REFERENCE_INVALID: Entity '{id}' needs a sprite and a declared shader material '{material}'"
            ));
        }
        entity.shader_material.iter().for_each(|material| self.shader_materials.drawn_on_sprite(material));
        self.entities.add(entity, &self.clock);
        Ok(id)
    }

    /// Remove an entity and everything attached to it.
    ///
    /// `entity.spawn` existed with no counterpart, so "defeated" had to mean
    /// "moved somewhere off screen", which leaves a body still colliding and
    /// still costing a physics step.
    pub(crate) fn despawn(&mut self, id: &str) -> Result<(), String> {
        if !self.entities.remove(id) {
            return Err(format!("Entity '{id}' does not exist; cannot remove it."));
        }
        self.physics2d.forget(id);
        #[cfg(feature = "physics3d")]
        if let Some(p) = &mut self.physics3d
            && p.contains(id)
        {
            p.remove(id)?;
        }
        Ok(())
    }

    pub(crate) fn set_transform3d(&mut self, id: &str, transform: Transform3DData) -> Result<(), String> {
        if self.solves(id) {
            return Err("PHYSICS3D_OWNERSHIP: use physics3d.teleport or moveKinematic for a physics-owned Transform3D".into());
        }
        self.entities.set_transform3d(id, transform)
    }

    /// Draws a sprite with a declared shader material.
    pub(crate) fn set_shader_material(&mut self, entity: &str, material: &str) -> Result<(), String> {
        self.shader_materials.for_sprite(material)?;
        self.entities.set_shader_material(entity, material)?;
        self.shader_materials.drawn_on_sprite(material);
        Ok(())
    }

    /// Whether the 3D solver decides where this entity stands.
    fn solves(&self, id: &str) -> bool {
        #[cfg(feature = "physics3d")]
        return self.physics3d.as_ref().is_some_and(|physics| physics.contains(id));
        #[cfg(not(feature = "physics3d"))]
        {
            let _ = id;
            false
        }
    }

    /// Keep entity-attached sounds on their entity for this frame.
    ///
    /// The engine owns this because it owns where entities are; a game that had
    /// to write it would re-read every position every frame and still get the
    /// despawn case wrong.
    pub(crate) fn follow_audio_entities(&mut self) {
        let entities = &self.entities;
        self.audio.follow_entities(self.clock.frame(), |id| entities.get(id).map(|entity| entity.transform));
    }
}

/// Meshes and the shader materials that lay out and read their data.
impl World {
    pub(crate) fn set_mesh(&mut self, id: String, content: Geometry3DContent) -> Result<(), String> {
        self.shader_materials.drawn_on_mesh(&content.material);
        self.meshes.set(id, content, &self.shader_materials)
    }

    pub(crate) fn set_mesh_batch(&mut self, id: &str, batch: Option<String>) -> Result<(), String> {
        self.meshes.set_batch(id, batch, &self.shader_materials)
    }

    pub(crate) fn set_shader_texture(&mut self, material: &str, sampler: &str, source: Option<ShaderTextureSource>) -> Result<(), String> {
        self.shader_materials.bind(material, sampler, source, &self.data_textures)
    }

    pub(crate) fn remove_data_texture(&mut self, id: &str) -> Result<(), String> {
        if let Some((material, sampler)) = self.shader_materials.reader_of(id) {
            return Err(format!("DATA_TEXTURE_BOUND: '{id}' is bound to '{material}.{sampler}'; unbind it first"));
        }
        self.data_textures.remove(id)
    }
}

/// Physics moves entities.
impl World {
    #[cfg(feature = "physics2d")]
    pub(crate) fn step_physics(&mut self, dt: f64) {
        self.physics2d.step(dt, &mut self.entities);
    }

    #[cfg(feature = "physics3d")]
    pub(crate) fn step_bodies(&mut self, dt: f64) -> Result<(), String> {
        match &mut self.physics3d {
            Some(physics) => physics.step(dt, physics3d::stand(&mut self.entities)),
            None => Ok(()),
        }
    }

    /// Gives an entity a body where it stands; the first body makes the solver.
    #[cfg(feature = "physics3d")]
    pub(crate) fn add_body(&mut self, id: String, config: crate::rigid3d::Body3D) -> Result<(), String> {
        let transform = self.entities.transform3d(&id)?;
        let pose = crate::rigid3d::Pose3D { position: transform.position, rotation: transform.rotation };
        if let Some(physics) = &mut self.physics3d {
            return physics.add(id, config, pose);
        }
        let mut physics = crate::rigid3d::PhysicsWorld3D::default();
        physics.add(id, config, pose)?;
        self.physics3d = Some(physics);
        Ok(())
    }

    /// Puts every entity where its body is, without a step.
    #[cfg(feature = "physics3d")]
    pub(crate) fn place_bodies(&mut self) {
        if let Some(physics) = &self.physics3d {
            physics.sync(physics3d::stand(&mut self.entities));
        }
    }
}

/// Tweens move entities and uniforms, on the engine's clock, an effect clock or their own.
impl World {
    pub(crate) fn play_tween(&mut self, name: &str, spec: Spec) -> Result<(), String> {
        let (tweens, mut stage) = self.tweens_on_stage();
        tweens.play(name, spec, &mut stage)
    }

    pub(crate) fn tween_to(&mut self, id: &str, goal: Goal) -> Result<String, String> {
        let (tweens, mut stage) = self.tweens_on_stage();
        tweens.take_to(id, goal, &mut stage)
    }

    pub(crate) fn seek_tween(&mut self, name: &str, at: f64) -> Result<bool, String> {
        let (tweens, mut stage) = self.tweens_on_stage();
        tweens.seek(name, at, &mut stage)
    }

    pub(crate) fn finish_tween(&mut self, name: &str) -> Result<bool, String> {
        let (tweens, mut stage) = self.tweens_on_stage();
        tweens.finish(name, &mut stage)
    }

    pub(crate) fn step_tweens(&mut self) {
        let (tweens, mut stage) = self.tweens_on_stage();
        tweens.step(&mut stage);
    }

    pub(crate) fn set_tween_clock(&mut self, name: &str, rate: Option<f64>, time: Option<f64>) -> Result<(), String> {
        self.tweens.set_clock(name, rate, time, &mut self.fx)
    }

    fn tweens_on_stage(&mut self) -> (&mut Tweens, Stage<'_>) {
        let stage = Stage {
            frame: self.clock.frame(),
            fx: &self.fx,
            entities: &mut self.entities,
            shaders: &mut self.shader_materials,
            #[cfg(feature = "physics3d")]
            physics: self.physics3d.as_ref(),
        };
        (&mut self.tweens, stage)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        SceneFile, World,
        entity::RigidBodyState,
        physics2d::tests::{dynamic_body, entity, world_with},
    };
    use crate::{
        scene::Camera3DData,
        values::{Transform2DData, Transform3DData, Vec2, Vec3, quantize_observation},
    };
    use std::collections::BTreeMap;

    #[test]
    fn sprite_size_defaults_to_unit_dimensions() {
        let scene: SceneFile = serde_json::from_str(r#"{"entities":[{"id":"player","sprite":{"asset":"asset://player"}}]}"#).unwrap();

        let sprite = scene.entities[0].sprite.as_ref().unwrap();
        assert_eq!(sprite.size, Vec2 { x: 1.0, y: 1.0 });
    }

    #[test]
    fn omitted_2d_visual_fields_keep_position_behavior_and_publish_defaults() {
        let scene: SceneFile =
            serde_json::from_str(r#"{"entities":[{"id":"player","transform":{"x":2.0,"y":3.0},"sprite":{"asset":"asset://player"}}]}"#)
                .unwrap();

        assert_eq!(scene.entities[0].transform, Vec2 { x: 2.0, y: 3.0 });
        assert_eq!(scene.entities[0].rotation, 0.0);
        assert_eq!(scene.entities[0].scale, Vec2 { x: 1.0, y: 1.0 });
        assert_eq!(scene.entities[0].sprite.as_ref().unwrap().layer, 0);

        let mut world = World::default();
        world.load_scene_data(scene).unwrap();
        let player = world.snapshot().entities.remove("player").unwrap();

        assert_eq!(player.transform, Vec2 { x: 2.0, y: 3.0 });
        assert_eq!(player.rotation, 0.0);
        assert_eq!(player.scale, Vec2 { x: 1.0, y: 1.0 });
        assert_eq!(player.sprite.as_ref().unwrap().layer, 0);
    }

    #[test]
    fn two_d_visual_fields_are_serialized_and_quantized_without_changing_position() {
        let scene: SceneFile = serde_json::from_value(serde_json::json!({
            "entities": [{
                "id": "player",
                "transform": {"x": 2.0, "y": 3.0},
                "rotation": 1.23456789,
                "scale": {"x": 1.5, "y": 0.75},
                "sprite": {"asset": "asset://player", "layer": -2147483648}
            }]
        }))
        .unwrap();
        let mut world = World::default();
        world.load_scene_data(scene).unwrap();

        let snapshot = world.snapshot();
        let player = snapshot.entities.get("player").unwrap();
        assert_eq!(player.transform, Vec2 { x: 2.0, y: 3.0 });
        assert_eq!(player.rotation, 1.234568);
        assert_eq!(player.scale, Vec2 { x: 1.5, y: 0.75 });
        assert_eq!(player.sprite.as_ref().unwrap().layer, i32::MIN);

        let encoded = serde_json::to_value(snapshot).unwrap();
        assert_eq!(encoded["entities"]["player"]["rotation"], 1.234568);
        assert_eq!(encoded["entities"]["player"]["scale"]["x"], 1.5);
        assert_eq!(encoded["entities"]["player"]["sprite"]["layer"], -2147483648i64);

        let max_layer_scene: SceneFile = serde_json::from_value(serde_json::json!({
            "entities": [{
                "id": "top",
                "sprite": {"asset": "asset://top", "layer": 2147483647}
            }]
        }))
        .unwrap();
        assert_eq!(max_layer_scene.entities[0].sprite.as_ref().unwrap().layer, i32::MAX);
        let out_of_range = serde_json::from_value::<SceneFile>(serde_json::json!({
            "entities": [{
                "id": "invalid",
                "sprite": {"asset": "asset://invalid", "layer": 2147483648i64}
            }]
        }));
        assert!(out_of_range.is_err(), "layer must remain a portable signed32");
    }

    /// Every number an observation shows is rounded to six decimals except
    /// the paths in `RAW` (the rules are at the top of snapshot.rs). A new
    /// observed number that skips rounding fails here once this world feeds it.
    #[cfg(feature = "physics2d")]
    #[test]
    fn observed_numbers_are_rounded_except_the_listed_raw_ones() {
        const NOISE: f64 = 0.123_456_789_1;
        const RAW: [&str; 3] = ["camera3d/curvature", "audio_events/*/pan", "audio_loops/*/pan"];
        fn unrounded(value: &serde_json::Value, path: String, found: &mut Vec<String>) {
            match value {
                serde_json::Value::Number(number) => {
                    let number = number.as_f64().unwrap();
                    if quantize_observation(number) != number {
                        found.push(path)
                    }
                }
                serde_json::Value::Array(items) => {
                    for item in items {
                        unrounded(item, format!("{path}/*"), found)
                    }
                }
                serde_json::Value::Object(fields) => {
                    for (key, field) in fields {
                        let path = if path.is_empty() { key.clone() } else { format!("{path}/{key}") };
                        unrounded(field, path, found)
                    }
                }
                _ => {}
            }
        }
        let noisy = |id: &str, x: f64, y: f64| {
            let mut entity = entity(
                id,
                x + NOISE,
                y + 1.0 + NOISE,
                RigidBodyState { mass: 1.0 + NOISE, radius: 0.5 + NOISE, ..dynamic_body(Vec2 { x: NOISE, y: -NOISE }) },
            );
            entity.rotation = NOISE;
            entity.scale = Vec2 { x: 1.0 + NOISE, y: 1.0 + NOISE };
            entity.transform3d = Some(Transform3DData {
                position: Vec3 { x: NOISE, y: NOISE, z: NOISE },
                rotation: Vec3 { x: NOISE, y: NOISE, z: NOISE },
                scale: Vec3 { x: 1.0 + NOISE, y: 1.0 + NOISE, z: 1.0 + NOISE },
            });
            (id.to_string(), entity)
        };
        let mut world = world_with(BTreeMap::from([noisy("a", 0.0, 0.0), noisy("b", 0.3, 0.2)]));
        world.step_physics(1.0 / 60.0);
        world.camera.set_projection("perspective").unwrap();
        world
            .camera
            .set_perspective(Camera3DData {
                position: Vec3 { x: NOISE, y: 1.0 + NOISE, z: 5.0 + NOISE },
                target: Vec3 { x: NOISE, y: NOISE, z: NOISE },
                fov_degrees: 60.0 + NOISE,
                curvature: NOISE,
                up: Vec3 { x: NOISE, y: NOISE, z: 1.0 + NOISE },
                ..Camera3DData::default()
            })
            .unwrap();
        world.effects.spawn("asset://spark", Vec2 { x: NOISE, y: NOISE }, Some(1.0 + NOISE), Some(NOISE), 0).unwrap();
        let sound = crate::audio::AudioOptions {
            volume: Some(0.5 + NOISE),
            speed: Some(1.0 + NOISE),
            position: Some(Vec2 { x: NOISE, y: NOISE }),
            pan: Some(NOISE),
            ..Default::default()
        };
        world.audio.play("asset://hit", &sound, 0).unwrap();
        world.audio.start_loop("asset://wind", &sound, 0).unwrap();

        let observed = serde_json::to_value(world.snapshot()).unwrap();
        for part in [
            "/camera3d",
            "/entities/a/rigidbody",
            "/entities/a/transform3d",
            "/effects/0",
            "/contacts/0",
            "/audio_events/0",
            "/audio_loops/0",
        ] {
            assert!(observed.pointer(part).is_some(), "this world should show {part}");
        }
        let mut found = Vec::new();
        unrounded(&observed, String::new(), &mut found);
        found.retain(|path| !RAW.contains(&path.as_str()));
        assert!(found.is_empty(), "observed numbers not rounded to six decimals: {found:?}");
    }

    #[test]
    fn invalid_2d_transform_update_does_not_mutate_entity() {
        let mut entities = BTreeMap::new();
        entities.insert("player".to_string(), entity("player", 2.0, 3.0, dynamic_body(Vec2::default())));
        let mut world = world_with(entities);
        let original = Transform2DData { position: Vec2 { x: 2.0, y: 3.0 }, rotation: 0.25, scale: Vec2 { x: 1.5, y: 0.75 } };
        world.entities.set_transform2d("player", original.clone()).unwrap();

        let invalid = Transform2DData { scale: Vec2 { x: 0.0, y: 1.0 }, ..original.clone() };
        let error = world.entities.set_transform2d("player", invalid).unwrap_err();
        assert!(error.contains("scale"), "{error}");
        assert_eq!(world.entities.transform2d("player").unwrap(), original);

        let invalid = Transform2DData { rotation: f64::NAN, ..original.clone() };
        let error = world.entities.set_transform2d("player", invalid).unwrap_err();
        assert!(error.contains("rotation"), "{error}");
        assert_eq!(world.entities.transform2d("player").unwrap(), original);
    }

    #[test]
    fn non_finite_runtime_vectors_are_rejected_before_world_mutation() {
        let mut entities = BTreeMap::new();
        entities.insert("player".to_string(), entity("player", 2.0, 3.0, dynamic_body(Vec2 { x: 4.0, y: 5.0 })));
        let mut world = world_with(entities);
        let original_position = world.entities.transform2d("player").unwrap().position;
        let original_velocity = world.entities.velocity("player").unwrap();
        let original_camera = world.camera.position2d();

        let error = world.entities.set_position("player", Vec2 { x: f64::NAN, y: 0.0 }).unwrap_err();
        assert!(error.contains("RUNTIME_VEC2_INVALID"), "{error}");
        assert_eq!(world.entities.transform2d("player").unwrap().position, original_position);

        let error = world.entities.set_velocity("player", Vec2 { x: f64::INFINITY, y: 0.0 }).unwrap_err();
        assert!(error.contains("RUNTIME_VEC2_INVALID"), "{error}");
        assert_eq!(world.entities.velocity("player").unwrap(), original_velocity);

        let error = world.entities.apply_impulse("player", Vec2 { x: 0.0, y: f64::NEG_INFINITY }).unwrap_err();
        assert!(error.contains("RUNTIME_VEC2_INVALID"), "{error}");
        assert_eq!(world.entities.velocity("player").unwrap(), original_velocity);

        let error = world.camera.set_position2d(Vec2 { x: f64::NAN, y: 1.0 }).unwrap_err();
        assert!(error.contains("RUNTIME_VEC2_INVALID"), "{error}");
        assert_eq!(world.camera.position2d(), original_camera);
    }

    #[test]
    fn invalid_2d_scene_transform_does_not_pollute_existing_world() {
        let mut world = World::default();
        world
            .load_scene_data(
                serde_json::from_value(serde_json::json!({
                    "physics": {"gravity": {"x": 0.0, "y": -3.0}},
                    "camera": {"position": {"x": 4.0, "y": 5.0}},
                    "entities": [{
                        "id": "player",
                        "transform": {"x": 2.0, "y": 3.0},
                        "sprite": {"asset": "asset://player"}
                    }]
                }))
                .unwrap(),
            )
            .unwrap();
        let before = serde_json::to_value(world.snapshot()).unwrap();

        let error = world
            .load_scene_data(
                serde_json::from_value(serde_json::json!({
                    "physics": {"gravity": {"x": 0.0, "y": -99.0}},
                    "camera": {"position": {"x": 40.0, "y": 50.0}},
                    "entities": [{
                        "id": "bad",
                        "rotation": 0.5,
                        "scale": {"x": 0.0, "y": 1.0},
                        "sprite": {"asset": "asset://bad"}
                    }]
                }))
                .unwrap(),
            )
            .unwrap_err();

        assert_eq!(error.code, "SCENE_TRANSFORM2D_INVALID");
        assert_eq!(serde_json::to_value(world.snapshot()).unwrap(), before);
        assert_eq!(world.physics2d.settings().gravity, Vec2 { x: 0.0, y: -3.0 });
        assert_eq!(world.camera.position2d(), Vec2 { x: 4.0, y: 5.0 });
        assert!(world.entities.contains("player"));
        assert!(!world.entities.contains("bad"));
    }

    #[test]
    fn camera_projection_switch_keeps_one_state_and_preserves_mode_settings() {
        let mut world = World::default();
        world.camera.set_position2d(Vec2 { x: 4.0, y: 5.0 }).unwrap();
        world.camera.set_orthographic_size(6.0).unwrap();
        world.camera.set_projection("perspective").unwrap();
        world
            .camera
            .set_perspective(Camera3DData {
                position: Vec3 { x: 4.0, y: 5.0, z: 12.0 },
                target: Vec3 { x: 4.0, y: 5.0, z: 0.0 },
                fov_degrees: 48.0,
                ..Camera3DData::default()
            })
            .unwrap();

        world.camera.set_projection("orthographic").unwrap();
        assert_eq!(world.camera.projection_name(), "orthographic");
        assert_eq!(world.camera.orthographic_size(), 6.0);
        assert_eq!(world.camera.position2d(), Vec2 { x: 4.0, y: 5.0 });

        world.camera.set_projection("perspective").unwrap();
        assert_eq!(world.camera.projection_name(), "perspective");
        assert_eq!(world.camera.perspective().unwrap().fov_degrees, 48.0);
        assert_eq!(world.camera.perspective().unwrap().position.z, 12.0);
    }

    #[test]
    fn invalid_sprite_size_is_rejected_with_semantic_diagnostic() {
        let scene: SceneFile =
            serde_json::from_str(r#"{"entities":[{"id":"player","sprite":{"asset":"asset://player","size":{"x":0.0,"y":1.0}}}]}"#).unwrap();
        let mut world = World::default();

        let diagnostic = world.load_scene_data(scene).unwrap_err();

        assert_eq!(diagnostic.code, "SCENE_SPRITE_INVALID");
        assert!(diagnostic.explanation.contains("Sprite size"));
        assert!(diagnostic.explanation.contains("greater than 0"));
    }

    #[test]
    fn loads_minimal_3d_scene_and_exposes_quantized_snapshot() {
        let scene: SceneFile = serde_json::from_value(serde_json::json!({
            "camera3d": {
                "position": {"x": 0, "y": 3, "z": 8},
                "target": {"x": 0, "y": 0, "z": 0},
                "fov_degrees": 60
            },
            "entities": [{
                "id": "car",
                "transform3d": {
                    "position": {"x": 1.23456789, "y": 0, "z": -2},
                    "rotation": {"x": 0, "y": 0.25, "z": 0},
                    "scale": {"x": 1, "y": 0.5, "z": 2}
                },
                "mesh3d": {"asset": "mesh://car"}
            }]
        }))
        .unwrap();
        let mut world = World::default();

        world.load_scene_data(scene).unwrap();

        let snapshot = world.snapshot();
        let car = snapshot.entities.get("car").unwrap();
        assert_eq!(car.transform3d.as_ref().unwrap().position.x, 1.234568);
        assert_eq!(car.mesh3d.as_ref().unwrap().asset, "mesh://car");
        assert_eq!(snapshot.camera3d.as_ref().unwrap().fov_degrees, 60.0);
    }

    #[test]
    fn rejects_invalid_3d_scale_with_semantic_diagnostic() {
        let scene: SceneFile = serde_json::from_value(serde_json::json!({
            "entities": [{
                "id": "car",
                "transform3d": {
                    "position": {"x": 0, "y": 0, "z": 0},
                    "rotation": {"x": 0, "y": 0, "z": 0},
                    "scale": {"x": 0, "y": 1, "z": 1}
                }
            }]
        }))
        .unwrap();
        let mut world = World::default();

        let diagnostic = world.load_scene_data(scene).unwrap_err();

        assert_eq!(diagnostic.code, "SCENE_TRANSFORM3D_INVALID");
        assert!(diagnostic.explanation.contains("scale x, y, and z"));
    }
}
