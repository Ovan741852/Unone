//! Live particle plays: their budget, origins and handles, and the
//! snapshot of every live particle at a frame.
use super::*;

#[derive(Debug, Clone)]
pub(super) struct Instance {
    definition: ParticleDefinition,
    position: Vec3,
    origins: Option<Vec<Vec3>>,
    /// Position samples are game-authored by `api.particle.move`; each birth of a world-space emitter
    /// keeps the position at its emission frame, leaving older particles behind; a local-space emitter's
    /// particles all stand about the latest position.
    path: Vec<(u64, Vec3)>,
    /// `finish` truncates future births but lets all already-born particles fade.
    emission_frames: Option<u64>,
    seed: u64,
    started: u64,
    /// Uniform size of this play: offsets, motion, turbulence and particle sizes scale together.
    scale: f64,
    /// Turn of this play about +Z (radians, anticlockwise in the screen plane): birth offsets, launch
    /// velocities, the orbit axis and particle rotation turn together; gravity stays in world space.
    rotation: f64,
}

impl Instance {
    fn emission_frames(&self) -> u64 {
        if self.definition.looping {
            return self.emission_frames.unwrap_or(u64::MAX);
        }
        let duration = u64::from(self.definition.duration_frames);
        self.emission_frames.unwrap_or(duration).min(duration)
    }
    fn reserved_particles(&self) -> u64 {
        let emitted =
            if self.definition.looping { self.definition.window_capacity() } else { self.definition.capacity_for(self.emission_frames()) };
        emitted * self.origins.as_ref().map_or(1, |v| v.len() as u64)
    }
    fn max_lifetime(&self) -> u64 {
        self.definition.emitters.iter().map(|e| u64::from(e.lifetime_frames)).max().unwrap_or(0)
    }
    /// How many particles `ParticleWorld::snapshot` has from this play at `frame`.
    fn live_particles(&self, frame: u64) -> usize {
        let (age, emission) = (frame.saturating_sub(self.started), self.emission_frames());
        let plays = self.origins.as_ref().map_or(1, |origins| origins.len() as u64);
        (0..plays).map(|index| live_count(&self.definition, self.seed.wrapping_add(index), age, emission)).sum()
    }
    fn position_at(&self, frame: u64) -> Vec3 {
        self.path.iter().rev().find(|(at, _)| *at <= frame).map_or(self.position, |(_, position)| *position)
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ParticleWorld {
    /// Shared with every WorldSnapshot rather than copied into it: it changes only when a scene loads or a developer
    /// patch edits it (through Shared::make_mut), so its kept JSON is written again while nothing changes it.
    pub definitions: crate::Shared<BTreeMap<String, ParticleDefinition>>,
    /// What the project declares, or the engine's defaults.
    pub limits: ParticleLimits,
    pub(super) live: BTreeMap<String, Instance>,
    next: u64,
}

impl ParticleWorld {
    fn reserved_particles(&self) -> u64 {
        self.live.values().map(Instance::reserved_particles).sum()
    }
    /// Whether one more play that reserves `particles` fits the limits.
    fn check_room(&self, particles: u64) -> Result<(), String> {
        let ParticleLimits { max_handles, max_particles } = self.limits;
        if self.live.len() as u64 >= u64::from(max_handles.get()) {
            return Err(format!(
                "PARTICLE_CAPACITY: all {max_handles} handles are in use; stop existing effects or raise particles.max_handles in project.unone.json"
            ));
        }
        let reserved = self.reserved_particles();
        if reserved + particles > u64::from(max_particles.get()) {
            return Err(format!(
                "PARTICLE_CAPACITY: this play reserves {particles} particles and {reserved} of {max_particles} are taken; stop existing effects or raise particles.max_particles in project.unone.json"
            ));
        }
        Ok(())
    }
    /// Refuses a batch with more positions than the world may hold particles.
    /// Callers ask before they unpack the positions.
    pub fn check_batch(&self, positions: usize) -> Result<(), String> {
        let most = self.limits.max_particles;
        if positions as u64 > u64::from(most.get()) {
            return Err(format!(
                "PARTICLE_CAPACITY: a batch of {positions} positions is over the {most} particles the world may hold; send fewer or raise particles.max_particles in project.unone.json"
            ));
        }
        Ok(())
    }
    fn insert(
        &mut self,
        definition: ParticleDefinition,
        seed: u64,
        frame: u64,
        position: Vec3,
        origins: Option<Vec<Vec3>>,
        (scale, rotation): (f64, f64),
    ) -> String {
        self.next += 1;
        let handle = format!("particle-{}", self.next);
        let path = if origins.is_none() { vec![(frame, position)] } else { Vec::new() };
        self.live.insert(
            handle.clone(),
            Instance { definition, position, origins, path, emission_frames: None, seed, started: frame, scale, rotation },
        );
        handle
    }
    pub fn play(&mut self, effect: &str, position: Vec3, seed: u64, frame: u64, scale: f64) -> Result<String, String> {
        self.play_turned(effect, position, seed, frame, scale, 0.0)
    }
    /// `play` turned by `rotation` radians about +Z: one cone or line definition aimed any way.
    pub fn play_turned(
        &mut self,
        effect: &str,
        position: Vec3,
        seed: u64,
        frame: u64,
        scale: f64,
        rotation: f64,
    ) -> Result<String, String> {
        validate_particle_vector(position)?;
        validate_scale(scale)?;
        validate_rotation(rotation)?;
        let definition = self.definitions.get(effect).ok_or_else(|| format!("PARTICLE_NOT_FOUND: {effect}"))?.clone();
        definition.validate()?;
        self.check_room(definition.capacity())?;
        Ok(self.insert(definition, seed, frame, position, None, (scale, rotation)))
    }
    pub fn play_batch(
        &mut self,
        effect: &str,
        origins: Vec<Vec3>,
        seed: u64,
        frame: u64,
        scale: f64,
        rotation: f64,
    ) -> Result<String, String> {
        validate_scale(scale)?;
        validate_rotation(rotation)?;
        if origins.is_empty() {
            return Err("PARTICLE_BATCH_INVALID: at least one position required".into());
        }
        self.check_batch(origins.len())?;
        for &position in &origins {
            validate_particle_vector(position)?;
        }
        let definition = self.definitions.get(effect).ok_or_else(|| format!("PARTICLE_NOT_FOUND: {effect}"))?.clone();
        definition.validate()?;
        self.check_room(definition.capacity() * origins.len() as u64)?;
        Ok(self.insert(definition, seed, frame, Vec3::default(), Some(origins), (scale, rotation)))
    }
    /// Move the emission origin. Existing particles keep their birth positions, except those of
    /// `"space": "local"` emitters, which move with it.
    pub fn move_to(&mut self, handle: &str, position: Vec3, frame: u64) -> Result<bool, String> {
        validate_particle_vector(position)?;
        let Some(instance) = self.live.get_mut(handle) else {
            return Ok(false);
        };
        if instance.origins.is_some() {
            return Ok(false);
        }
        if frame < instance.started {
            return Err("PARTICLE_FRAME_INVALID: move precedes play".into());
        }
        if let Some((last_frame, _)) = instance.path.last() {
            if frame < *last_frame {
                return Err("PARTICLE_FRAME_INVALID: move frames must be monotonic".into());
            }
            if frame == *last_frame {
                if let Some(last) = instance.path.last_mut() {
                    last.1 = position;
                }
                return Ok(true);
            }
        }
        instance.path.push((frame, position));
        Ok(true)
    }
    /// Stop future births while existing samples complete their authored lifetime.
    pub fn finish(&mut self, handle: &str, frame: u64) -> bool {
        let Some(instance) = self.live.get_mut(handle) else {
            return false;
        };
        let age = frame.saturating_sub(instance.started).saturating_add(1);
        let until = if instance.definition.looping { age } else { age.min(u64::from(instance.definition.duration_frames)) };
        instance.emission_frames = Some(instance.emission_frames().min(until));
        true
    }
    pub fn stats(&self, frame: u64) -> serde_json::Value {
        let live_particles: usize = self.live.values().map(|instance| instance.live_particles(frame)).sum();
        serde_json::json!({"active_handles":self.live.len(),"max_handles":self.limits.max_handles,"reserved_particles":self.reserved_particles(),"max_particles":self.limits.max_particles,"live_particles":live_particles})
    }
    pub fn stop(&mut self, handle: &str) -> bool {
        self.live.remove(handle).is_some()
    }
    pub fn advance(&mut self, frame: u64) {
        self.live.retain(|_, instance| {
            let emission = instance.emission_frames();
            frame.saturating_sub(instance.started) < emission.saturating_add(instance.max_lifetime())
        });
    }
    pub fn snapshot(&self, frame: u64) -> Vec<ParticleSnapshot> {
        self.live
            .iter()
            .flat_map(|(handle, instance)| {
                let age = frame.saturating_sub(instance.started);
                if let Some(origins) = &instance.origins {
                    origins
                        .iter()
                        .enumerate()
                        .flat_map(|(index, &origin)| {
                            let mut particles = sample(
                                &instance.definition,
                                instance.seed.wrapping_add(index as u64),
                                age,
                                instance.emission_frames(),
                                (instance.scale, instance.rotation),
                                |_| origin,
                                &format!("{handle}:{index}"),
                            );
                            for particle in &mut particles {
                                particle.instance = handle.clone();
                            }
                            particles
                        })
                        .collect::<Vec<_>>()
                } else {
                    sample(
                        &instance.definition,
                        instance.seed,
                        age,
                        instance.emission_frames(),
                        (instance.scale, instance.rotation),
                        |born| instance.position_at(instance.started + born),
                        handle,
                    )
                }
            })
            .collect()
    }
}
