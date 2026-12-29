//! The official player's transport for live particles. A busy fight holds
//! hundreds and every one moves every tick, so their JSON is most of a
//! publication and none of it is ever reused. Here what a play's emitter shares
//! travels once as a style and each particle is one row of numbers in memory.
//! Native and digested snapshots keep their complete JSON representation.
use super::*;
use std::cell::Cell;
use unone_engine::{
    ParticleLayer, ParticleSnapshot, ParticleSpriteShape,
    picture::{Picture, What},
};

/// style, index, x, y, z, size, red, green, blue, alpha, rotation, frame blend,
/// erosion (2), cell (4), next cell (4), and the place of its item in the list
/// (`unone_engine::picture`). An absent pair, cell or place is NaN.
const VALUES: usize = 23;

thread_local! {
    static ENABLED:Cell<bool>=const{Cell::new(false)};
    // The rows stay readable until the next successful publication.
    static LIVE:RefCell<Option<Prepared>>=const{RefCell::new(None)};
}

#[unsafe(no_mangle)]
pub extern "C" fn unone_web_set_particle_transport(mode: i32) -> i32 {
    if ![0, 1].contains(&mode) {
        write_error("PARTICLE_TRANSPORT_INVALID: use 0 (complete JSON) or 1 (rows)");
        return -1;
    }
    ENABLED.with(|enabled| enabled.set(mode == 1));
    0
}
pub(super) fn clear() {
    LIVE.with(|live| *live.borrow_mut() = None);
}
pub(super) fn unload() {
    clear();
    ENABLED.with(|enabled| enabled.set(false));
}

/// What every particle of one emitter in one play shares. `id` is the particle
/// id without its trailing `/index`.
#[derive(Serialize, Clone, PartialEq)]
struct Style {
    id: String,
    instance: String,
    emitter: String,
    sprite_shape: ParticleSpriteShape,
    #[serde(skip_serializing_if = "Option::is_none")]
    texture: Option<String>,
    additive: bool,
    #[serde(skip_serializing_if = "is_world")]
    layer: ParticleLayer,
}
fn is_world(layer: &ParticleLayer) -> bool {
    *layer == ParticleLayer::World
}
impl Style {
    /// The id names the play and its emitter, which fix the rest: one comparison per particle, not four.
    fn covers(&self, id: &str, particle: &ParticleSnapshot) -> bool {
        let same = self.id == id;
        debug_assert!(
            !same
                || (&self.instance, &self.emitter, &self.texture, self.layer)
                    == (&particle.instance, &particle.emitter, &particle.texture, particle.layer)
        );
        same
    }
}

pub(super) struct Prepared {
    styles: Vec<Style>,
    rows: Vec<f64>,
}
impl Prepared {
    /// None keeps the complete JSON: the transport is off, the publication is
    /// digested, or there is nothing to pack.
    pub(super) fn prepare(snapshot: &WorldSnapshot, picture: Option<&Picture>) -> Option<Self> {
        if observation_digest_enabled() || !ENABLED.with(Cell::get) || snapshot.particles.is_empty() {
            return None;
        }
        let mut last = (What::World, f64::NAN);
        let mut styles: Vec<Style> = Vec::new();
        let mut rows = Vec::with_capacity(snapshot.particles.len() * VALUES);
        for particle in &snapshot.particles {
            let (id, index) = particle.id.rsplit_once('/')?;
            // Exact on the wire below 2^53, and the engine counts births from zero.
            let index = index.parse::<u32>().ok()?;
            // An emitter's particles are listed together.
            if !styles.last().is_some_and(|style| style.covers(id, particle)) {
                styles.push(Style {
                    id: id.to_owned(),
                    instance: particle.instance.clone(),
                    emitter: particle.emitter.clone(),
                    sprite_shape: particle.sprite_shape,
                    texture: particle.texture.clone(),
                    additive: particle.additive,
                    layer: particle.layer,
                });
            }
            let ParticleSnapshot { position, size, color, rotation, frame_blend, .. } = particle;
            rows.extend_from_slice(&[(styles.len() - 1) as f64, f64::from(index), position.x, position.y, position.z, *size]);
            rows.extend_from_slice(color);
            rows.extend_from_slice(&[*rotation, *frame_blend]);
            rows.extend_from_slice(&particle.erosion.unwrap_or([f64::NAN; 2]));
            rows.extend_from_slice(&particle.uv.unwrap_or([f64::NAN; 4]));
            rows.extend_from_slice(&particle.uv_next.unwrap_or([f64::NAN; 4]));
            rows.push(match picture.filter(|_| is_world(&particle.layer)) {
                None => f64::NAN,
                Some(picture) => {
                    let what = What::Particles { layer: picture.layer_at(position.z), additive: particle.additive };
                    // Neighbours are mostly of one item.
                    if last.0 != what {
                        let item = picture.items.iter().find(|item| item.what == what);
                        last = (what, item.map_or(f64::NAN, |item| item.place));
                    }
                    last.1
                }
            });
        }
        Some(Self { styles, rows })
    }
    pub(super) fn commit(prepared: Option<Self>) {
        LIVE.with(|live| *live.borrow_mut() = prepared);
    }
}
impl Serialize for Prepared {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Memory {
            offset: usize,
            byte_length: usize,
        }
        #[derive(Serialize)]
        struct Wire<'a> {
            format: &'static str,
            count: usize,
            styles: &'a [Style],
            rows: Memory,
        }
        Wire {
            format: "particle-rows-memory-v1",
            count: self.rows.len() / VALUES,
            styles: &self.styles,
            rows: Memory { offset: self.rows.as_ptr() as usize, byte_length: self.rows.len() * size_of::<f64>() },
        }
        .serialize(serializer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fight() -> WorldSnapshot {
        let runtime = EngineRuntime::load_source("fight", "main.luau", "return {start=function()end,update=function()end}", None).unwrap();
        let mut snapshot = runtime.observe();
        snapshot.particles = (0..24)
            .map(|i| {
                let (play, emitter) = (if i < 12 { "particle_1" } else { "particle_2:3" }, if i % 12 < 8 { "spark" } else { "smoke" });
                let smoke = emitter == "smoke";
                ParticleSnapshot {
                    id: format!("{play}/{emitter}/{i}"),
                    instance: play.split(':').next().unwrap().into(),
                    emitter: emitter.into(),
                    position: unone_engine::Vec3 { x: f64::from(i) / 7., y: -1.25, z: 0.5 },
                    size: 0.3,
                    color: [1., 0.5, 0.25, 0.75],
                    rotation: if smoke { 0.4 } else { 0. },
                    sprite_shape: if smoke { ParticleSpriteShape::SoftCircle } else { ParticleSpriteShape::Streak },
                    texture: smoke.then(|| "texture://smoke".into()),
                    uv: smoke.then_some([0., 0.5, 0.25, 0.5]),
                    uv_next: None,
                    frame_blend: 0.,
                    erosion: smoke.then_some([0.2, 0.1]),
                    additive: !smoke,
                    layer: if i < 12 { ParticleLayer::World } else { ParticleLayer::Overlay },
                }
            })
            .collect();
        snapshot
    }
    #[test]
    fn rows_replace_particle_json_only_without_a_digest() {
        let snapshot = fight();
        let publish = || {
            let save = super::super::save_transport::prepare(None, true, 1).unwrap();
            super::super::ui_transport::write("fight", &snapshot, &save).unwrap();
            OUTPUT.with(|out| serde_json::from_slice::<serde_json::Value>(&out.borrow()).unwrap())
        };
        assert_eq!(unone_web_set_particle_transport(1), 0);
        assert_eq!(unone_web_set_particle_transport(2), -1);
        assert_eq!(super::super::unone_web_set_observation_digest(1), 0);
        assert!(Prepared::prepare(&snapshot, None).is_none(), "a digest covers the complete world");
        assert_eq!(super::super::unone_web_set_observation_digest(0), 0);
        let picture = unone_engine::picture::Painter::default().picture(&snapshot, &snapshot.geometry3d);
        let pack = Prepared::prepare(&snapshot, Some(&picture)).unwrap();
        assert_eq!(pack.styles.len(), 4, "two plays of two emitters");
        assert_eq!((pack.styles[2].id.as_str(), pack.styles[2].instance.as_str()), ("particle_2:3/spark", "particle_2"));
        assert_eq!(&pack.rows[8 * VALUES..8 * VALUES + 14], &[1., 8., 8. / 7., -1.25, 0.5, 0.3, 1., 0.5, 0.25, 0.75, 0.4, 0., 0.2, 0.1]);
        assert!(pack.rows[12..22].iter().all(|value| value.is_nan()), "a spark has no erosion and no cell");
        let place = |particle: usize| pack.rows[particle * VALUES + 22];
        assert_eq!([place(0), place(8)], [0.25, 0.], "sparks shine over the smoke of their height");
        assert!(place(12).is_nan(), "what is drawn over the UI is in no list");
        let wire = publish();
        assert_eq!(wire["particle_rows"]["count"], 24);
        assert_eq!(wire["particle_rows"]["rows"]["byte_length"], 24 * VALUES * 8);
        assert_eq!(wire["world"]["particles"], serde_json::json!([]));
        assert!(wire["particle_rows"]["styles"][0].get("layer").is_none(), "the world is the omitted default");
        assert_eq!(wire["particle_rows"]["styles"][2]["layer"], "overlay");
        assert_eq!(unone_web_set_particle_transport(0), 0);
        let complete = publish();
        assert!(complete.get("particle_rows").is_none());
        // A list this long leaves the envelope as a leased field of canonical JSON.
        let memory = &complete["world_transport"]["fields"]["particles"]["memory"];
        let (offset, length) = (memory["offset"].as_u64().unwrap() as usize, memory["byte_length"].as_u64().unwrap() as usize);
        let list: serde_json::Value = serde_json::from_slice(unsafe { std::slice::from_raw_parts(offset as *const u8, length) }).unwrap();
        assert_eq!(list[23]["layer"], "overlay");
        assert!(list[0].get("layer").is_none());
        super::super::unone_web_set_observation_digest(1);
    }
}
