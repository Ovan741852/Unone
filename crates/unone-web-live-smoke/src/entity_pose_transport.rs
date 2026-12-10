//! The official player's presentation-only transport for crowds of 2D sprites.
//! Native and digested snapshots keep their original complete JSON representation.
//!
//! Visible sprites send their poses every publication. A hidden sprite that did not
//! move since the last pack (an idle pool slot, a town's off-screen prop) rides in
//! the metadata, which the player decodes again only when its revision changes; a
//! hidden one that keeps moving (a battle actor's logical root drawn by a separate
//! visual) stays with the poses so the metadata does not change every tick.
use super::*;
use std::{
    cell::Cell,
    collections::{BTreeMap, HashMap},
};
use unone_engine::{EntitySnapshot, SpriteData};

const MIN_SPRITES: usize = 64;
const MAX_ENTITIES: usize = 16_384;
// style, x, y, rotation, scale x, scale y, frame, order: what moves and animates.
const POSE_VALUES: usize = 8;
const MAX_METADATA_BYTES: usize = 16 * 1024 * 1024;

/// The pack counter, and for each hidden sprite the pack that last saw it and its pose.
type HiddenPoses = (u64, HashMap<String, (u64, [f64; POSE_VALUES])>);

thread_local! {
    static ENABLED:Cell<bool>=const{Cell::new(false)};
    static LIVE:RefCell<Option<Prepared>>=const{RefCell::new(None)};
    // The last pose of every hidden sprite and the pack that saw it, to tell a still
    // hidden sprite from a moving one.
    static HIDDEN:RefCell<HiddenPoses>=RefCell::new((0,HashMap::new()));
    // Never reset, so a revision is never reused within one module instance,
    // across project reloads included.
    static REVISION:Cell<u64>=const{Cell::new(0)};
}

fn next_revision() -> u64 {
    REVISION.with(|revision| {
        let next = revision.get() + 1;
        revision.set(next);
        next
    })
}
/// Exact bit equality: `-0.0` and `0.0` are different poses on the wire.
fn same_poses(a: &[f64], b: &[f64]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits())
}

#[unsafe(no_mangle)]
pub extern "C" fn unone_web_set_entity_transport(mode: i32) -> i32 {
    if ![0, 1].contains(&mode) {
        write_error("ENTITY_TRANSPORT_INVALID: use 0 (complete JSON) or 1 (2D sprite poses)");
        return -1;
    }
    ENABLED.with(|enabled| enabled.set(mode == 1));
    0
}

pub(super) fn clear() {
    LIVE.with(|live| *live.borrow_mut() = None);
    HIDDEN.with(|hidden| hidden.borrow_mut().1.clear());
}
pub(super) fn unload() {
    clear();
    ENABLED.with(|enabled| enabled.set(false));
}

fn sprite<'a>(key: &str, entity: &'a EntitySnapshot) -> Option<&'a SpriteData> {
    if entity.id != key
        || entity.transform3d.is_some()
        || entity.mesh3d.is_some()
        || entity.rigidbody.is_some()
        || entity.shader_material.is_some()
        || !entity.sprite_uniforms.is_empty()
        || entity.sprite_appearance.is_some()
        || entity.animation.is_some()
    {
        return None;
    }
    entity.sprite.as_ref()
}

/// Only the uncommon remaining entities need the generic JSON encoder.
pub(super) struct Remainder<'a>(pub(super) &'a BTreeMap<String, EntitySnapshot>);
impl Serialize for Remainder<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(None)?;
        for (id, entity) in self.0 {
            if sprite(id, entity).is_none() {
                map.serialize_entry(id, entity)?;
            }
        }
        map.end()
    }
}

/// Every `SpriteData` field, so a new field cannot silently merge two styles.
#[derive(PartialEq, Eq, Hash)]
struct StyleKey<'a> {
    name: Option<&'a str>,
    asset: &'a str,
    size: [u64; 2],
    visible: bool,
    layer: i32,
    sheet: Option<(u32, u32)>,
    opacity: u64,
    flip_x: bool,
}
/// The sprite's fields shared by a style. `frame` and `order` change as a
/// crowd animates and moves, so they travel with each pose instead.
#[derive(Serialize)]
struct StyleSprite<'a> {
    asset: &'a str,
    size: Vec2,
    visible: bool,
    layer: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    sheet: Option<unone_engine::SpriteSheet>,
    #[serde(skip_serializing_if = "is_opaque")]
    opacity: f64,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    flip_x: bool,
}
fn is_opaque(value: &f64) -> bool { *value == 1.0 }
#[derive(Serialize)]
struct Style<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<&'a str>,
    sprite: StyleSprite<'a>,
}
#[derive(Serialize)]
struct Metadata<'a> {
    ids: Vec<&'a str>,
    styles: Vec<Style<'a>>,
    /// Hidden sprites by their index in `ids`, each with the same eight pose values.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    still: Vec<(usize, [f64; POSE_VALUES])>,
}

pub(super) struct Prepared {
    /// Visible sprites, one pose each in `poses`.
    count: usize,
    metadata: Vec<u8>,
    poses: Vec<f64>,
    // Unchanged bytes keep their revision, so the player reuses what it
    // decoded: the metadata (ids and styles) and the entities built from poses.
    metadata_revision: u64,
    revision: u64,
}
impl Prepared {
    pub(super) fn prepare(snapshot: &WorldSnapshot) -> Result<Option<Self>, String> {
        if observation_digest_enabled()
            || !ENABLED.with(Cell::get)
            || !(MIN_SPRITES..=MAX_ENTITIES).contains(&snapshot.entities.len())
        {
            return Ok(None);
        }
        let sprites = snapshot
            .entities
            .iter()
            .filter(|(id, entity)| sprite(id, entity).is_some())
            .count();
        if sprites < MIN_SPRITES {
            return Ok(None);
        }
        let (metadata, poses) = pack(snapshot, sprites);
        let count = poses.len() / POSE_VALUES;
        let metadata = serde_json::to_vec(&metadata).map_err(|error| error.to_string())?;
        if metadata.len() > MAX_METADATA_BYTES {
            return Ok(None);
        }
        let (metadata_revision, revision) = revisions(&metadata, &poses);
        Ok(Some(Self {
            count,
            metadata,
            poses,
            metadata_revision,
            revision,
        }))
    }
    pub(super) fn commit(prepared: Option<Self>) {
        LIVE.with(|live| *live.borrow_mut() = prepared);
    }
}
/// One pack of the snapshot's entities: every id and each sprite's interned
/// style go to the metadata, with the hidden sprites that held still; every
/// other sprite's pose goes to the poses. Remembers this pack's hidden poses.
fn pack(snapshot: &WorldSnapshot, sprites: usize) -> (Metadata<'_>, Vec<f64>) {
    let mut metadata = Metadata {
        ids: Vec::with_capacity(snapshot.entities.len()),
        styles: Vec::new(),
        still: Vec::new(),
    };
    let mut style_ids = HashMap::new();
    let mut poses = Vec::with_capacity(sprites * POSE_VALUES);
    let mut hidden = HIDDEN.with(|hidden| std::mem::take(&mut *hidden.borrow_mut()));
    hidden.0 += 1;
    let pack = hidden.0;
    for (id, entity) in &snapshot.entities {
        let index = metadata.ids.len();
        metadata.ids.push(id);
        let Some(sprite) = sprite(id, entity) else {
            continue;
        };
        let name = (entity.name != *id).then_some(entity.name.as_str());
        let style = style_index(&mut metadata.styles, &mut style_ids, name, sprite);
        let pose = [
            style as f64,
            entity.transform.x,
            entity.transform.y,
            entity.rotation,
            entity.scale.x,
            entity.scale.y,
            f64::from(sprite.frame),
            sprite.order,
        ];
        let still = !sprite.visible && held_still(&mut hidden.1, id, pack, pose);
        if still {
            metadata.still.push((index, pose));
        } else {
            poses.extend_from_slice(&pose);
        }
    }
    hidden.1.retain(|_, (seen, _)| *seen == pack);
    HIDDEN.with(|slot| *slot.borrow_mut() = hidden);
    (metadata, poses)
}

/// The index of a sprite's style, added on first sight.
fn style_index<'a>(
    styles: &mut Vec<Style<'a>>,
    style_ids: &mut HashMap<StyleKey<'a>, usize>,
    name: Option<&'a str>,
    sprite: &'a SpriteData,
) -> usize {
    // Every field named, so a new one cannot silently merge two styles.
    let SpriteData { asset, size, visible, layer, sheet, frame: _, opacity, flip_x, order: _ } = sprite;
    let key = StyleKey {
        name,
        asset,
        size: [size.x.to_bits(), size.y.to_bits()],
        visible: *visible,
        layer: *layer,
        sheet: sheet.map(|sheet| (sheet.columns, sheet.rows)),
        opacity: opacity.to_bits(),
        flip_x: *flip_x,
    };
    *style_ids.entry(key).or_insert_with(|| {
        let index = styles.len();
        styles.push(Style { name, sprite: StyleSprite { asset, size: *size, visible: *visible,
            layer: *layer, sheet: *sheet, opacity: *opacity, flip_x: *flip_x } });
        index
    })
}

/// Whether a hidden sprite holds the pose it had in the last pack; remembers
/// this pack's pose. A newly hidden sprite is still once it holds for a pack.
fn held_still(
    hidden: &mut HashMap<String, (u64, [f64; POSE_VALUES])>,
    id: &str,
    pack: u64,
    pose: [f64; POSE_VALUES],
) -> bool {
    match hidden.get_mut(id) {
        Some(last) => {
            let unmoved = same_poses(&last.1, &pose);
            *last = (pack, pose);
            unmoved
        }
        None => {
            hidden.insert(id.to_owned(), (pack, pose));
            false
        }
    }
}

/// The revisions of a pack: the metadata keeps its revision while its bytes
/// stay the same, the poses while the metadata's revision and the poses do.
fn revisions(metadata: &[u8], poses: &[f64]) -> (u64, u64) {
    LIVE.with(|live| {
        let live = live.borrow();
        let previous = live.as_ref();
        let metadata_revision = match previous {
            Some(previous) if previous.metadata == metadata => previous.metadata_revision,
            _ => next_revision(),
        };
        let revision = match previous {
            Some(previous)
                if previous.metadata_revision == metadata_revision
                    && same_poses(&previous.poses, poses) =>
            {
                previous.revision
            }
            _ => next_revision(),
        };
        (metadata_revision, revision)
    })
}

impl Serialize for Prepared {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Memory {
            offset: usize,
            byte_length: usize,
        }
        #[derive(Serialize)]
        struct Wire {
            format: &'static str,
            count: usize,
            revision: String,
            metadata_revision: String,
            metadata: Memory,
            poses: Memory,
        }
        Wire {
            format: "entity-sprite-poses-memory-v2",
            count: self.count,
            revision: self.revision.to_string(),
            metadata_revision: self.metadata_revision.to_string(),
            metadata: Memory {
                offset: self.metadata.as_ptr() as usize,
                byte_length: self.metadata.len(),
            },
            poses: Memory {
                offset: self.poses.as_ptr() as usize,
                byte_length: self.poses.len() * size_of::<f64>(),
            },
        }
        .serialize(serializer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn crowd_snapshot() -> WorldSnapshot {
        let runtime = EngineRuntime::load_source(
            "crowd",
            "main.luau",
            "return {start=function()end,update=function()end}",
            None,
        )
        .unwrap();
        let mut snapshot = runtime.observe();
        for i in 0..70 {
            let id = format!("enemy_{i:02}");
            let name = if i < 10 { "兵".into() } else { id.clone() };
            snapshot.entities.insert(
                id.clone(),
                EntitySnapshot {
                    id,
                    name,
                    transform: Vec2 {
                        x: i as f64 / 7.,
                        y: -1.25,
                    },
                    rotation: 0.5,
                    scale: Vec2 { x: 1., y: 2. },
                    transform3d: None,
                    sprite: Some(SpriteData {
                        asset: "texture://crowd/test".into(),
                        size: Vec2 { x: 0.8, y: 1.6 },
                        visible: true,
                        layer: 3,
                        sheet: Some(unone_engine::SpriteSheet {
                            columns: 2,
                            rows: 1,
                        }),
                        frame: 1,
                        opacity: 1.,
                        flip_x: false,
                        order: 0.,
                    }),
                    shader_material: (i == 20).then(|| "water".into()),
                    sprite_uniforms: BTreeMap::new(),
                    sprite_appearance: None,
                    mesh3d: None,
                    rigidbody: None,
                    animation: None,
                },
            );
        }
        snapshot
    }
    #[test]
    fn only_main_entity_transport_compacts_simple_sprites_without_digest() {
        let snapshot = crowd_snapshot();
        assert_eq!(unone_web_set_entity_transport(1), 0);
        assert_eq!(super::super::unone_web_set_observation_digest(1), 0);
        assert!(Prepared::prepare(&snapshot).unwrap().is_none());
        assert_eq!(super::super::unone_web_set_observation_digest(0), 0);
        let pack = Prepared::prepare(&snapshot).unwrap().unwrap();
        assert_eq!(pack.count, 69);
        assert!(serde_json::from_slice::<serde_json::Value>(&pack.metadata).unwrap().get("still").is_none(),
            "a crowd with nothing hidden sends no still entries");
        let remainder = serde_json::to_value(Remainder(&snapshot.entities)).unwrap();
        assert_eq!(remainder.as_object().unwrap().len(), 1);
        assert_eq!(remainder["enemy_20"]["shader_material"], "water");
        let meta: serde_json::Value = serde_json::from_slice(&pack.metadata).unwrap();
        assert_eq!(meta["ids"].as_array().unwrap().len(), 70);
        assert_eq!(meta["styles"].as_array().unwrap().len(), 2);
        assert_eq!(meta["styles"][0]["name"], "兵");
        assert!(meta["styles"][1].get("name").is_none());
        assert!(meta["styles"][0]["sprite"].get("frame").is_none(), "frame travels with each pose");
        assert!(meta["styles"][0]["sprite"].get("order").is_none(), "order travels with each pose");
        assert_eq!(&pack.poses[..8], &[0., 0., -1.25, 0.5, 1., 2., 1., 0.]);
        assert_eq!(&pack.poses[20 * 8..21 * 8], &[1., 3., -1.25, 0.5, 1., 2., 1., 0.]);
        let save = super::super::save_transport::prepare(None, true, 1).unwrap();
        super::super::ui_transport::write("crowd", &snapshot, &save).unwrap();
        let wire: serde_json::Value =
            OUTPUT.with(|out| serde_json::from_slice(&out.borrow()).unwrap());
        assert_eq!(wire["world"]["entities"], remainder);
        assert_eq!(wire["entity_poses"]["count"], 69);
        assert_eq!(wire["entity_poses"]["poses"]["byte_length"], 69 * 64);
        unload();
        assert_eq!(unone_web_set_entity_transport(1), 0);
        assert_eq!(super::super::unone_web_set_observation_digest(0), 0);
        let mut snapshot = snapshot;
        let first = Prepared::prepare(&snapshot).unwrap().unwrap();
        let (metadata_revision, revision) = (first.metadata_revision, first.revision);
        Prepared::commit(Some(first));
        let same = Prepared::prepare(&snapshot).unwrap().unwrap();
        assert_eq!((same.metadata_revision, same.revision), (metadata_revision, revision),
            "an unchanged crowd keeps both revisions");
        Prepared::commit(Some(same));
        snapshot.entities.get_mut("enemy_03").unwrap().transform.x = -0.;
        snapshot.entities.get_mut("enemy_00").unwrap().transform.x = -0.;
        let moved = Prepared::prepare(&snapshot).unwrap().unwrap();
        assert_eq!(moved.metadata_revision, metadata_revision, "ids and styles did not change");
        assert!(moved.revision > revision, "a pose changed, even only the sign of zero");
        let moved_revision = moved.revision;
        Prepared::commit(Some(moved));
        // An animation frame or a depth order is a pose; only a shared field restyles.
        snapshot.entities.get_mut("enemy_05").unwrap().sprite.as_mut().unwrap().frame = 0;
        snapshot.entities.get_mut("enemy_06").unwrap().sprite.as_mut().unwrap().order = 4.5;
        let animated = Prepared::prepare(&snapshot).unwrap().unwrap();
        assert_eq!(animated.metadata_revision, metadata_revision, "frame and order leave the styles alone");
        assert!(animated.revision > moved_revision);
        assert_eq!(&animated.poses[5 * 8 + 6..5 * 8 + 8], &[0., 0.]);
        assert_eq!(&animated.poses[6 * 8 + 6..6 * 8 + 8], &[1., 4.5]);
        let moved_revision = animated.revision;
        Prepared::commit(Some(animated));
        snapshot.entities.get_mut("enemy_04").unwrap().sprite.as_mut().unwrap().opacity = 0.5;
        let restyled = Prepared::prepare(&snapshot).unwrap().unwrap();
        assert!(restyled.metadata_revision > moved_revision);
        assert!(restyled.revision > restyled.metadata_revision);
        Prepared::commit(Some(restyled));
        // A hidden sprite leaves the pose packet for the metadata; moving it restyles nothing
        // the player draws every frame, only the metadata.
        snapshot.entities.get_mut("enemy_07").unwrap().sprite.as_mut().unwrap().visible = false;
        let just_hidden = Prepared::prepare(&snapshot).unwrap().unwrap();
        assert_eq!(just_hidden.count, 69, "a sprite hidden this pack still sends its pose");
        Prepared::commit(Some(just_hidden));
        let hidden = Prepared::prepare(&snapshot).unwrap().unwrap();
        assert_eq!(hidden.count, 68, "unmoved for a pack, it rides in the metadata");
        assert_eq!(hidden.poses.len(), 68 * 8);
        let meta: serde_json::Value = serde_json::from_slice(&hidden.metadata).unwrap();
        assert_eq!(meta["still"].as_array().unwrap().len(), 1);
        assert_eq!(meta["still"][0][0], 7, "the index into ids");
        assert_eq!(meta["still"][0][1].as_array().unwrap().len(), 8);
        let (hidden_metadata, hidden_revision) = (hidden.metadata_revision, hidden.revision);
        Prepared::commit(Some(hidden));
        snapshot.entities.get_mut("enemy_08").unwrap().transform.y = 3.;
        let visible_moved = Prepared::prepare(&snapshot).unwrap().unwrap();
        assert_eq!(visible_moved.metadata_revision, hidden_metadata, "a visible pose leaves the metadata alone");
        assert!(visible_moved.revision > hidden_revision);
        Prepared::commit(Some(visible_moved));
        snapshot.entities.get_mut("enemy_07").unwrap().transform.y = 3.;
        let hidden_moved = Prepared::prepare(&snapshot).unwrap().unwrap();
        assert!(hidden_moved.metadata_revision > hidden_metadata, "a hidden sprite that moves leaves the metadata");
        assert_eq!(hidden_moved.count, 69, "and sends its pose while it keeps moving");
        Prepared::commit(Some(hidden_moved));
        for step in 1..4 {
            snapshot.entities.get_mut("enemy_07").unwrap().transform.y = 3. + f64::from(step);
            let moving = Prepared::prepare(&snapshot).unwrap().unwrap();
            assert_eq!(moving.count, 69);
            let moving_metadata = moving.metadata_revision;
            Prepared::commit(Some(moving));
            let again = { snapshot.entities.get_mut("enemy_07").unwrap().transform.y += 0.5; Prepared::prepare(&snapshot).unwrap().unwrap() };
            assert_eq!(again.metadata_revision, moving_metadata, "a hidden sprite moving every pack keeps the metadata unchanged");
            Prepared::commit(Some(again));
        }
        for entity in snapshot.entities.values_mut() {
            if let Some(sprite) = entity.sprite.as_mut() { sprite.visible = false; }
        }
        Prepared::commit(Some(Prepared::prepare(&snapshot).unwrap().unwrap()));
        let all_hidden = Prepared::prepare(&snapshot).unwrap().unwrap();
        assert_eq!(all_hidden.count, 0, "a crowd that is all hidden sends no poses");
        assert!(all_hidden.poses.is_empty());
        Prepared::commit(Some(all_hidden));
        unload();
        super::super::ui_transport::write("crowd", &snapshot, &save).unwrap();
        let wire: serde_json::Value =
            OUTPUT.with(|out| serde_json::from_slice(&out.borrow()).unwrap());
        assert_eq!(wire["world"]["entities"], serde_json::Value::Null);
        assert!(wire["world_transport"]["fields"].get("entities").is_some());
        assert!(wire.get("entity_poses").is_none());
        assert_eq!(super::super::unone_web_set_observation_digest(1), 0);
    }
}
