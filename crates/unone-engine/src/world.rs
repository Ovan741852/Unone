//! The simulation's state: one value that rollback checkpoints, hot reload and
//! developer edits clone whole. The modules below hold the parts the world
//! itself simulates (camera, entities, sprites, effects, 2D physics, scene
//! files, the observation). Other subsystems own a type kept in a World field
//! (audio, particle, rigid3d, application, network), and some add `impl World`
//! blocks in their own module (projected, geometry3d, heightfield, shader,
//! data_texture, sprite_appearance, ui image batches). Types are re-exported
//! here, so paths stay `crate::world::X`.
//!
//! Tests live in `mod tests` below: `world_with` builds a world directly (no
//! scene validation); `World::default()` plus `load_scene_data` goes through it.
#[cfg(feature = "dev-tools")]
use crate::scene::parse_scene_file;
use std::collections::BTreeMap;
#[cfg(feature = "dev-tools")]
use std::{fs, path::Path};

use crate::{audio::AudioBus, diagnostics::Diagnostic, scene::validate_typed_scene};

mod camera;
mod effects;
mod entity;
mod math;
mod physics2d;
mod scene;
mod snapshot;
mod sprite;

pub use camera::{Camera2DData, Camera3DData, CameraHandedness, CameraRect};
pub(crate) use camera::{CameraState, validate_camera_curvature};
pub use effects::EffectInstance;
pub use entity::{AnimationData, Mesh3DData};
pub(crate) use entity::EntityState;
pub use math::{Transform2DData, Transform3DData, Vec2, Vec3};
pub(crate) use math::{
    quantize_observation, quantize_vec2, validate_scale3d, validate_transform2d, validate_vec2,
    validate_vec3,
};
pub use physics2d::{Contact, PhysicsSettings, RigidBody2DData, RigidBodyType};
pub(crate) use physics2d::{Physics2D, RigidBodyState};
pub use scene::{SceneEntity, SceneFile};
pub use snapshot::{AnimationSnapshot, EntitySnapshot, RigidBodySnapshot, WorldSnapshot};
pub use sprite::{SpriteAnimationData, SpriteData, SpriteSheet};
pub(crate) use sprite::SpriteAnimationState;

#[derive(Debug, Clone, Default)]
pub(crate) struct World {
    pub ui_cursor: Option<crate::UiCursor>,
    pub ui_image_batches: BTreeMap<String,crate::UiImageBatchResource>,
    pub ui_image_batch_revision: u64,
    pub application: crate::ApplicationState,
    pub projected_geometry: BTreeMap<String,crate::ProjectedBatch>,
    pub projected_frame: Option<crate::ProjectedFrame>,
    pub projected_revision: u64,
    pub projected_viewport: crate::ProjectedViewport,
    /// The design size when the project works in design pixels (display.pixels): what the game
    /// reads of the viewport and its scissors are converted (crate::projected::design_view).
    pub projected_design: Option<[u32; 2]>,
    pub projected_world_hidden: bool,
    pub heightfields: BTreeMap<String, crate::Heightfield>,
    /// Monotonic per runtime, including remove/recreate and scene transitions.
    pub heightfield_revision: u64,
    pub geometry3d: BTreeMap<String, crate::Geometry3D>,
    /// Monotonic per runtime, like heightfield revisions.
    pub geometry3d_revision: u64,
    pub data_textures: BTreeMap<String, crate::DataTexture>,
    /// Monotonic per runtime, including remove/recreate and scene transitions.
    pub data_texture_revision: u64,
    /// Shared with every WorldSnapshot like the particle registry; a uniform or sampler change copies it.
    pub shader_materials: crate::Shared<BTreeMap<String, crate::ShaderMaterialDefinition>>,
    pub instances3d: BTreeMap<String, crate::instances3d::InstanceBatch3D>,
    #[cfg(feature = "physics3d")]
    pub physics3d: Option<crate::rigid3d::PhysicsWorld3D>,
    pub particles: crate::particle::ParticleWorld,
    pub(crate) network: crate::network::NetworkState,
    pub frame: u64,
    /// True while a tick's script and physics run, before `frame` advances.
    /// Clips started then first appear in the next observation, not this one.
    pub ticking: bool,
    pub time_seconds: f64,
    pub entities: BTreeMap<String, EntityState>,
    pub physics2d: Physics2D,
    /// One active camera. Legacy camera fields are derived only when crossing
    /// the scene/snapshot boundary; they are never independently mutable.
    pub camera: CameraState,
    pub effects: Vec<EffectInstance>,
    next_effect_handle: u64,
    pub audio: AudioBus,
    /// The declared render pipeline as api.render.setPass last left it.
    pub render_pipeline: Option<crate::RenderPipeline>,
    /// The scene's lighting as api.lighting.set last left it.
    pub lighting: Option<crate::Lighting>,
    /// Named surface materials (scene declarations and api.material.set).
    pub materials: BTreeMap<String, crate::Material>,
}

impl World {
    #[cfg(feature = "dev-tools")]
    pub fn load_scene(&mut self, path: &Path) -> Result<(), Box<Diagnostic>> {
        let text =
            fs::read_to_string(path).map_err(|err| crate::scene::scene_read_failed(path, err))?;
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
        self.ui_cursor=None;
        self.ui_image_batches.clear();
        self.projected_geometry.clear();
        self.projected_frame=None;
        self.projected_world_hidden=false;
        self.heightfields.clear();
        self.geometry3d.clear();
        self.data_textures.clear();
        self.instances3d.clear();
        #[cfg(feature = "physics3d")]
        let physics3d = scene.physics3d;
        self.particles.definitions = crate::Shared::new(scene.particle_effects);
        self.shader_materials = crate::Shared::new(scene.shader_materials);
        self.physics2d.settings = scene.physics;
        self.lighting = scene.lighting;
        self.materials = scene.materials;
        self.camera = match scene.camera3d {
            Some(camera) => CameraState::from_perspective(camera),
            None => CameraState::from_orthographic(scene.camera),
        };
        for entity in scene.entities {
            self.entities.insert(entity.id.clone(), Self::entity_state(entity, self.frame, self.clip_start()));
        }
        #[cfg(feature = "physics3d")]
        {
            self.physics3d = physics3d.map(|scene| {
                let mut physics = crate::rigid3d::PhysicsWorld3D::default();
                physics
                    .set_gravity(scene.gravity)
                    .expect("validated gravity");
                for (id, body) in scene.bodies {
                    let transform = self.entities[&id]
                        .transform3d
                        .as_ref()
                        .expect("validated Transform3D");
                    physics
                        .add(
                            id,
                            body,
                            crate::rigid3d::Pose3D {
                                position: transform.position,
                                rotation: transform.rotation,
                            },
                        )
                        .expect("validated body");
                }
                physics
            });
        }
    }

    /// The first frame whose observation can show a clip started now.
    fn clip_start(&self) -> u64 {
        self.frame + u64::from(self.ticking)
    }

    /// Keep entity-attached sounds on their entity for this frame.
    ///
    /// The engine owns this because it owns where entities are; a game that had
    /// to write it would re-read every position every frame and still get the
    /// despawn case wrong.
    pub(crate) fn follow_audio_entities(&mut self) {
        if self
            .audio
            .loops
            .iter()
            .all(|source| source.entity.is_none())
        {
            return;
        }
        let frame = self.frame;
        let entities = &self.entities;
        self.audio
            .follow_entities(frame, |id| entities.get(id).map(|entity| entity.transform));
    }

}

#[cfg(test)]
mod tests {
    use super::{
        AudioBus, EntityState, PhysicsSettings, RigidBodyState, RigidBodyType, SceneFile,
        Camera3DData, Transform2DData, Vec2, Vec3, World,
    };
    #[cfg(feature = "physics2d")]
    use super::physics2d::resolve_circle_pair;
    use std::collections::BTreeMap;

    fn body(body_type: RigidBodyType, radius: f64) -> RigidBodyState {
        RigidBodyState {
            body_type,
            mass: 1.0,
            radius,
            velocity: Vec2::default(),
            restitution: 0.0,
        }
    }

    fn dynamic_body(velocity: Vec2) -> RigidBodyState {
        RigidBodyState {
            velocity,
            ..body(RigidBodyType::Dynamic, 0.5)
        }
    }

    fn entity(id: &str, x: f64, y: f64, rigidbody: RigidBodyState) -> EntityState {
        EntityState {
            id: id.to_string(),
            name: id.to_string(),
            transform: Vec2 { x, y },
            rotation: 0.0,
            scale: Vec2 { x: 1.0, y: 1.0 },
            transform3d: None,
            sprite: None,
                shader_material: None,
            sprite_uniforms: BTreeMap::new(),
            sprite_appearance: None,
            mesh3d: None,
            rigidbody: Some(rigidbody),
            animation: None,
            sprite_animation: None,
        }
    }

    fn world_with(entities: BTreeMap<String, EntityState>) -> World {
        World {
            ui_image_batches:BTreeMap::new(),ui_image_batch_revision:0,
            ui_cursor:None,projected_geometry:BTreeMap::new(),projected_frame:None,projected_revision:0,
            projected_viewport:Default::default(),projected_design:None,projected_world_hidden:false,
            application: Default::default(),
            network: Default::default(),
            heightfields: BTreeMap::new(),
            heightfield_revision: 0,
            geometry3d: BTreeMap::new(),
            geometry3d_revision: 0,
            data_textures: BTreeMap::new(),
            data_texture_revision: 0,
            shader_materials: Default::default(),
            instances3d: BTreeMap::new(),
            #[cfg(feature = "physics3d")]
            physics3d: None,
            frame: 0,
            ticking: false,
            time_seconds: 0.0,
            entities,
            physics2d: super::Physics2D {
                settings: PhysicsSettings {
                    gravity: Vec2 { x: 0.0, y: -9.8 },
                    ground_y: Some(0.0),
                    linear_damping: 0.0,
                    ground_friction: 0.0,
                },
                ..Default::default()
            },
            camera: super::CameraState::default(),
            effects: Vec::new(),
            next_effect_handle: 0,
            audio: AudioBus::default(),
            particles: crate::particle::ParticleWorld::default(),
            render_pipeline: None,
            lighting: None,
            materials: BTreeMap::new(),
        }
    }

    #[cfg(feature = "physics2d")]
    fn brute_pairs(world: &mut World) {
        world.physics2d.contacts.clear();
        let mut bodies = world.entities.iter_mut().collect::<Vec<_>>();
        for i in 0..bodies.len() {
            for j in i + 1..bodies.len() {
                let (left, right) = bodies.split_at_mut(j);
                let (left_id, left) = &mut left[i];
                let (right_id, right) = &mut right[0];
                resolve_circle_pair(left_id, left, right_id, right, &mut world.physics2d.contacts);
            }
        }
    }
    #[cfg(feature = "physics2d")]
    #[test]
    fn broadphase_matches_brute_solver_even_after_correction_creates_contacts() {
        for seed in 0..32 {
            let mut entities = BTreeMap::new();
            for i in 0..80 {
                let id = format!("body{i:04}");
                let mut body = dynamic_body(Vec2 {
                    x: (i % 5) as f64 - 2.0,
                    y: (i % 3) as f64 - 1.0,
                });
                body.radius = if i == 3 {
                    8.0
                } else {
                    0.1 + ((i * 13 + seed) % 11) as f64 * 0.12
                };
                if i % 7 == 0 {
                    body.body_type = RigidBodyType::Static;
                }
                entities.insert(
                    id.clone(),
                    entity(
                        &id,
                        ((i * 31 + seed * 17) % 101) as f64 * 0.1 - 5.0,
                        ((i * 43 + seed * 19) % 97) as f64 * 0.1 - 5.0,
                        body,
                    ),
                );
            }
            let mut grid = world_with(entities);
            grid.physics2d.settings.ground_y = None;
            let mut brute = grid.clone();
            for frame in 0..6 {
                grid.step_physics(0.0);
                brute_pairs(&mut brute);
                for id in grid.entities.keys() {
                    assert_eq!(
                        grid.entities[id].transform, brute.entities[id].transform,
                        "seed={seed} frame={frame} id={id}"
                    );
                    assert_eq!(
                        grid.entities[id].rigidbody.as_ref().unwrap().velocity,
                        brute.entities[id].rigidbody.as_ref().unwrap().velocity
                    );
                }
                assert_eq!(
                    serde_json::to_value(&grid.physics2d.contacts).unwrap(),
                    serde_json::to_value(&brute.physics2d.contacts).unwrap()
                );
            }
        }
    }
    #[cfg(feature = "physics2d")]
    #[test]
    #[ignore = "manual release physics-only timing; not an end-to-end FPS claim"]
    fn broadphase_benchmark() {
        for count in [250, 1000, 4000] {
            let mut entities = BTreeMap::new();
            for i in 0..count {
                let id = format!("body{i:05}");
                entities.insert(
                    id.clone(),
                    entity(
                        &id,
                        (i % 100) as f64 * 3.0,
                        (i / 100) as f64 * 3.0,
                        dynamic_body(Vec2::default()),
                    ),
                );
            }
            let mut grid = world_with(entities);
            grid.physics2d.settings.ground_y = None;
            let mut brute = grid.clone();
            let mut grid_times = Vec::new();
            let mut brute_times = Vec::new();
            for _ in 0..9 {
                let start = std::time::Instant::now();
                grid.step_physics(0.0);
                grid_times.push(start.elapsed().as_secs_f64() * 1000.0);
                let start = std::time::Instant::now();
                brute_pairs(&mut brute);
                brute_times.push(start.elapsed().as_secs_f64() * 1000.0);
            }
            grid_times.sort_by(f64::total_cmp);
            brute_times.sort_by(f64::total_cmp);
            println!(
                "{}",
                serde_json::json!({"bodies":count,"layout":"sparse 3-unit lattice, radius 0.5","samples":9,"broadphase_physics_median_ms":grid_times[4],"brute_collision_median_ms":brute_times[4],"brute_pairs":count*(count-1)/2})
            );
        }
    }

    /// The solver already knew every collision; a game just could not be told.
    #[cfg(feature = "physics2d")]
    #[test]
    fn a_resolved_collision_is_published_as_a_contact() {
        let mut entities = BTreeMap::new();
        entities.insert(
            "bird".to_string(),
            entity("bird", 0.0, 1.0, dynamic_body(Vec2 { x: 4.0, y: 0.0 })),
        );
        entities.insert(
            "pig".to_string(),
            entity("pig", 0.8, 1.0, dynamic_body(Vec2::default())),
        );
        let mut world = world_with(entities);
        world.physics2d.settings.ground_y = None;
        world.step_physics(1.0 / 60.0);

        let contact = world
            .physics2d
            .contacts
            .iter()
            .find(|contact| contact.a == "bird" && contact.b == "pig")
            .expect("the pair the solver just separated is reported");
        assert!(contact.penetration > 0.0, "{contact:?}");
        assert!(contact.impulse > 0.0, "an approaching pair carries impulse");
        assert!(contact.normal.x > 0.9, "normal points from a towards b");

        // A separated pair stops being reported rather than lingering.
        world.entities.get_mut("pig").unwrap().transform.x = 40.0;
        world.step_physics(1.0 / 60.0);
        assert!(world.physics2d.contacts.is_empty(), "{:?}", world.physics2d.contacts);
    }

    #[cfg(feature = "physics2d")]
    #[test]
    fn ground_friction_stops_a_landed_body_sliding_forever() {
        let mut entities = BTreeMap::new();
        entities.insert(
            "block".to_string(),
            entity("block", 0.0, 0.5, dynamic_body(Vec2 { x: 6.0, y: 0.0 })),
        );
        let mut frictionless = world_with(entities.clone());
        let mut with_friction = world_with(entities);
        with_friction.physics2d.settings.ground_friction = 8.0;
        for _ in 0..120 {
            frictionless.step_physics(1.0 / 60.0);
            with_friction.step_physics(1.0 / 60.0);
        }
        let sliding = frictionless.entities["block"].transform.x;
        let stopped = with_friction.entities["block"].transform.x;
        assert!(sliding > 10.0, "without friction a body keeps its velocity");
        assert!(
            stopped < sliding * 0.5,
            "friction took the horizontal speed"
        );
        assert!(
            with_friction.physics2d.ground_contacts.contains(&"block".to_string()),
            "a body resting on the ground is reported"
        );
    }

    #[cfg(feature = "physics2d")]
    #[test]
    fn despawn_removes_the_entity_and_its_contacts() {
        let mut entities = BTreeMap::new();
        entities.insert(
            "bird".to_string(),
            entity("bird", 0.0, 1.0, dynamic_body(Vec2 { x: 4.0, y: 0.0 })),
        );
        entities.insert(
            "pig".to_string(),
            entity("pig", 0.8, 1.0, dynamic_body(Vec2::default())),
        );
        let mut world = world_with(entities);
        world.physics2d.settings.ground_y = None;
        world.step_physics(1.0 / 60.0);
        assert!(!world.physics2d.contacts.is_empty());

        world.despawn("pig").unwrap();
        assert!(!world.entities.contains_key("pig"));
        assert!(world.physics2d.contacts.is_empty(), "{:?}", world.physics2d.contacts);
        assert_eq!(
            world.despawn("pig").unwrap_err(),
            "Entity 'pig' does not exist; cannot remove it."
        );
    }

    #[cfg(feature = "physics2d")]
    #[test]
    fn dynamic_body_falls_and_stops_on_ground() {
        let mut entities = BTreeMap::new();
        entities.insert(
            "ball".to_string(),
            entity("ball", 0.0, 3.0, body(RigidBodyType::Dynamic, 0.5)),
        );
        let mut world = world_with(entities);

        for _ in 0..120 {
            world.step_physics(1.0 / 60.0);
        }

        let ball = world.entities.get("ball").unwrap();
        assert!((ball.transform.y - 0.5).abs() < 0.000_001);
        assert_eq!(ball.rigidbody.as_ref().unwrap().velocity.y, 0.0);
    }

    #[cfg(feature = "physics2d")]
    #[test]
    fn dynamic_body_resolves_against_static_circle() {
        let mut entities = BTreeMap::new();
        entities.insert(
            "a".to_string(),
            entity("a", 0.0, 0.0, body(RigidBodyType::Dynamic, 0.5)),
        );
        entities.insert(
            "b".to_string(),
            entity("b", 0.75, 0.0, body(RigidBodyType::Static, 0.5)),
        );
        let mut world = world_with(entities);

        world.step_physics(0.0);

        let a = world.entities.get("a").unwrap();
        assert!(a.transform.x < 0.0);
    }

    #[test]
    fn sprite_size_defaults_to_unit_dimensions() {
        let scene: SceneFile = serde_json::from_str(
            r#"{"entities":[{"id":"player","sprite":{"asset":"asset://player"}}]}"#,
        )
        .unwrap();

        let sprite = scene.entities[0].sprite.as_ref().unwrap();
        assert_eq!(sprite.size, Vec2 { x: 1.0, y: 1.0 });
    }

    #[test]
    fn omitted_2d_visual_fields_keep_position_behavior_and_publish_defaults() {
        let scene: SceneFile = serde_json::from_str(
            r#"{"entities":[{"id":"player","transform":{"x":2.0,"y":3.0},"sprite":{"asset":"asset://player"}}]}"#,
        )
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
        assert_eq!(
            encoded["entities"]["player"]["sprite"]["layer"],
            -2147483648i64
        );

        let max_layer_scene: SceneFile = serde_json::from_value(serde_json::json!({
            "entities": [{
                "id": "top",
                "sprite": {"asset": "asset://top", "layer": 2147483647}
            }]
        }))
        .unwrap();
        assert_eq!(
            max_layer_scene.entities[0].sprite.as_ref().unwrap().layer,
            i32::MAX
        );
        let out_of_range = serde_json::from_value::<SceneFile>(serde_json::json!({
            "entities": [{
                "id": "invalid",
                "sprite": {"asset": "asset://invalid", "layer": 2147483648i64}
            }]
        }));
        assert!(
            out_of_range.is_err(),
            "layer must remain a portable signed32"
        );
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
                    if super::quantize_observation(number) != number { found.push(path) }
                }
                serde_json::Value::Array(items) => {
                    for item in items { unrounded(item, format!("{path}/*"), found) }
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
            let mut entity = entity(id, x + NOISE, y + 1.0 + NOISE, RigidBodyState {
                mass: 1.0 + NOISE,
                radius: 0.5 + NOISE,
                ..dynamic_body(Vec2 { x: NOISE, y: -NOISE })
            });
            entity.rotation = NOISE;
            entity.scale = Vec2 { x: 1.0 + NOISE, y: 1.0 + NOISE };
            entity.transform3d = Some(super::Transform3DData {
                position: Vec3 { x: NOISE, y: NOISE, z: NOISE },
                rotation: Vec3 { x: NOISE, y: NOISE, z: NOISE },
                scale: Vec3 { x: 1.0 + NOISE, y: 1.0 + NOISE, z: 1.0 + NOISE },
            });
            (id.to_string(), entity)
        };
        let mut world = world_with(BTreeMap::from([noisy("a", 0.0, 0.0), noisy("b", 0.3, 0.2)]));
        world.step_physics(1.0 / 60.0);
        world.camera.set_projection("perspective").unwrap();
        world.camera.set_perspective(Camera3DData {
            position: Vec3 { x: NOISE, y: 1.0 + NOISE, z: 5.0 + NOISE },
            target: Vec3 { x: NOISE, y: NOISE, z: NOISE },
            fov_degrees: 60.0 + NOISE,
            curvature: NOISE,
            ..Camera3DData::default()
        }).unwrap();
        world.spawn_effect("asset://spark", Vec2 { x: NOISE, y: NOISE }, Some(1.0 + NOISE), Some(NOISE)).unwrap();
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
        for part in ["/camera3d", "/entities/a/rigidbody", "/entities/a/transform3d", "/effects/0", "/contacts/0", "/audio_events/0", "/audio_loops/0"] {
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
        entities.insert(
            "player".to_string(),
            entity("player", 2.0, 3.0, dynamic_body(Vec2::default())),
        );
        let mut world = world_with(entities);
        let original = Transform2DData {
            position: Vec2 { x: 2.0, y: 3.0 },
            rotation: 0.25,
            scale: Vec2 { x: 1.5, y: 0.75 },
        };
        world.set_transform2d("player", original.clone()).unwrap();

        let invalid = Transform2DData {
            scale: Vec2 { x: 0.0, y: 1.0 },
            ..original.clone()
        };
        let error = world.set_transform2d("player", invalid).unwrap_err();
        assert!(error.contains("scale"), "{error}");
        assert_eq!(world.get_transform2d("player").unwrap(), original);

        let invalid = Transform2DData {
            rotation: f64::NAN,
            ..original.clone()
        };
        let error = world.set_transform2d("player", invalid).unwrap_err();
        assert!(error.contains("rotation"), "{error}");
        assert_eq!(world.get_transform2d("player").unwrap(), original);
    }

    #[test]
    fn non_finite_runtime_vectors_are_rejected_before_world_mutation() {
        let mut entities = BTreeMap::new();
        entities.insert(
            "player".to_string(),
            entity("player", 2.0, 3.0, dynamic_body(Vec2 { x: 4.0, y: 5.0 })),
        );
        let mut world = world_with(entities);
        let original_position = world.get_transform2d("player").unwrap().position;
        let original_velocity = world.get_velocity("player").unwrap();
        let original_camera = world.camera.position2d();

        let error = world
            .set_position(
                "player",
                Vec2 {
                    x: f64::NAN,
                    y: 0.0,
                },
            )
            .unwrap_err();
        assert!(error.contains("RUNTIME_VEC2_INVALID"), "{error}");
        assert_eq!(
            world.get_transform2d("player").unwrap().position,
            original_position
        );

        let error = world
            .set_velocity(
                "player",
                Vec2 {
                    x: f64::INFINITY,
                    y: 0.0,
                },
            )
            .unwrap_err();
        assert!(error.contains("RUNTIME_VEC2_INVALID"), "{error}");
        assert_eq!(world.get_velocity("player").unwrap(), original_velocity);

        let error = world
            .apply_impulse(
                "player",
                Vec2 {
                    x: 0.0,
                    y: f64::NEG_INFINITY,
                },
            )
            .unwrap_err();
        assert!(error.contains("RUNTIME_VEC2_INVALID"), "{error}");
        assert_eq!(world.get_velocity("player").unwrap(), original_velocity);

        let error = world
            .camera.set_position2d(Vec2 {
                x: f64::NAN,
                y: 1.0,
            })
            .unwrap_err();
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
        assert_eq!(world.physics2d.settings.gravity, Vec2 { x: 0.0, y: -3.0 });
        assert_eq!(world.camera.position2d(), Vec2 { x: 4.0, y: 5.0 });
        assert!(world.entities.contains_key("player"));
        assert!(!world.entities.contains_key("bad"));
    }

    #[test]
    fn camera_projection_switch_keeps_one_state_and_preserves_mode_settings() {
        let mut world = World::default();
        world
            .camera.set_position2d(Vec2 { x: 4.0, y: 5.0 })
            .unwrap();
        world.camera.set_orthographic_size(6.0).unwrap();
        world.camera.set_projection("perspective").unwrap();
        world
            .camera.set_perspective(Camera3DData {
                position: Vec3 {
                    x: 4.0,
                    y: 5.0,
                    z: 12.0,
                },
                target: Vec3 {
                    x: 4.0,
                    y: 5.0,
                    z: 0.0,
                },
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

    #[cfg(feature = "physics2d")]
    #[test]
    fn visual_transform_does_not_change_physics_position_velocity_or_contacts() {
        let mut entities = BTreeMap::new();
        entities.insert(
            "bird".to_string(),
            entity("bird", 0.0, 1.0, dynamic_body(Vec2 { x: 4.0, y: 0.0 })),
        );
        entities.insert(
            "pig".to_string(),
            entity("pig", 0.8, 1.0, dynamic_body(Vec2::default())),
        );

        let mut baseline = world_with(entities.clone());
        baseline.physics2d.settings.ground_y = Some(0.0);
        let mut visual_only = world_with(entities);
        visual_only.physics2d.settings.ground_y = Some(0.0);
        visual_only.entities.get_mut("bird").unwrap().rotation = 1.25;
        visual_only.entities.get_mut("bird").unwrap().scale = Vec2 { x: 2.0, y: 0.5 };
        visual_only.entities.get_mut("pig").unwrap().rotation = -0.75;
        visual_only.entities.get_mut("pig").unwrap().scale = Vec2 { x: 0.75, y: 1.75 };

        let mut saw_contact = false;
        let mut saw_ground_contact = false;
        for frame in 0..120 {
            baseline.step_physics(1.0 / 60.0);
            visual_only.step_physics(1.0 / 60.0);

            saw_contact |= !baseline.physics2d.contacts.is_empty();
            saw_ground_contact |= !baseline.physics2d.ground_contacts.is_empty();
            assert_eq!(
                visual_only.physics2d.contacts, baseline.physics2d.contacts,
                "contacts at frame {frame}"
            );
            assert_eq!(
                visual_only.physics2d.ground_contacts, baseline.physics2d.ground_contacts,
                "ground contacts at frame {frame}"
            );
            for id in ["bird", "pig"] {
                let expected = &baseline.entities[id];
                let actual = &visual_only.entities[id];
                assert_eq!(
                    actual.transform, expected.transform,
                    "position for {id} at frame {frame}"
                );
                assert_eq!(
                    actual.rigidbody.as_ref().unwrap().velocity,
                    expected.rigidbody.as_ref().unwrap().velocity,
                    "velocity for {id} at frame {frame}"
                );
            }
        }
        assert!(
            saw_contact,
            "the regression must exercise an entity contact"
        );
        assert!(
            saw_ground_contact,
            "the regression must exercise a ground contact"
        );
        assert_ne!(
            visual_only.snapshot().entities["bird"].rotation,
            baseline.snapshot().entities["bird"].rotation
        );
        assert_ne!(
            visual_only.snapshot().entities["bird"].scale,
            baseline.snapshot().entities["bird"].scale
        );
    }

    #[test]
    fn invalid_sprite_size_is_rejected_with_semantic_diagnostic() {
        let scene: SceneFile = serde_json::from_str(
            r#"{"entities":[{"id":"player","sprite":{"asset":"asset://player","size":{"x":0.0,"y":1.0}}}]}"#,
        )
        .unwrap();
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
