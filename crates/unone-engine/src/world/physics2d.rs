//! 2D rigid bodies: their state, contacts, and the fixed step that integrates, lands on the ground and resolves overlaps.

use serde::Serialize;

#[cfg(feature = "physics2d")]
use std::collections::BTreeMap;

use super::Entities;
#[cfg(feature = "physics2d")]
use super::EntityState;
use crate::{
    scene::{PhysicsSettings, RigidBodyType},
    values::{Vec2, quantize_observation, quantize_vec2, validate_vec2},
};

/// Two bodies that touched during a physics step.
///
/// The solver already computes all of this and used to discard it, so a game
/// could be told nothing about the collision the engine had just resolved. Ids
/// are ordered, so the same pair reads the same way every frame.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Contact {
    pub a: String,
    pub b: String,
    /// Unit normal pointing from `a` towards `b`.
    pub normal: Vec2,
    /// How far the two overlapped before the solver separated them.
    pub penetration: f64,
    /// Impulse the solver applied along the normal. Zero when the pair was
    /// already separating, which is how a resting stack reads.
    pub impulse: f64,
}

#[derive(Debug, Clone)]
pub(crate) struct RigidBodyState {
    pub body_type: RigidBodyType,
    pub mass: f64,
    pub radius: f64,
    pub velocity: Vec2,
    pub restitution: f64,
}

impl Contact {
    /// This contact as an observation shows it, its numbers quantized.
    fn observed(&self) -> Self {
        Contact {
            a: self.a.clone(),
            b: self.b.clone(),
            normal: quantize_vec2(self.normal),
            penetration: quantize_observation(self.penetration),
            impulse: quantize_observation(self.impulse),
        }
    }
}

/// The 2D simulation's own state. Bodies live on their entities.
#[derive(Debug, Clone, Default)]
pub(crate) struct Physics2D {
    settings: PhysicsSettings,
    /// Contacts from the most recent step, rebuilt every frame.
    contacts: Vec<Contact>,
    ground_contacts: Vec<String>,
}

impl Physics2D {
    /// A scene's settings; the last contacts stay until the next step.
    pub(super) fn set_scene(&mut self, settings: PhysicsSettings) {
        self.settings = settings;
    }

    #[cfg(test)]
    pub(super) fn settings(&self) -> &PhysicsSettings {
        &self.settings
    }

    /// The last step's contacts, and the entities on the ground, as an observation shows them.
    pub(super) fn observed(&self) -> (Vec<Contact>, Vec<String>) {
        (self.contacts.iter().map(Contact::observed).collect(), self.ground_contacts.clone())
    }

    /// Drops a removed entity from this frame's contacts.
    pub(super) fn forget(&mut self, id: &str) {
        self.contacts.retain(|contact| contact.a != id && contact.b != id);
        self.ground_contacts.retain(|entity| entity != id);
    }

    /// One fixed step: gravity and damping, then the ground, then overlaps.
    /// The contacts describe this step only.
    #[cfg(feature = "physics2d")]
    pub(super) fn step(&mut self, dt: f64, entities: &mut Entities) {
        let entities = entities.all_mut();
        self.contacts.clear();
        self.ground_contacts.clear();
        self.integrate(dt, entities);
        if let Some(ground_y) = self.settings.ground_y {
            self.ground_contacts = self.land(ground_y, dt, entities);
        }
        self.resolve_overlaps(entities);
    }

    /// Moves dynamic bodies by gravity and linear damping.
    #[cfg(feature = "physics2d")]
    fn integrate(&self, dt: f64, entities: &mut BTreeMap<String, EntityState>) {
        let damping = (1.0 - self.settings.linear_damping * dt).clamp(0.0, 1.0);
        for entity in entities.values_mut() {
            let Some(body) = &mut entity.rigidbody else {
                continue;
            };
            if body.body_type == RigidBodyType::Dynamic {
                body.velocity.x += self.settings.gravity.x * dt;
                body.velocity.y += self.settings.gravity.y * dt;
                body.velocity.x *= damping;
                body.velocity.y *= damping;
                entity.transform.x += body.velocity.x * dt;
                entity.transform.y += body.velocity.y * dt;
            }
        }
    }

    /// Stops dynamic bodies at the ground line, with bounce and friction, and
    /// returns the ids that touch it.
    #[cfg(feature = "physics2d")]
    fn land(&self, ground_y: f64, dt: f64, entities: &mut BTreeMap<String, EntityState>) -> Vec<String> {
        let friction = (1.0 - self.settings.ground_friction * dt).clamp(0.0, 1.0);
        let mut touched = Vec::new();
        for (id, entity) in entities.iter_mut() {
            let Some(body) = &mut entity.rigidbody else {
                continue;
            };
            if body.body_type == RigidBodyType::Dynamic && entity.transform.y - body.radius < ground_y {
                entity.transform.y = ground_y + body.radius;
                if body.velocity.y < 0.0 {
                    body.velocity.y = -body.velocity.y * body.restitution;
                    if body.velocity.y.abs() < 0.01 {
                        body.velocity.y = 0.0;
                    }
                }
                body.velocity.x *= friction;
                if body.velocity.x.abs() < 0.01 {
                    body.velocity.x = 0.0;
                }
                touched.push(id.clone());
            }
        }
        touched
    }

    /// Pushes overlapping bodies apart one pair at a time, recording a contact
    /// for each. A resolved pair moves both bodies in the grid before the next
    /// candidates are taken.
    #[cfg(feature = "physics2d")]
    fn resolve_overlaps(&mut self, entities: &mut BTreeMap<String, EntityState>) {
        // Visual-only entities cannot collide. Keep them out of the pair list
        // so the common scene case does not pay for O(n²) no-op resolver calls.
        // BTreeMap iteration keeps the candidate order deterministic.
        let mut bodies: Vec<(&String, &mut EntityState)> = entities.iter_mut().filter(|(_, entity)| entity.rigidbody.is_some()).collect();
        let circles = bodies.iter().map(|(_, entity)| (entity.transform, entity.rigidbody.as_ref().unwrap().radius)).collect::<Vec<_>>();
        let mut grid = crate::broadphase::CircleGrid::new(&circles);
        let contacts = &mut self.contacts;
        for left_index in 0..bodies.len() {
            let mut seen = std::collections::BTreeSet::new();
            let mut pending = std::collections::BTreeSet::new();
            grid.extend_candidates(left_index, &mut seen, &mut pending, left_index);
            while let Some(right_index) = pending.pop_first() {
                let (left_slice, right_slice) = bodies.split_at_mut(right_index);
                let (left_id, left_entity) = &mut left_slice[left_index];
                let (right_id, right_entity) = &mut right_slice[0];
                if resolve_circle_pair(left_id, left_entity, right_id, right_entity, contacts) {
                    for index in [left_index, right_index] {
                        let (_, entity) = &bodies[index];
                        grid.update(index, entity.transform, entity.rigidbody.as_ref().unwrap().radius);
                    }
                    grid.extend_candidates(left_index, &mut seen, &mut pending, right_index);
                }
            }
        }
    }
}

/// Two bodies whose circles overlap: the push-apart direction and depth, and
/// how their masses and velocities share the response. Read before either
/// body moves.
#[cfg(feature = "physics2d")]
struct Overlap {
    normal: Vec2,
    penetration: f64,
    left_inverse_mass: f64,
    right_inverse_mass: f64,
    inverse_mass_sum: f64,
    relative_velocity: Vec2,
    restitution: f64,
}

#[cfg(feature = "physics2d")]
fn resolve_circle_pair(
    left_id: &str,
    left: &mut EntityState,
    right_id: &str,
    right: &mut EntityState,
    contacts: &mut Vec<Contact>,
) -> bool {
    // Ids arrive in sorted order from the caller, so a pair always reads
    // the same way and the contact list stays deterministic.
    let Some(overlap) = circle_overlap(left, right) else {
        return false;
    };
    let (impulse_magnitude, correction, impulse) = overlap.response();
    contacts.push(Contact {
        a: left_id.to_string(),
        b: right_id.to_string(),
        normal: overlap.normal,
        penetration: overlap.penetration,
        impulse: impulse_magnitude,
    });
    push_apart(left, right, &overlap, correction, impulse);
    true
}

/// How two bodies overlap, or None when they do not touch or neither can move.
#[cfg(feature = "physics2d")]
fn circle_overlap(left: &EntityState, right: &EntityState) -> Option<Overlap> {
    let (Some(left_body), Some(right_body)) = (&left.rigidbody, &right.rigidbody) else {
        return None;
    };
    if left_body.body_type == RigidBodyType::Static && right_body.body_type == RigidBodyType::Static {
        return None;
    }
    let delta = Vec2 { x: right.transform.x - left.transform.x, y: right.transform.y - left.transform.y };
    let distance_squared = delta.x * delta.x + delta.y * delta.y;
    let (distance, normal) = if distance_squared <= f64::EPSILON {
        (0.0, Vec2 { x: 1.0, y: 0.0 })
    } else {
        let distance = distance_squared.sqrt();
        (distance, Vec2 { x: delta.x / distance, y: delta.y / distance })
    };
    let penetration = left_body.radius + right_body.radius - distance;
    if penetration <= 0.0 {
        return None;
    }

    let left_inverse_mass = if left_body.body_type == RigidBodyType::Dynamic { 1.0 / left_body.mass } else { 0.0 };
    let right_inverse_mass = if right_body.body_type == RigidBodyType::Dynamic { 1.0 / right_body.mass } else { 0.0 };
    let inverse_mass_sum = left_inverse_mass + right_inverse_mass;
    if inverse_mass_sum <= 0.0 {
        return None;
    }

    let left_velocity = left_body.velocity;
    let right_velocity = right_body.velocity;
    Some(Overlap {
        normal,
        penetration,
        left_inverse_mass,
        right_inverse_mass,
        inverse_mass_sum,
        relative_velocity: Vec2 { x: right_velocity.x - left_velocity.x, y: right_velocity.y - left_velocity.y },
        restitution: (left_body.restitution + right_body.restitution) * 0.5,
    })
}

#[cfg(feature = "physics2d")]
impl Overlap {
    /// The impulse along the normal (none while the bodies already separate)
    /// and the positional correction that removes most of the penetration.
    /// Returns the impulse's magnitude, the correction and the impulse.
    fn response(&self) -> (f64, Vec2, Vec2) {
        let normal = self.normal;
        let relative_velocity = self.relative_velocity;
        let velocity_along_normal = relative_velocity.x * normal.x + relative_velocity.y * normal.y;
        let impulse_magnitude =
            if velocity_along_normal < 0.0 { -(1.0 + self.restitution) * velocity_along_normal / self.inverse_mass_sum } else { 0.0 };
        let correction_magnitude = self.penetration * 0.8 / self.inverse_mass_sum;
        let correction = Vec2 { x: normal.x * correction_magnitude, y: normal.y * correction_magnitude };
        let impulse = Vec2 { x: normal.x * impulse_magnitude, y: normal.y * impulse_magnitude };
        (impulse_magnitude, correction, impulse)
    }
}

/// Moves each dynamic body by its inverse-mass share of the correction and
/// the impulse; a static body does not move.
#[cfg(feature = "physics2d")]
fn push_apart(left: &mut EntityState, right: &mut EntityState, overlap: &Overlap, correction: Vec2, impulse: Vec2) {
    if let Some(body) = &mut left.rigidbody
        && body.body_type == RigidBodyType::Dynamic
    {
        left.transform.x -= correction.x * overlap.left_inverse_mass;
        left.transform.y -= correction.y * overlap.left_inverse_mass;
        body.velocity.x -= impulse.x * overlap.left_inverse_mass;
        body.velocity.y -= impulse.y * overlap.left_inverse_mass;
    }
    if let Some(body) = &mut right.rigidbody
        && body.body_type == RigidBodyType::Dynamic
    {
        right.transform.x += correction.x * overlap.right_inverse_mass;
        right.transform.y += correction.y * overlap.right_inverse_mass;
        body.velocity.x += impulse.x * overlap.right_inverse_mass;
        body.velocity.y += impulse.y * overlap.right_inverse_mass;
    }
}

impl Entities {
    pub(crate) fn velocity(&self, id: &str) -> Result<Vec2, String> {
        let entity = self.known(id)?;
        entity.rigidbody.as_ref().map(|body| body.velocity).ok_or_else(|| format!("Entity '{id}' has no RigidBody2D."))
    }

    pub(crate) fn set_velocity(&mut self, id: &str, velocity: Vec2) -> Result<(), String> {
        validate_vec2(velocity, "RigidBody2D velocity").map_err(|diagnostic| format!("{}: {}", diagnostic.code, diagnostic.explanation))?;
        let entity = self.known_mut(id)?;
        let body = entity.rigidbody.as_mut().ok_or_else(|| format!("Entity '{id}' has no RigidBody2D."))?;
        body.velocity = velocity;
        Ok(())
    }

    pub(crate) fn apply_impulse(&mut self, id: &str, impulse: Vec2) -> Result<(), String> {
        validate_vec2(impulse, "RigidBody2D impulse").map_err(|diagnostic| format!("{}: {}", diagnostic.code, diagnostic.explanation))?;
        let entity = self.known_mut(id)?;
        let body = entity.rigidbody.as_mut().ok_or_else(|| format!("Entity '{id}' has no RigidBody2D."))?;
        if body.body_type == RigidBodyType::Static {
            return Err(format!("Entity '{id}' is static and cannot receive an impulse."));
        }
        body.velocity.x += impulse.x / body.mass;
        body.velocity.y += impulse.y / body.mass;
        Ok(())
    }
}

#[cfg(test)]
pub(super) mod tests {
    #[cfg(feature = "physics2d")]
    use super::resolve_circle_pair;
    use super::{Entities, Physics2D, RigidBodyState};
    use crate::{
        scene::{PhysicsSettings, RigidBodyType},
        values::Vec2,
        world::{EntityState, World},
    };
    use std::collections::BTreeMap;

    pub fn body(body_type: RigidBodyType, radius: f64) -> RigidBodyState {
        RigidBodyState { body_type, mass: 1.0, radius, velocity: Vec2::default(), restitution: 0.0 }
    }

    pub fn dynamic_body(velocity: Vec2) -> RigidBodyState {
        RigidBodyState { velocity, ..body(RigidBodyType::Dynamic, 0.5) }
    }

    pub fn entity(id: &str, x: f64, y: f64, rigidbody: RigidBodyState) -> EntityState {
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

    /// A world of these entities, on ground at 0.
    pub fn world_with(entities: BTreeMap<String, EntityState>) -> World {
        let mut physics2d = Physics2D::default();
        physics2d.set_scene(PhysicsSettings {
            gravity: Vec2 { x: 0.0, y: -9.8 },
            ground_y: Some(0.0),
            linear_damping: 0.0,
            ground_friction: 0.0,
        });
        World { entities: Entities::of(entities), physics2d, ..Default::default() }
    }

    #[cfg(feature = "physics2d")]
    fn brute_pairs(world: &mut World) {
        world.physics2d.contacts.clear();
        let mut bodies = world.entities.all_mut().iter_mut().collect::<Vec<_>>();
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
                let mut body = dynamic_body(Vec2 { x: (i % 5) as f64 - 2.0, y: (i % 3) as f64 - 1.0 });
                body.radius = if i == 3 { 8.0 } else { 0.1 + ((i * 13 + seed) % 11) as f64 * 0.12 };
                if i % 7 == 0 {
                    body.body_type = RigidBodyType::Static;
                }
                entities.insert(
                    id.clone(),
                    entity(&id, ((i * 31 + seed * 17) % 101) as f64 * 0.1 - 5.0, ((i * 43 + seed * 19) % 97) as f64 * 0.1 - 5.0, body),
                );
            }
            let mut grid = world_with(entities);
            grid.physics2d.settings.ground_y = None;
            let mut brute = grid.clone();
            for frame in 0..6 {
                grid.step_physics(0.0);
                brute_pairs(&mut brute);
                for id in grid.entities.all().keys() {
                    assert_eq!(
                        grid.entities.get(id).unwrap().transform,
                        brute.entities.get(id).unwrap().transform,
                        "seed={seed} frame={frame} id={id}"
                    );
                    assert_eq!(
                        grid.entities.get(id).unwrap().rigidbody.as_ref().unwrap().velocity,
                        brute.entities.get(id).unwrap().rigidbody.as_ref().unwrap().velocity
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
                entities.insert(id.clone(), entity(&id, (i % 100) as f64 * 3.0, (i / 100) as f64 * 3.0, dynamic_body(Vec2::default())));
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
        entities.insert("bird".to_string(), entity("bird", 0.0, 1.0, dynamic_body(Vec2 { x: 4.0, y: 0.0 })));
        entities.insert("pig".to_string(), entity("pig", 0.8, 1.0, dynamic_body(Vec2::default())));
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
        entities.insert("block".to_string(), entity("block", 0.0, 0.5, dynamic_body(Vec2 { x: 6.0, y: 0.0 })));
        let mut frictionless = world_with(entities.clone());
        let mut with_friction = world_with(entities);
        with_friction.physics2d.settings.ground_friction = 8.0;
        for _ in 0..120 {
            frictionless.step_physics(1.0 / 60.0);
            with_friction.step_physics(1.0 / 60.0);
        }
        let sliding = frictionless.entities.get("block").unwrap().transform.x;
        let stopped = with_friction.entities.get("block").unwrap().transform.x;
        assert!(sliding > 10.0, "without friction a body keeps its velocity");
        assert!(stopped < sliding * 0.5, "friction took the horizontal speed");
        assert!(with_friction.physics2d.ground_contacts.contains(&"block".to_string()), "a body resting on the ground is reported");
    }

    #[cfg(feature = "physics2d")]
    #[test]
    fn despawn_removes_the_entity_and_its_contacts() {
        let mut entities = BTreeMap::new();
        entities.insert("bird".to_string(), entity("bird", 0.0, 1.0, dynamic_body(Vec2 { x: 4.0, y: 0.0 })));
        entities.insert("pig".to_string(), entity("pig", 0.8, 1.0, dynamic_body(Vec2::default())));
        let mut world = world_with(entities);
        world.physics2d.settings.ground_y = None;
        world.step_physics(1.0 / 60.0);
        assert!(!world.physics2d.contacts.is_empty());

        world.despawn("pig").unwrap();
        assert!(!world.entities.contains("pig"));
        assert!(world.physics2d.contacts.is_empty(), "{:?}", world.physics2d.contacts);
        assert_eq!(world.despawn("pig").unwrap_err(), "Entity 'pig' does not exist; cannot remove it.");
    }

    #[cfg(feature = "physics2d")]
    #[test]
    fn dynamic_body_falls_and_stops_on_ground() {
        let mut entities = BTreeMap::new();
        entities.insert("ball".to_string(), entity("ball", 0.0, 3.0, body(RigidBodyType::Dynamic, 0.5)));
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
        entities.insert("a".to_string(), entity("a", 0.0, 0.0, body(RigidBodyType::Dynamic, 0.5)));
        entities.insert("b".to_string(), entity("b", 0.75, 0.0, body(RigidBodyType::Static, 0.5)));
        let mut world = world_with(entities);

        world.step_physics(0.0);

        let a = world.entities.get("a").unwrap();
        assert!(a.transform.x < 0.0);
    }

    #[cfg(feature = "physics2d")]
    #[test]
    fn visual_transform_does_not_change_physics_position_velocity_or_contacts() {
        let mut entities = BTreeMap::new();
        entities.insert("bird".to_string(), entity("bird", 0.0, 1.0, dynamic_body(Vec2 { x: 4.0, y: 0.0 })));
        entities.insert("pig".to_string(), entity("pig", 0.8, 1.0, dynamic_body(Vec2::default())));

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
            assert_eq!(visual_only.physics2d.contacts, baseline.physics2d.contacts, "contacts at frame {frame}");
            assert_eq!(visual_only.physics2d.ground_contacts, baseline.physics2d.ground_contacts, "ground contacts at frame {frame}");
            for id in ["bird", "pig"] {
                let expected = &baseline.entities.get(id).unwrap();
                let actual = &visual_only.entities.get(id).unwrap();
                assert_eq!(actual.transform, expected.transform, "position for {id} at frame {frame}");
                assert_eq!(
                    actual.rigidbody.as_ref().unwrap().velocity,
                    expected.rigidbody.as_ref().unwrap().velocity,
                    "velocity for {id} at frame {frame}"
                );
            }
        }
        assert!(saw_contact, "the regression must exercise an entity contact");
        assert!(saw_ground_contact, "the regression must exercise a ground contact");
        assert_ne!(visual_only.snapshot().entities["bird"].rotation, baseline.snapshot().entities["bird"].rotation);
        assert_ne!(visual_only.snapshot().entities["bird"].scale, baseline.snapshot().entities["bird"].scale);
    }
}
