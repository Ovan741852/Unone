//! The rapier world behind scene physics3d: bodies, joints, stepping and
//! the contacts each step reports.
use super::*;

mod query;

/// Two body ids in order, and whether the pair is a sensor pair.
type ContactKey = (String, String, bool);

#[derive(Clone)]
pub(crate) struct PhysicsWorld3D {
    pipeline: Pipeline,
    joint_ids: BTreeMap<String, (ImpulseJointHandle, Joint3D)>,
    definition_digests: BTreeMap<String, String>,
    gravity: Vec3,
    pub(super) bodies: RigidBodySet,
    colliders: ColliderSet,
    islands: IslandManager,
    broad: BroadPhaseMultiSap,
    narrow: NarrowPhase,
    joints: ImpulseJointSet,
    multijoints: MultibodyJointSet,
    ccd: CCDSolver,
    query: QueryPipeline,
    pub(super) ids: BTreeMap<String, (RigidBodyHandle, ColliderHandle, Body3D)>,
    names: std::collections::HashMap<ColliderHandle, String>,
    previous: BTreeSet<(String, String, bool)>,
    pub contacts: Vec<Collision3D>,
    dirty: bool,
    simulation_dirty: bool,
}
impl std::fmt::Debug for PhysicsWorld3D {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PhysicsWorld3D")
            .field("bodies", &self.ids.len())
            .finish()
    }
}
struct Pipeline(PhysicsPipeline);
// Pipeline contains temporary solver buffers; persistent solver state is cloned above.
impl Clone for Pipeline {
    fn clone(&self) -> Self {
        Self(PhysicsPipeline::new())
    }
}
impl Default for PhysicsWorld3D {
    fn default() -> Self {
        Self {
            definition_digests: BTreeMap::new(),
            joint_ids: BTreeMap::new(),
            pipeline: Pipeline(PhysicsPipeline::new()),
            gravity: gravity(),
            bodies: RigidBodySet::new(),
            colliders: ColliderSet::new(),
            islands: IslandManager::new(),
            broad: BroadPhaseMultiSap::new(),
            narrow: NarrowPhase::new(),
            joints: ImpulseJointSet::new(),
            multijoints: MultibodyJointSet::new(),
            ccd: CCDSolver::new(),
            query: QueryPipeline::new(),
            ids: BTreeMap::new(),
            names: Default::default(),
            previous: Default::default(),
            contacts: vec![],
            dirty: false,
            simulation_dirty: false,
        }
    }
}
impl PhysicsWorld3D {
    pub fn definition(&self, id: &str) -> Result<&Body3D, String> {
        self.ids
            .get(id)
            .map(|(_, _, body)| body)
            .ok_or_else(|| format!("PHYSICS3D_BODY_MISSING: {id}"))
    }
    pub fn add_joint(&mut self, id: String, j: Joint3D) -> Result<(), String> {
        if id.is_empty()
            || id.len() > 80
            || self.joint_ids.contains_key(&id)
            || self.joint_ids.len() >= 16384
        {
            return Err(
                "PHYSICS3D_JOINT_INVALID: unique nonempty id <=80 bytes, maximum 16384 joints"
                    .into(),
            );
        }
        let a = self.handle(&j.body_a)?;
        let b = self.handle(&j.body_b)?;
        if a == b {
            return Err("PHYSICS3D_JOINT_INVALID: bodies must differ".into());
        }
        check(j.anchor_a)?;
        check(j.anchor_b)?;
        let mut joint = build_joint(&j)?;
        joint.set_contacts_enabled(j.contacts_enabled);
        let handle = self.joints.insert(a, b, joint, true);
        self.joint_ids.insert(id, (handle, j));
        self.simulation_dirty = true;
        Ok(())
    }
    pub fn remove_joint(&mut self, id: &str) -> Result<(), String> {
        let (h, _) = self
            .joint_ids
            .remove(id)
            .ok_or_else(|| format!("PHYSICS3D_JOINT_MISSING: {id}"))?;
        self.joints.remove(h, true);
        self.simulation_dirty = true;
        Ok(())
    }
    pub fn contains(&self, id: &str) -> bool {
        self.ids.contains_key(id)
    }
    pub fn add(&mut self, id: String, config: Body3D, pose_data: Pose3D) -> Result<(), String> {
        if self.ids.contains_key(&id) {
            return Err(format!("PHYSICS3D_DUPLICATE: {id}"));
        }
        if self.ids.len() >= MAX_BODIES {
            return Err("PHYSICS3D_BODY_LIMIT".into());
        }
        config.validate()?;
        let position = pose(&pose_data)?;
        let shape = config.shape.build()?;
        let builder = match config.body_type {
            BodyKind::Dynamic => RigidBodyBuilder::dynamic(),
            BodyKind::Static => RigidBodyBuilder::fixed(),
            BodyKind::Kinematic => RigidBodyBuilder::kinematic_position_based(),
        };
        let mut body = builder
            .position(position)
            .linvel(v(config.velocity))
            .angvel(v(config.angular_velocity))
            .gravity_scale(config.gravity_scale as f32)
            .linear_damping(config.linear_damping as f32)
            .angular_damping(config.angular_damping as f32)
            .ccd_enabled(config.ccd)
            .can_sleep(config.can_sleep)
            .build();
        if config.lock_rotation {
            body.lock_rotations(true, false);
        }
        let handle = self.bodies.insert(body);
        let collider = ColliderBuilder::new(shape)
            .mass(config.mass as f32)
            .friction(config.friction as f32)
            .restitution(config.restitution as f32)
            .sensor(config.sensor)
            .collision_groups(InteractionGroups::new(
                Group::from_bits_truncate(config.membership as u32),
                Group::from_bits_truncate(config.filter as u32),
            ))
            .active_collision_types(ActiveCollisionTypes::all())
            .build();
        let collider = self
            .colliders
            .insert_with_parent(collider, handle, &mut self.bodies);
        use sha2::Digest;
        self.definition_digests.insert(
            id.clone(),
            format!(
                "sha256:{:x}",
                sha2::Sha256::digest(serde_json::to_vec(&config).expect("validated body"))
            ),
        );
        self.names.insert(collider, id.clone());
        self.ids.insert(id, (handle, collider, config));
        self.dirty = true;
        self.simulation_dirty = true;
        Ok(())
    }
    pub fn remove(&mut self, id: &str) -> Result<(), String> {
        let (body, collider, _) = self
            .ids
            .remove(id)
            .ok_or_else(|| format!("PHYSICS3D_BODY_MISSING: {id}"))?;
        self.bodies.remove(
            body,
            &mut self.islands,
            &mut self.colliders,
            &mut self.joints,
            &mut self.multijoints,
            true,
        );
        self.definition_digests.remove(id);
        self.names.remove(&collider);
        self.joint_ids
            .retain(|_, (h, _)| self.joints.get(*h).is_some());
        self.dirty = true;
        self.simulation_dirty = true;
        Ok(())
    }
    fn handle(&self, id: &str) -> Result<RigidBodyHandle, String> {
        self.ids
            .get(id)
            .map(|x| x.0)
            .ok_or_else(|| format!("PHYSICS3D_BODY_MISSING: {id}"))
    }
    pub fn set_gravity(&mut self, value: Vec3) -> Result<(), String> {
        check(value)?;
        self.gravity = value;
        for (_, body) in self.bodies.iter_mut() {
            if body.is_dynamic() {
                body.wake_up(true);
            }
        }
        Ok(())
    }
    pub fn move_body(&mut self, id: &str, p: Pose3D, kinematic: bool) -> Result<(), String> {
        let p = pose(&p)?;
        let handle = self.handle(id)?;
        let body = &mut self.bodies[handle];
        if kinematic {
            if !body.is_kinematic() {
                return Err("PHYSICS3D_OWNERSHIP: moveKinematic requires a kinematic body".into());
            }
            body.set_next_kinematic_position(p);
        } else {
            body.set_position(p, true);
            self.dirty = true;
            self.simulation_dirty = true;
        }
        Ok(())
    }
    pub fn vector_command(&mut self, id: &str, value: Vec3, method: &str) -> Result<(), String> {
        check(value)?;
        let handle = self.handle(id)?;
        let body = &mut self.bodies[handle];
        if !body.is_dynamic() {
            return Err("PHYSICS3D_OWNERSHIP: forces and velocities require a dynamic body".into());
        }
        match method {
            "setVelocity" => body.set_linvel(v(value), true),
            "setAngularVelocity" => body.set_angvel(v(value), true),
            "applyImpulse" => body.apply_impulse(v(value), true),
            "applyTorqueImpulse" => body.apply_torque_impulse(v(value), true),
            "addForce" => body.add_force(v(value), true),
            "addTorque" => body.add_torque(v(value), true),
            _ => unreachable!(),
        }
        Ok(())
    }
    pub fn clear_forces(&mut self, id: &str) -> Result<(), String> {
        let h = self.handle(id)?;
        self.bodies[h].reset_forces(true);
        self.bodies[h].reset_torques(true);
        Ok(())
    }
    fn refresh_queries(&mut self) {
        if self.dirty {
            self.bodies
                .propagate_modified_body_positions_to_colliders(&mut self.colliders);
            self.query.update(&self.colliders);
            self.dirty = false;
        }
    }
    pub fn step(
        &mut self,
        dt: f64,
        entities: &mut BTreeMap<String, EntityState>,
    ) -> Result<(), String> {
        if self.ids.is_empty() && self.previous.is_empty() {
            self.contacts.clear();
            return Ok(());
        }
        // An unchanged sleeping world needs no solver/query-tree/contact rebuild.
        // Wake commands, changed colliders/joints and kinematic motion bypass this.
        if !self.simulation_dirty && !self.any_body_moving() {
            self.contacts.retain(|c| c.phase != "exit");
            for c in &mut self.contacts {
                c.phase = "stay";
            }
            return Ok(());
        }
        self.integrate(dt);
        self.check_finite()?;
        self.dirty = false;
        self.sync(entities);
        self.simulation_dirty = false;
        let current = self.touching();
        self.publish_contacts(current);
        Ok(())
    }
    /// Whether a dynamic body is awake or a kinematic body is moving.
    fn any_body_moving(&self) -> bool {
        self.bodies.iter().any(|(_, b)| {
            (b.is_dynamic() && !b.is_sleeping())
                || (b.is_kinematic()
                    && (b.next_position() != b.position()
                        || b.linvel().norm_squared() != 0.
                        || b.angvel().norm_squared() != 0.))
        })
    }

    /// Advances the simulation by `dt` seconds.
    fn integrate(&mut self, dt: f64) {
        let parameters = IntegrationParameters {
            dt: dt as f32,
            max_ccd_substeps: 4,
            ..Default::default()
        };
        self.pipeline.0.step(
            &v(self.gravity),
            &parameters,
            &mut self.islands,
            &mut self.broad,
            &mut self.narrow,
            &mut self.bodies,
            &mut self.colliders,
            &mut self.joints,
            &mut self.multijoints,
            &mut self.ccd,
            Some(&mut self.query),
            &(),
            &(),
        );
    }

    /// Fails on the first body whose position, rotation or velocity is no
    /// longer finite.
    fn check_finite(&self) -> Result<(), String> {
        for (id, (handle, _, _)) in &self.ids {
            let body = &self.bodies[*handle];
            if body
                .translation()
                .iter()
                .chain(body.linvel().iter())
                .chain(body.angvel().iter())
                .chain(body.rotation().coords.iter())
                .any(|x| !x.is_finite())
            {
                return Err(format!(
                    "PHYSICS3D_NONFINITE: {id}; reduce forces/velocities and inspect snapshot before retry; step may have partial effects"
                ));
            }
        }
        Ok(())
    }

    /// The pairs touching now, keyed by their sorted ids and whether they are
    /// a sensor pair, each in phase "stay".
    fn touching(&self) -> BTreeMap<ContactKey, Collision3D> {
        let mut current = BTreeMap::new();
        self.add_solid_contacts(&mut current);
        self.add_sensor_contacts(&mut current);
        current
    }

    fn add_solid_contacts(&self, current: &mut BTreeMap<ContactKey, Collision3D>) {
        for pair in self.narrow.contact_pairs() {
            if !pair.has_any_active_contact {
                continue;
            }
            let Some(a) = self.names.get(&pair.collider1) else {
                continue;
            };
            let Some(b) = self.names.get(&pair.collider2) else {
                continue;
            };
            let normal = pair
                .manifolds
                .first()
                .map(|m| out(m.data.normal))
                .unwrap_or_default();
            let (a, b, normal) = if a < b {
                (a.clone(), b.clone(), normal)
            } else {
                (b.clone(), a.clone(), out(-v(normal)))
            };
            let impulse = pair.total_impulse_magnitude();
            current.insert(
                (a.clone(), b.clone(), false),
                Collision3D {
                    a,
                    b,
                    sensor: false,
                    normal,
                    impulse,
                    phase: "stay",
                },
            );
        }
    }

    fn add_sensor_contacts(&self, current: &mut BTreeMap<ContactKey, Collision3D>) {
        for (a, b, intersecting) in self.narrow.intersection_pairs() {
            if !intersecting {
                continue;
            }
            if let (Some(a), Some(b)) = (self.names.get(&a), self.names.get(&b)) {
                let (a, b) = if a < b {
                    (a.clone(), b.clone())
                } else {
                    (b.clone(), a.clone())
                };
                current.insert(
                    (a.clone(), b.clone(), true),
                    Collision3D {
                        a,
                        b,
                        sensor: true,
                        normal: Vec3::default(),
                        impulse: 0.,
                        phase: "stay",
                    },
                );
            }
        }
    }

    /// Publishes `current` as this step's contacts: new pairs enter, old pairs
    /// stay, and pairs no longer touching exit.
    fn publish_contacts(&mut self, mut current: BTreeMap<ContactKey, Collision3D>) {
        self.contacts.clear();
        for (key, contact) in &mut current {
            contact.phase = if self.previous.contains(key) {
                "stay"
            } else {
                "enter"
            };
            self.contacts.push(contact.clone());
        }
        for (a, b, sensor) in self
            .previous
            .iter()
            .filter(|key| !current.contains_key(*key))
        {
            self.contacts.push(Collision3D {
                a: a.clone(),
                b: b.clone(),
                sensor: *sensor,
                normal: Vec3::default(),
                impulse: 0.,
                phase: "exit",
            });
        }
        self.contacts
            .sort_by(|a, b| (&a.a, &a.b, a.sensor).cmp(&(&b.a, &b.b, b.sensor)));
        self.previous = current.into_keys().collect();
    }
    pub fn sync(&self, entities: &mut BTreeMap<String, EntityState>) {
        for (id, (h, _, _)) in &self.ids {
            if let Some(t) = entities.get_mut(id).and_then(|e| e.transform3d.as_mut()) {
                let b = &self.bodies[*h];
                t.position = out(*b.translation());
                let (x, y, z) = b.rotation().euler_angles();
                t.rotation = Vec3 {
                    x: x as f64,
                    y: y as f64,
                    z: z as f64,
                };
            }
        }
    }
    pub fn snapshot(&self) -> Snapshot3D {
        Snapshot3D {
            gravity: self.gravity,
            bodies: self
                .ids
                .iter()
                .map(|(id, (h, _, c))| {
                    let b = &self.bodies[*h];
                    let q = b.rotation().quaternion();
                    (
                        id.clone(),
                        BodyState3D {
                            body_type: c.body_type,
                            position: out(*b.translation()),
                            rotation: [q.i, q.j, q.k, q.w],
                            velocity: out(*b.linvel()),
                            angular_velocity: out(*b.angvel()),
                            sleeping: b.is_sleeping(),
                            sensor: c.sensor,
                            definition_digest: self.definition_digests[id].clone(),
                        },
                    )
                })
                .collect(),
            contacts: self.contacts.clone(),
            joints: self
                .joint_ids
                .iter()
                .map(|(id, (_, j))| (id.clone(), j.clone()))
                .collect(),
        }
    }
}

/// The rapier joint for `j`, once its axis and limits check out.
fn build_joint(j: &Joint3D) -> Result<GenericJoint, String> {
    Ok(match &j.joint {
        JointKind3D::Fixed {} => FixedJointBuilder::new()
            .local_anchor1(Point::from(v(j.anchor_a)))
            .local_anchor2(Point::from(v(j.anchor_b)))
            .build()
            .into(),
        JointKind3D::Spherical {} => SphericalJointBuilder::new()
            .local_anchor1(Point::from(v(j.anchor_a)))
            .local_anchor2(Point::from(v(j.anchor_b)))
            .build()
            .into(),
        JointKind3D::Revolute { axis, limits } => {
            check(*axis)?;
            if v(*axis).norm_squared() < 1e-12 {
                return Err("PHYSICS3D_JOINT_INVALID: axis must be nonzero".into());
            }
            let mut builder =
                RevoluteJointBuilder::new(rapier3d::na::Unit::new_normalize(v(*axis)))
                    .local_anchor1(Point::from(v(j.anchor_a)))
                    .local_anchor2(Point::from(v(j.anchor_b)));
            if let Some([min, max]) = limits {
                if !min.is_finite()
                    || !max.is_finite()
                    || min > max
                    || min.abs() > 1000.
                    || max.abs() > 1000.
                {
                    return Err(
                        "PHYSICS3D_JOINT_INVALID: ordered finite radian limits within +/-1000"
                            .into(),
                    );
                }
                builder = builder.limits([*min as f32, *max as f32]);
            }
            builder.build().into()
        }
    })
}
