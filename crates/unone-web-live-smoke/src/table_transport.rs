//! Keyed world tables by difference. A fight keeps hundreds of meshes and changes a quarter of them in a tick; to
//! write, read and send all of them every tick cost a third of the time a world has. A reader names the revision
//! of the tables it holds (`unone_web_world_tables_read`), and the next publication carries only the entries that
//! differ from it and the ids that are gone. Whoever holds another revision, or none, gets every entry; a reader that
//! never names one, and every digested publication, keeps the complete world.
use super::sight_transport::Listed;
use super::*;
use std::{collections::BTreeMap, sync::Arc};
use unone_engine::{Geometry3DPlacement, ShaderMaterialDefinition, Shared};

/// `shader_uniforms` holds the values of the materials in `shader_materials`, which come without them: a game may
/// change a value in every tick, and the text of a shader hardly ever.
pub(super) const TABLES: [&str; 8] = [
    "geometry3d",
    "geometry3d_instances",
    "geometry3d_placements",
    "data_textures",
    "geometry3d_shown",
    "picture",
    "shader_materials",
    "shader_uniforms",
];

/// What tells an entry of the last publication from the present one. A mesh, its packed copies and a data texture
/// issue a revision with every change; a placement, what is shown of a mesh, an item's place and a material have none
/// and are compared.
#[derive(Default)]
struct Known {
    meshes: BTreeMap<String, u64>,
    copies: BTreeMap<String, u64>,
    placements: BTreeMap<String, Geometry3DPlacement>,
    textures: BTreeMap<String, u64>,
    shown: BTreeMap<String, super::sight_transport::Row>,
    picture: Arc<Listed>,
    materials: Shared<BTreeMap<String, ShaderMaterialDefinition>>,
}
#[derive(Default)]
struct State {
    /// The revision the reader said it holds; 0 is a reader with none. None until a reader says anything.
    reader: Option<u32>,
    revision: u32,
    /// Entries name their bytes by memory view or carry them, which changes every entry.
    memory: bool,
    known: Option<Known>,
}
thread_local! { static STATE: RefCell<State> = RefCell::new(State::default()); }

/// The entries of one table that differ from the last publication, and the ids it no longer has.
#[derive(Default)]
pub(super) struct Change<'a> {
    pub(super) changed: Vec<&'a str>,
    removed: Vec<String>,
}
impl<'a> Change<'a> {
    /// Both maps are in key order, so one walk over the two finds every difference.
    fn between<K, V>(known: Option<&BTreeMap<String, K>>, now: &'a BTreeMap<String, V>, same: impl Fn(&K, &V) -> bool) -> Self {
        let mut old = known.into_iter().flatten().peekable();
        let (mut changed, mut removed) = (Vec::new(), Vec::new());
        for (id, value) in now {
            while let Some((gone, _)) = old.next_if(|(known, _)| *known < id) {
                removed.push(gone.clone());
            }
            match old.next_if(|(known, _)| *known == id) {
                Some((_, kept)) if same(kept, value) => {}
                _ => changed.push(id.as_str()),
            }
        }
        removed.extend(old.map(|(gone, _)| gone.clone()));
        Self { changed, removed }
    }
    fn settle<K, V>(&self, known: &mut BTreeMap<String, K>, now: &BTreeMap<String, V>, key: impl Fn(&V) -> K) {
        for id in &self.removed {
            known.remove(id);
        }
        for &id in &self.changed {
            let next = key(&now[id]);
            match known.get_mut(id) {
                Some(kept) => *kept = next,
                None => {
                    known.insert(id.to_owned(), next);
                }
            }
        }
    }
}

/// Whether a reader takes the tables beside its world, which no digest covers then.
pub(super) fn by_difference() -> bool {
    !observation_digest_enabled() && STATE.with(|state| state.borrow().reader.is_some())
}

/// One publication's differences, private until its envelope is written.
pub(super) struct Prepared<'a> {
    base: Option<u32>,
    revision: u32,
    memory: bool,
    tables: [Change<'a>; TABLES.len()],
}
impl<'a> Prepared<'a> {
    pub(super) fn prepare(snapshot: &'a WorldSnapshot, sight: &'a super::sight_transport::Prepared<'_>) -> Option<Self> {
        if !by_difference() {
            return None;
        }
        let memory = INSTANCE_MEMORY.with(|mode| mode.get());
        STATE.with(|state| {
            let mut state = state.borrow_mut();
            if state.reader != Some(state.revision) || state.memory != memory {
                state.known = None;
            }
            let known = state.known.as_ref();
            // Most ticks change no material, and then both snapshots share one table of them.
            let (now, before) = (&snapshot.shader_materials, known.map(|k| &k.materials));
            let same = before.is_some_and(|before| Shared::ptr_eq(before, now));
            let materials = |equal: fn(&ShaderMaterialDefinition, &ShaderMaterialDefinition) -> bool| match same {
                true => Change::default(),
                false => Change::between(before.map(|before| &**before), now, equal),
            };
            let tables = [
                Change::between(known.map(|k| &k.meshes), &sight.meshes.geometry3d, |&revision, mesh| revision == mesh.revision),
                Change::between(known.map(|k| &k.copies), &sight.meshes.instances, |&revision, copies| revision == copies.revision),
                Change::between(known.map(|k| &k.placements), &sight.meshes.placements, |old, new| old == new),
                Change::between(known.map(|k| &k.textures), &snapshot.data_textures, |&revision, texture| revision == texture.revision),
                Change::between(known.map(|k| &k.shown), &sight.rows, |old, new| old.is(new)),
                match (known, &sight.listed) {
                    (Some(known), Some(now)) if Arc::ptr_eq(&known.picture, now) => Change::default(),
                    (_, Some(now)) => Change::between(known.map(|k| &k.picture.places), &now.places, |old, new| old == new),
                    (_, None) => Change::default(),
                },
                materials(|old, new| old.differs_only_in_values(new)),
                materials(|old, new| old.uniforms == new.uniforms),
            ];
            // 0 names no publication.
            let revision = state.revision.checked_add(1).unwrap_or(1);
            Some(Self { base: known.map(|_| state.revision), revision, memory, tables })
        })
    }
    pub(super) fn change(&self, key: &str) -> Option<&Change<'a>> {
        TABLES.iter().position(|table| *table == key).map(|index| &self.tables[index])
    }
    pub(super) fn commit(self, snapshot: &WorldSnapshot, sight: &super::sight_transport::Prepared<'_>) {
        STATE.with(|state| {
            let mut state = state.borrow_mut();
            let known = state.known.get_or_insert_default();
            let [meshes, copies, placements, textures, shown, ..] = &self.tables;
            meshes.settle(&mut known.meshes, &sight.meshes.geometry3d, |mesh| mesh.revision);
            copies.settle(&mut known.copies, &sight.meshes.instances, |copies| copies.revision);
            placements.settle(&mut known.placements, &sight.meshes.placements, Clone::clone);
            textures.settle(&mut known.textures, &snapshot.data_textures, |texture| texture.revision);
            shown.settle(&mut known.shown, &sight.rows, Clone::clone);
            known.picture = sight.listed.clone().unwrap_or_default();
            known.materials = snapshot.shader_materials.clone();
            (state.revision, state.memory) = (self.revision, self.memory);
        });
    }
}
impl Serialize for Prepared<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Wire<'a> {
            format: &'static str,
            revision: u32,
            /// The revision these are differences from; without one the tables are complete.
            #[serde(skip_serializing_if = "Option::is_none")]
            base: Option<u32>,
            removed: BTreeMap<&'static str, &'a [String]>,
        }
        let gone = TABLES.iter().zip(&self.tables).filter(|(_, change)| !change.removed.is_empty());
        let removed = gone.map(|(&table, change)| (table, change.removed.as_slice())).collect();
        Wire { format: "world-tables-v1", revision: self.revision, base: self.base, removed }.serialize(serializer)
    }
}

/// The rows of a table that a publication carries: all of them, or the changed ones.
pub(super) fn rows<'a, V>(table: &'a BTreeMap<String, V>, only: Option<&'a Change<'a>>) -> impl ExactSizeIterator<Item = (&'a str, &'a V)> {
    let ids: Vec<&'a str> = match only {
        Some(change) => change.changed.clone(),
        None => table.keys().map(String::as_str).collect(),
    };
    ids.into_iter().map(|id| (id, &table[id]))
}

/// A new project's reader starts with nothing.
pub(super) fn clear() {
    STATE.with(|state| *state.borrow_mut() = State::default());
}
/// The reader took the world tables of this revision, or holds none (0).
#[unsafe(no_mangle)]
pub extern "C" fn unone_web_world_tables_read(revision: u32) {
    STATE.with(|state| state.borrow_mut().reader = Some(revision));
}

#[cfg(test)]
mod tests {
    use super::*;
    fn output() -> serde_json::Value {
        OUTPUT.with(|bytes| serde_json::from_slice(&bytes.borrow()).unwrap())
    }
    fn tick() -> serde_json::Value {
        assert_eq!(super::super::unone_web_tick(), 0, "{}", output());
        output()
    }
    fn ids(value: &serde_json::Value) -> Vec<&str> {
        value.as_object().map(|table| table.keys().map(String::as_str).collect()).unwrap_or_default()
    }
    // Ticks: 1 nothing; 2 moves a; 3 draws b in copies; 4 replaces b and drops a; 5 adds c; then nothing.
    fn load() {
        let script = r#"local v=buffer.create(3*36);local ix=buffer.create(12);local copy=buffer.create(64);local n=0
   for i=0,2 do buffer.writef32(v,i*36,i);for c=0,3 do buffer.writef32(v,i*36+20+c*4,1) end;buffer.writeu32(ix,i*4,i) end
   return {start=function(api) for _,id in {'a','b'} do api.geometry3d.set(id,{vertices=v,indices=ix}) end end,
    update=function(api) n+=1
     if n==2 then api.geometry3d.setTransform('a',{position={x=1,y=0,z=0}})
     elseif n==3 then api.geometry3d.setInstances('b',copy,1)
     elseif n==4 then buffer.writef32(v,0,9);api.geometry3d.set('b',{vertices=v,indices=ix});api.geometry3d.remove('a')
     elseif n==5 then api.geometry3d.set('c',{vertices=v,indices=ix}) end end}"#;
        let bytes =
            serde_json::to_vec(&serde_json::json!({"config":{"name":"tables","entry_script":"main.luau"},"script":script})).unwrap();
        assert_eq!(unsafe { super::super::unone_web_load_project(bytes.as_ptr(), bytes.len(), 42) }, 0, "{}", output());
        assert_eq!(super::super::unone_web_set_observation_digest(0), 0);
        assert_eq!(super::super::unone_web_set_instance_transport(1), 0);
        assert_eq!(ui_transport::unone_web_set_ui_transport(1), 0);
    }
    #[test]
    fn a_reader_that_names_its_revision_gets_only_what_changed() {
        load();
        let complete = tick();
        assert!(complete.get("world_tables").is_none(), "nobody has named a revision");
        assert!(complete["world"].get("picture").is_none(), "the list of what is drawn is not in the canonical world");
        unone_web_world_tables_read(0);
        let whole = {
            assert_eq!(ui_transport::unone_web_set_ui_transport(1), 0);
            output()
        };
        assert_eq!(whole["world_tables"], serde_json::json!({"format":"world-tables-v1","revision":1,"removed":{}}));
        assert_eq!(ids(&whole["world"]["geometry3d"]), ["a", "b"]);
        assert_eq!(ids(&whole["world"]["geometry3d_placements"]), ["a", "b"]);
        assert_eq!(ids(&whole["world"]["picture"]), ["mesh:a", "mesh:b", "world"]);
        assert_eq!(whole["world"]["picture"]["mesh:a"], serde_json::json!({"place": 0.0, "solid": true}));
        unone_web_world_tables_read(1);
        let moved = tick();
        assert_eq!(moved["world_tables"], serde_json::json!({"format":"world-tables-v1","revision":2,"base":1,"removed":{}}));
        assert_eq!(moved["world"]["geometry3d"], serde_json::json!({}));
        assert_eq!(moved["world"]["picture"], serde_json::json!({}), "solid meshes have no place among each other");
        assert_eq!(ids(&moved["world"]["geometry3d_placements"]), ["a"]);
        assert_eq!(moved["world"]["geometry3d_placements"]["a"]["transforms"][0]["position"]["x"], 1.0);
        unone_web_world_tables_read(2);
        let copies = tick();
        assert_eq!(ids(&copies["world"]["geometry3d"]), Vec::<&str>::new());
        assert_eq!(copies["world"]["geometry3d_instances"]["b"]["count"], 1);
        // Nobody read that one: the next holds everything again.
        let missed = tick();
        assert!(missed["world_tables"].get("base").is_none());
        assert_eq!(ids(&missed["world"]["geometry3d"]), ["b"]);
        unone_web_world_tables_read(4);
        assert_eq!(ids(&tick()["world"]["geometry3d"]), ["c"]);
        unone_web_world_tables_read(5);
        assert_eq!(super::super::unone_web_set_instance_transport(0), 0);
        let carried = output();
        assert!(carried["world_tables"].get("base").is_none(), "entries that carry their bytes are other entries");
        assert!(carried["world"]["geometry3d"]["c"]["vertices"].is_string());
    }
    // Ticks: 1 nothing; 2 sets the glow to what it is; 3 changes it; 4 gives a texture; then nothing.
    #[test]
    fn a_material_and_its_values_cross_apart_and_a_changed_value_brings_nothing_else() {
        let script = r#"local n=0
   return {start=function() end,update=function(api) n+=1
     if n==2 then api.shader.setUniform('fire','glow',1)
     elseif n==3 then api.shader.setUniform('fire','glow',5) end end}"#;
        let shade = "vec4 unoneShade(vec2 uv,vec4 color){return color*glow;}";
        let material = |glow: f64| serde_json::json!({"fragment": shade, "uniforms": {"glow": glow}});
        let scene = serde_json::json!({"entities": [], "shader_materials": {"fire": material(1.0), "ice": material(2.0)}});
        let project = serde_json::json!({"config":{"name":"materials","entry_script":"main.luau"},"scene":scene,"script":script});
        let bytes = serde_json::to_vec(&project).unwrap();
        assert_eq!(unsafe { super::super::unone_web_load_project(bytes.as_ptr(), bytes.len(), 42) }, 0, "{}", output());
        assert_eq!(super::super::unone_web_set_observation_digest(0), 0);
        let complete = tick();
        assert_eq!(complete["world"]["shader_materials"]["ice"]["uniforms"]["glow"], 2.0, "a complete world has whole materials");
        assert!(complete["world"].get("shader_uniforms").is_none());
        unone_web_world_tables_read(0);
        assert_eq!(ui_transport::unone_web_set_ui_transport(1), 0);
        let whole = output();
        assert_eq!(whole["world"]["shader_materials"]["fire"]["fragment"], shade);
        assert!(whole["world"]["shader_materials"]["fire"].get("uniforms").is_none(), "{whole}");
        assert_eq!(whole["world"]["shader_uniforms"], serde_json::json!({"fire": {"glow": 1.0}, "ice": {"glow": 2.0}}));
        let mut read = |revision: u32| {
            unone_web_world_tables_read(revision);
            let next = tick();
            (ids(&next["world"]["shader_materials"]).len(), next["world"]["shader_uniforms"].clone())
        };
        assert_eq!(read(1), (0, serde_json::json!({})), "the value it has already");
        assert_eq!(read(2), (0, serde_json::json!({"fire": {"glow": 5.0}})));
        assert_eq!(read(3), (0, serde_json::json!({})));
    }
    #[test]
    fn what_is_gone_is_named_and_a_digest_or_a_new_project_brings_the_complete_world_back() {
        load();
        unone_web_world_tables_read(0);
        for revision in 1..=3 {
            tick();
            unone_web_world_tables_read(revision);
        }
        let next = tick();
        assert_eq!(
            next["world_tables"]["removed"],
            serde_json::json!({"geometry3d":["a"],"geometry3d_instances":["b"],"geometry3d_placements":["a"],"picture":["mesh:a"]})
        );
        assert_eq!(ids(&next["world"]["geometry3d"]), ["b"]);
        unone_web_world_tables_read(4);
        assert_eq!(super::super::unone_web_set_observation_digest(1), 0);
        let digested = tick();
        assert!(digested.get("world_tables").is_none() && digested["world"].get("picture").is_none());
        assert_eq!(ids(&digested["world"]["geometry3d"]), ["b", "c"]);
        load();
        assert!(output().get("world_tables").is_none());
    }
}
