//! 2D rigid bodies: body data, the world's physics settings, contacts, and
//! the fixed step that integrates, lands on the ground and resolves overlaps.

use serde::{Deserialize, Serialize};

#[cfg(feature = "physics2d")]
use std::collections::BTreeMap;

#[cfg(any(feature = "physics2d", test))]
use super::EntityState;
use super::{Vec2, World, math::quantize_observation, validate_vec2};

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum RigidBodyType {
    #[default]
    Dynamic,
    Static,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct RigidBody2DData {
    #[serde(default)]
    pub body_type: RigidBodyType,
    #[serde(default = "default_mass")]
    pub mass: f64,
    #[serde(default = "default_radius")]
    pub radius: f64,
    #[serde(default)]
    pub velocity: Vec2,
    #[serde(default)]
    pub restitution: f64,
}

fn default_mass() -> f64 {
    1.0
}

fn default_radius() -> f64 {
    0.5
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct PhysicsSettings {
    #[serde(default = "default_gravity")]
    pub gravity: Vec2,
    #[serde(default)]
    pub ground_y: Option<f64>,
    /// Velocity lost per second by every dynamic body, as a fraction.
    ///
    /// Defaults to none, which is what this engine simulated before the field
    /// existed: a body keeps its velocity forever unless something takes it.
    #[serde(default)]
    pub linear_damping: f64,
    /// Horizontal velocity lost per second while a body rests on the ground.
    ///
    /// Without it a landed body slides the length of the level, which silently
    /// turns a miss into a hit.
    #[serde(default)]
    pub ground_friction: f64,
}

fn default_gravity() -> Vec2 {
    Vec2 { x: 0.0, y: -9.8 }
}

impl Default for PhysicsSettings {
    fn default() -> Self {
        Self {
            gravity: default_gravity(),
            ground_y: None,
            linear_damping: 0.0,
            ground_friction: 0.0,
        }
    }
}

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
    pub(super) fn observed(&self) -> Self {
        Contact {
            a: self.a.clone(),
            b: self.b.clone(),
            normal: Vec2 {
                x: quantize_observation(self.normal.x),
                y: quantize_observation(self.normal.y),
            },
            penetration: quantize_observation(self.penetration),
            impulse: quantize_observation(self.impulse),
        }
    }
}

/// The 2D simulation's own state. Bodies live on their entities.
#[derive(Debug, Clone, Default)]
pub(crate) struct Physics2D {
    pub(super) settings: PhysicsSettings,
    /// Contacts from the most recent step, rebuilt every frame.
    pub(super) contacts: Vec<Contact>,
    pub(super) ground_contacts: Vec<String>,
}

impl Physics2D {
    /// Drops a removed entity from this frame's contacts.
    pub(super) fn forget(&mut self, id: &str) {
        self.contacts
            .retain(|contact| contact.a != id && contact.b != id);
        self.ground_contacts.retain(|entity| entity != id);
    }

    /// One fixed step: gravity and damping, then the ground, then overlaps.
    /// The contacts describe this step only.
    #[cfg(feature = "physics2d")]
    pub(super) fn step(&mut self, dt: f64, entities: &mut BTreeMap<String, EntityState>) {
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
            if body.body_type == RigidBodyType::Dynamic
                && entity.transform.y - body.radius < ground_y
            {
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
        let mut bodies: Vec<(&String, &mut EntityState)> = entities
            .iter_mut()
            .filter(|(_, entity)| entity.rigidbody.is_some())
            .collect();
        let circles = bodies
            .iter()
            .map(|(_, entity)| (entity.transform, entity.rigidbody.as_ref().unwrap().radius))
            .collect::<Vec<_>>();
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
                        grid.update(
                            index,
                            entity.transform,
                            entity.rigidbody.as_ref().unwrap().radius,
                        );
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
#[cfg(any(feature = "physics2d", test))]
struct Overlap {
    normal: Vec2,
    penetration: f64,
    left_inverse_mass: f64,
    right_inverse_mass: f64,
    inverse_mass_sum: f64,
    relative_velocity: Vec2,
    restitution: f64,
}

#[cfg(any(feature = "physics2d", test))]
pub(super) fn resolve_circle_pair(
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
#[cfg(any(feature = "physics2d", test))]
fn circle_overlap(left: &EntityState, right: &EntityState) -> Option<Overlap> {
    let (Some(left_body), Some(right_body)) = (&left.rigidbody, &right.rigidbody) else {
        return None;
    };
    if left_body.body_type == RigidBodyType::Static && right_body.body_type == RigidBodyType::Static
    {
        return None;
    }
    let delta = Vec2 {
        x: right.transform.x - left.transform.x,
        y: right.transform.y - left.transform.y,
    };
    let distance_squared = delta.x * delta.x + delta.y * delta.y;
    let (distance, normal) = if distance_squared <= f64::EPSILON {
        (0.0, Vec2 { x: 1.0, y: 0.0 })
    } else {
        let distance = distance_squared.sqrt();
        (
            distance,
            Vec2 {
                x: delta.x / distance,
                y: delta.y / distance,
            },
        )
    };
    let penetration = left_body.radius + right_body.radius - distance;
    if penetration <= 0.0 {
        return None;
    }

    let left_inverse_mass = if left_body.body_type == RigidBodyType::Dynamic {
        1.0 / left_body.mass
    } else {
        0.0
    };
    let right_inverse_mass = if right_body.body_type == RigidBodyType::Dynamic {
        1.0 / right_body.mass
    } else {
        0.0
    };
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
        relative_velocity: Vec2 {
            x: right_velocity.x - left_velocity.x,
            y: right_velocity.y - left_velocity.y,
        },
        restitution: (left_body.restitution + right_body.restitution) * 0.5,
    })
}

#[cfg(any(feature = "physics2d", test))]
impl Overlap {
    /// The impulse along the normal (none while the bodies already separate)
    /// and the positional correction that removes most of the penetration.
    /// Returns the impulse's magnitude, the correction and the impulse.
    fn response(&self) -> (f64, Vec2, Vec2) {
        let normal = self.normal;
        let relative_velocity = self.relative_velocity;
        let velocity_along_normal = relative_velocity.x * normal.x + relative_velocity.y * normal.y;
        let impulse_magnitude = if velocity_along_normal < 0.0 {
            -(1.0 + self.restitution) * velocity_along_normal / self.inverse_mass_sum
        } else {
            0.0
        };
        let correction_magnitude = self.penetration * 0.8 / self.inverse_mass_sum;
        let correction = Vec2 {
            x: normal.x * correction_magnitude,
            y: normal.y * correction_magnitude,
        };
        let impulse = Vec2 {
            x: normal.x * impulse_magnitude,
            y: normal.y * impulse_magnitude,
        };
        (impulse_magnitude, correction, impulse)
    }
}

/// Moves each dynamic body by its inverse-mass share of the correction and
/// the impulse; a static body does not move.
#[cfg(any(feature = "physics2d", test))]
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

impl World {
    pub(crate) fn get_velocity(&self, id: &str) -> Result<Vec2, String> {
        let entity = self
            .entities
            .get(id)
            .ok_or_else(|| format!("Entity '{id}' does not exist."))?;
        entity
            .rigidbody
            .as_ref()
            .map(|body| body.velocity)
            .ok_or_else(|| format!("Entity '{id}' has no RigidBody2D."))
    }

    pub(crate) fn set_velocity(&mut self, id: &str, velocity: Vec2) -> Result<(), String> {
        validate_vec2(velocity, "RigidBody2D velocity")
            .map_err(|diagnostic| format!("{}: {}", diagnostic.code, diagnostic.explanation))?;
        let entity = self
            .entities
            .get_mut(id)
            .ok_or_else(|| format!("Entity '{id}' does not exist."))?;
        let body = entity
            .rigidbody
            .as_mut()
            .ok_or_else(|| format!("Entity '{id}' has no RigidBody2D."))?;
        body.velocity = velocity;
        Ok(())
    }

    pub(crate) fn apply_impulse(&mut self, id: &str, impulse: Vec2) -> Result<(), String> {
        validate_vec2(impulse, "RigidBody2D impulse")
            .map_err(|diagnostic| format!("{}: {}", diagnostic.code, diagnostic.explanation))?;
        let entity = self
            .entities
            .get_mut(id)
            .ok_or_else(|| format!("Entity '{id}' does not exist."))?;
        let body = entity
            .rigidbody
            .as_mut()
            .ok_or_else(|| format!("Entity '{id}' has no RigidBody2D."))?;
        if body.body_type == RigidBodyType::Static {
            return Err(format!(
                "Entity '{id}' is static and cannot receive an impulse."
            ));
        }
        body.velocity.x += impulse.x / body.mass;
        body.velocity.y += impulse.y / body.mass;
        Ok(())
    }

    #[cfg(feature = "physics2d")]
    pub(crate) fn step_physics(&mut self, dt: f64) {
        self.physics2d.step(dt, &mut self.entities);
    }
}
