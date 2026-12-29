//! Optional official-player wire. Full canonical snapshots/digests are unchanged.
use super::byte_transport::instance_leases;
use super::publication::{elapsed_ms, measuring, record};
use super::world_presentation::{Packed, Presentation, Spans, canonical, span};
use super::*;
use std::{cell::Cell, collections::BTreeMap};
thread_local! {
    static ENABLED: Cell<bool> = const { Cell::new(false) };
    static EPOCH: Cell<u64> = const { Cell::new(1) };
    // JSON views remain readable until the next successful world publication.
    static LEASES: RefCell<Vec<unone_engine::UiImageBatchResource>> = const { RefCell::new(Vec::new()) };
    static CANONICAL: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}
pub(super) fn enabled() -> bool {
    ENABLED.with(Cell::get)
}
pub(super) fn epoch() -> u64 {
    EPOCH.with(Cell::get)
}
pub(super) fn retire() {
    super::entity_pose_transport::clear();
    super::particle_transport::clear();
    super::table_transport::clear();
    let had_ui = super::ui_tree_transport::clear();
    let had_fields = super::world_transport::clear();
    let had_cache = CANONICAL.with(|v| {
        let mut bytes = v.borrow_mut();
        let retained = bytes.capacity() > 0;
        *bytes = Vec::new();
        retained
    });
    let had_leases = LEASES.with(|v| {
        let mut leases = v.borrow_mut();
        let retained = !leases.is_empty();
        *leases = Vec::new();
        retained
    });
    // Only the retained-wire retirement boundary drops the hash prefix too.
    // Complete-JSON publications keep their normal bounded prefix reuse.
    if had_cache || had_leases || had_ui || had_fields {
        CANONICAL_HASHER.with(|v| *v.borrow_mut() = unone_engine::CanonicalHasher::default());
    }
}
pub(super) fn unload() {
    super::entity_pose_transport::unload();
    super::particle_transport::unload();
    super::table_transport::clear();
    super::sight_transport::clear();
    super::save_transport::clear();
    super::ui_tree_transport::clear();
    super::world_transport::clear();
    LEASES.with(|v| *v.borrow_mut() = Vec::new());
    CANONICAL.with(|v| *v.borrow_mut() = Vec::new());
    ENABLED.with(|v| v.set(false));
}
pub(super) fn new_runtime() -> Result<(), String> {
    let next = EPOCH.with(|e| e.get().checked_add(1)).ok_or("UI_IMAGE_TRANSPORT_EPOCH_LIMIT")?;
    EPOCH.with(|e| e.set(next));
    ENABLED.with(|v| v.set(false));
    super::save_transport::clear();
    super::table_transport::clear();
    super::sight_transport::clear();
    Ok(())
}
#[derive(Serialize)]
struct Memory {
    offset: usize,
    byte_length: usize,
}
#[derive(Serialize)]
struct Resource {
    revision: String,
    memory: Memory,
}
#[derive(Serialize)]
struct Transport {
    format: &'static str,
    epoch: String,
    resources: BTreeMap<String, Resource>,
}
#[derive(Serialize)]
struct Observation<'a, W: Serialize + ?Sized> {
    compiled_systems: &'static [String],
    project: &'a str,
    world: &'a W,
    #[serde(skip_serializing_if = "Option::is_none")]
    observation_digest: Option<&'a str>,
    #[serde(flatten)]
    save: &'a super::save_transport::Prepared<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    instance_transport: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ui_transport: Option<Transport>,
    #[serde(flatten)]
    ui_tree: &'a super::ui_tree_transport::Prepared,
    #[serde(flatten)]
    world_fields: &'a super::world_transport::Prepared,
    #[serde(skip_serializing_if = "Option::is_none")]
    entity_poses: Option<&'a super::entity_pose_transport::Prepared>,
    #[serde(skip_serializing_if = "Option::is_none")]
    particle_rows: Option<&'a super::particle_transport::Prepared>,
    #[serde(skip_serializing_if = "Option::is_none")]
    world_tables: Option<&'a super::table_transport::Prepared<'a>>,
}

fn finish_ui_publication(ui_tree: super::ui_tree_transport::Prepared, oversized: bool) {
    let released_ui = ui_tree.releases_large_bytes();
    ui_tree.commit();
    // Inline fallback already lives in OUTPUT. Keeping another >64 MiB copy
    // as scratch would defeat the lease budget, even while that UI is current.
    let shrunk = CANONICAL.with(|cache| {
        let mut bytes = cache.borrow_mut();
        if oversized {
            *bytes = Vec::new();
            true
        } else if bytes.capacity() > 1024 * 1024 && bytes.len() < bytes.capacity() / 4 {
            bytes.shrink_to_fit();
            true
        } else {
            false
        }
    });
    if released_ui || shrunk {
        CANONICAL_HASHER.with(|v| *v.borrow_mut() = unone_engine::CanonicalHasher::default());
    }
}
/// What crosses as packed rows beside the world instead of inside it, where the publication packs it.
type PackedRows<'a> = (
    Option<&'a super::entity_pose_transport::Prepared>,
    Option<&'a super::particle_transport::Prepared>,
    Option<&'a super::table_transport::Prepared<'a>>,
);
fn envelope<W: Serialize + ?Sized>(
    project: &str,
    world: &W,
    digest: Option<&str>,
    save: &super::save_transport::Prepared<'_>,
    (resources, ui_tree): (BTreeMap<String, Resource>, &super::ui_tree_transport::Prepared),
    world_fields: &super::world_transport::Prepared,
    (entity_poses, particle_rows, world_tables): PackedRows<'_>,
) -> Result<(), String> {
    let observation = Observation {
        compiled_systems: unone_engine::compiled_systems(),
        project,
        world,
        observation_digest: digest,
        save,
        instance_transport: INSTANCE_MEMORY.with(|m| m.get().then_some("wasm-memory-v1")),
        ui_transport: (!resources.is_empty()).then(|| Transport {
            format: "retained-image-batches-v1",
            epoch: EPOCH.with(|e| e.get().to_string()),
            resources,
        }),
        ui_tree,
        world_fields,
        entity_poses,
        particle_rows,
        world_tables,
    };
    OUTPUT.with(|out| {
        let mut bytes = out.borrow_mut();
        bytes.clear();
        serde_json::to_writer(&mut *bytes, &observation).map_err(|error| error.to_string())
    })
}
/// The complete canonical world in the CANONICAL scratch, its digest and how
/// long each took.
struct Encoded {
    spans: Spans,
    digest: Option<String>,
    work: unone_engine::CanonicalHashWork,
    encode_ms: f64,
    hash_ms: f64,
    /// The encoded UI is too large to lease, so it travels inline.
    oversized: bool,
}
/// Encodes the canonical world into the reused scratch, capturing each top-level
/// field's span, and hashes it when publications carry a digest.
fn encode_canonical(snapshot: &WorldSnapshot, packed: Packed, measuring: bool) -> Result<Encoded, String> {
    CANONICAL.with(|cache| {
        let started = measuring.then(std::time::Instant::now);
        let mut bytes = cache.borrow_mut();
        let spans = canonical(&mut bytes, snapshot, packed)?;
        let encode_ms = elapsed_ms(started);
        let started = measuring.then(std::time::Instant::now);
        let (digest, work) = if observation_digest_enabled() {
            let (digest, work) = CANONICAL_HASHER.with(|h| h.borrow_mut().hash(&bytes));
            (Some(digest), work)
        } else {
            (None, unone_engine::CanonicalHashWork::default())
        };
        let hash_ms = elapsed_ms(started);
        let oversized = span(&spans, "ui").is_some_and(|(start, end)| end - start > super::ui_tree_transport::MAX_ENCODED_BYTES);
        Ok(Encoded { spans, digest, work, encode_ms, hash_ms, oversized })
    })
}
/// Candidate UI-tree and world-field leases cut from the canonical bytes; the
/// current ones stay until these commit.
fn prepare_span_leases(spans: &Spans) -> Result<(super::ui_tree_transport::Prepared, super::world_transport::Prepared), String> {
    CANONICAL.with(|cache| {
        let bytes = cache.borrow();
        let ui_tree = super::ui_tree_transport::prepare(span(spans, "ui").map(|(start, end)| &bytes[start..end]), epoch())?;
        let world_fields = super::world_transport::prepare(spans.iter().map(|&(key, start, end)| (key, &bytes[start..end])), epoch())?;
        Ok((ui_tree, world_fields))
    })
}
/// A memory view of each image batch's immutable encoded definition, and the
/// resources that keep those bytes alive.
fn image_batch_resources(snapshot: &WorldSnapshot) -> (BTreeMap<String, Resource>, Vec<unone_engine::UiImageBatchResource>) {
    let mut resources = BTreeMap::new();
    let mut leases = Vec::new();
    for (id, resource) in &snapshot.ui_image_batches {
        let bytes = resource.encoded_json().get().as_bytes();
        resources.insert(
            id.clone(),
            Resource {
                revision: resource.revision().to_string(),
                memory: Memory { offset: bytes.as_ptr() as usize, byte_length: bytes.len() },
            },
        );
        leases.push(resource.clone());
    }
    (resources, leases)
}
pub(super) fn write(project: &str, snapshot: &WorldSnapshot, save: &super::save_transport::Prepared<'_>) -> Result<(), String> {
    let measuring = measuring();
    let entity_poses = super::entity_pose_transport::Prepared::prepare(snapshot)?;
    let sight = super::sight_transport::Prepared::prepare(snapshot);
    let particle_rows = super::particle_transport::Prepared::prepare(snapshot, sight.listed.as_ref().map(|listed| &listed.picture));
    let tables = super::table_transport::Prepared::prepare(snapshot, &sight);
    let packed = Packed { entities: entity_poses.is_some(), particles: particle_rows.is_some(), tables: tables.is_some() };
    let mut encoded = encode_canonical(snapshot, packed, measuring)?;
    if sight.meshes.joined() {
        // The canonical bytes place every mesh of a batch, not the joined one.
        encoded.spans.retain(|(key, ..)| *key != "geometry3d_placements");
    }
    let presentation_started = measuring.then(std::time::Instant::now);
    let (ui_tree, world_fields) = prepare_span_leases(&encoded.spans)?;
    let (resources, leases) = image_batch_resources(snapshot);
    let instances = instance_leases(snapshot, &sight);
    let presentation_ms = elapsed_ms(presentation_started);
    let envelope_started = measuring.then(std::time::Instant::now);
    envelope(
        project,
        &Presentation(snapshot, ui_tree.has_lease(), &world_fields, packed, tables.as_ref(), &sight),
        encoded.digest.as_deref(),
        save,
        (resources, &ui_tree),
        &world_fields,
        (entity_poses.as_ref(), particle_rows.as_ref(), tables.as_ref()),
    )?;
    let envelope_ms = elapsed_ms(envelope_started);
    // Retire previous leases only after the complete envelope was written.
    INSTANCE_BUFFERS.with(|out| *out.borrow_mut() = instances);
    LEASES.with(|out| *out.borrow_mut() = leases);
    world_fields.commit();
    super::entity_pose_transport::Prepared::commit(entity_poses);
    super::particle_transport::Prepared::commit(particle_rows);
    if let Some(tables) = tables {
        tables.commit(snapshot, &sight);
    }
    sight.commit();
    // A cleared/oversized UI must not leave its former large scratch allocation
    // or hash-prefix contents reachable indefinitely. Keep normal reuse while
    // the current complete canonical world still needs that capacity.
    finish_ui_publication(ui_tree, encoded.oversized);
    if measuring {
        record(
            [encoded.encode_ms, encoded.hash_ms, presentation_ms, envelope_ms],
            encoded.work,
            snapshot.frame,
            if snapshot.instances3d.is_empty() { "retained" } else { "retained-instances" },
        );
    }
    Ok(())
}
/// Enable the optional immutable-resource memory wire; 0 restores complete JSON.
#[unsafe(no_mangle)]
pub extern "C" fn unone_web_set_ui_transport(mode: i32) -> i32 {
    if ![0, 1].contains(&mode) {
        write_error("UI_IMAGE_TRANSPORT_INVALID: use 0 (complete JSON) or 1 (retained-image-batches-v1)");
        return -1;
    }
    RUNTIME.with(|runtime| {
        let runtime = runtime.borrow();
        let Some(runtime) = runtime.as_ref() else {
            write_error("runtime is not initialized");
            return -1;
        };
        let previous = ENABLED.with(|v| v.replace(mode == 1));
        let result = write_runtime_snapshot(runtime);
        if result != 0 {
            ENABLED.with(|v| v.set(previous));
        }
        result
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn write(project: &str, snapshot: &WorldSnapshot, save: Option<&serde_json::value::RawValue>) -> Result<(), String> {
        let prepared = super::super::save_transport::prepare(save, true, epoch())?;
        super::write(project, snapshot, &prepared)?;
        prepared.commit();
        Ok(())
    }
    fn output() -> serde_json::Value {
        OUTPUT.with(|o| serde_json::from_slice(&o.borrow()).unwrap())
    }
    #[test]
    fn declared_observation_keys_limit_only_digest_off_publications() {
        let runtime=EngineRuntime::load_source("keys","main.luau",
   "return {start=function(api) api.observation.set('screen','town'); api.observation.set('census',{a=1}) end,update=function() end}",None).unwrap();
        let snapshot = runtime.observe();
        let observations = |wire: &serde_json::Value| wire["world"]["observations"].clone();
        let keys = br#"["screen"]"#;
        assert_eq!(super::super::unone_web_set_observation_digest(1), 0);
        assert_eq!(unsafe { super::super::unone_web_set_observation_keys(keys.as_ptr(), keys.len()) }, -1, "keys need digests off");
        assert_eq!(super::super::unone_web_set_observation_digest(0), 0);
        for bad in [&br#"["screen","screen"]"#[..], br#"[""]"#, br#""screen""#, br#"{}"#] {
            assert_eq!(unsafe { super::super::unone_web_set_observation_keys(bad.as_ptr(), bad.len()) }, -1);
        }
        assert_eq!(unsafe { super::super::unone_web_set_observation_keys(keys.as_ptr(), keys.len()) }, 0);
        write("keys", &snapshot, None).unwrap();
        assert_eq!(observations(&output()), serde_json::json!({"screen":"town"}));
        let all = b"null";
        assert_eq!(unsafe { super::super::unone_web_set_observation_keys(all.as_ptr(), all.len()) }, 0);
        write("keys", &snapshot, None).unwrap();
        assert_eq!(observations(&output()), serde_json::json!({"census":{"a":1},"screen":"town"}));
        assert_eq!(unsafe { super::super::unone_web_set_observation_keys(keys.as_ptr(), keys.len()) }, 0);
        assert_eq!(super::super::unone_web_set_observation_digest(1), 0, "a digest restores every observation");
        write("keys", &snapshot, None).unwrap();
        assert_eq!(observations(&output())["census"], serde_json::json!({"a":1}));
        assert!(unone_engine::host_observation_keys().is_none());
    }
    fn load(asset: &str) {
        let script = format!(
            r#"local q={{asset='{asset}',rect={{x=0,y=0,width=100,height=100}},opacity=0.5}}
   return {{start=function(api)
    api.ui.imageBatch.define('art',{{bounds={{x=0,y=0,width=100,height=100}},quads={{q}}}})
    api.ui.setRoot({{kind='screen',id='s',node='s',children={{{{kind='image_batch',id='i',rect={{x=0,y=0,width=100,height=100}},content='art'}}}}}})
   end,update=function(api)api.ui.setRoot({{kind='screen',id='s',node='s',children={{{{kind='image_batch',id='i',rect={{x=0,y=0,width=100,height=100}},content='art',transform={{a=1,b=0,c=0,d=1,tx=5,ty=0}}}}}}}})end}}"#
        );
        let bytes =
            serde_json::to_vec(&serde_json::json!({"config":{"name":"retained","entry_script":"main.luau"},"script":script})).unwrap();
        assert_eq!(unsafe { unone_web_load_project(bytes.as_ptr(), bytes.len(), 42) }, 0, "{}", output());
    }
    fn definition(value: &serde_json::Value) -> serde_json::Value {
        let memory = &value["ui_transport"]["resources"]["art"]["memory"];
        let pointer = memory["offset"].as_u64().unwrap() as usize as *const u8;
        let length = memory["byte_length"].as_u64().unwrap() as usize;
        serde_json::from_slice(unsafe { std::slice::from_raw_parts(pointer, length) }).unwrap()
    }
    fn ui(value: &serde_json::Value) -> serde_json::Value {
        let memory = &value["ui_tree_transport"]["memory"];
        let pointer = memory["offset"].as_u64().unwrap() as usize as *const u8;
        let length = memory["byte_length"].as_u64().unwrap() as usize;
        serde_json::from_slice(unsafe { std::slice::from_raw_parts(pointer, length) }).unwrap()
    }
    fn restored_world(value: &serde_json::Value) -> serde_json::Value {
        let mut world = value["world"].clone();
        if value.get("ui_tree_transport").is_some() {
            world["ui"] = ui(value);
        }
        for (key, field) in value["world_transport"]["fields"].as_object().into_iter().flatten() {
            world[key] = leased(field);
        }
        world
    }
    fn leased(field: &serde_json::Value) -> serde_json::Value {
        let pointer = field["memory"]["offset"].as_u64().unwrap() as usize as *const u8;
        let length = field["memory"]["byte_length"].as_u64().unwrap() as usize;
        serde_json::from_slice(unsafe { std::slice::from_raw_parts(pointer, length) }).unwrap()
    }
    #[test]
    fn retained_memory_wire_is_complete_digest_equivalent_and_camera_updates_reuse_lease() {
        load("texture://a");
        let full = output();
        assert!(full["world"]["ui_image_batches"].is_object());
        assert_eq!(unone_web_set_ui_transport(1), 0);
        let wire = output();
        let resource = definition(&wire);
        assert!(wire["world"].get("ui_image_batches").is_none());
        assert_eq!(wire["observation_digest"], full["observation_digest"]);
        let mut restored = restored_world(&wire);
        restored["ui_image_batches"] = serde_json::json!({"art":resource});
        assert_eq!(restored, full["world"]);
        assert_eq!(super::super::unone_web_tick(), 0);
        let moved = output();
        assert_eq!(moved["ui_transport"], wire["ui_transport"]);
        assert_eq!(ui(&moved)["children"][0]["transform"]["tx"], 5.0);
        RUNTIME.with(|r| {
            assert_eq!(moved["observation_digest"], unone_engine::observation_digest(&r.borrow().as_ref().unwrap().observe()).unwrap())
        });
        assert_eq!(unone_web_set_ui_transport(9), -1);
        assert!(enabled());
        assert_eq!(unone_web_set_ui_transport(0), 0);
        assert_eq!(output()["observation_digest"], moved["observation_digest"]);
        LEASES.with(|v| assert!(v.borrow().is_empty()));
        CANONICAL.with(|v| assert_eq!(v.borrow().capacity(), 0));
    }
    #[test]
    fn reload_with_reused_resource_revisions_changes_epoch_and_old_generation_is_retired() {
        load("texture://before");
        assert_eq!(unone_web_set_ui_transport(1), 0);
        let before = output();
        let owned = definition(&before);
        load("texture://after");
        assert_eq!(unone_web_set_ui_transport(1), 0);
        let after = output();
        assert_ne!(before["ui_transport"]["epoch"], after["ui_transport"]["epoch"]);
        assert_eq!(definition(&after)["quads"][0]["asset"], "texture://after");
        assert_eq!(owned["quads"][0]["asset"], "texture://before");
        LEASES.with(|v| assert_eq!(v.borrow().len(), 1));
        assert_eq!(unone_web_set_ui_transport(0), 0);
    }
    #[test]
    fn borrowed_presentation_filters_only_the_registry_and_reuses_output_storage() {
        load("texture://borrowed");
        let mut snapshot = RUNTIME.with(|runtime| runtime.borrow().as_ref().unwrap().observe());
        snapshot.frame = 321;
        snapshot.time_seconds = 100. - 3.1 - 3.1;
        snapshot.observations.insert(
            "nested".into(),
            serde_json::json!({"ui_image_batches":{"retain":true},"small":1e-220,"escaped":"繁中\n\"\\","array":[]}),
        );
        snapshot.physical_input_receipt =
            Some(unone_engine::PhysicalReceipt { profile: "ordered_physical_v1", epoch: 2, through_sequence: 9 });
        snapshot.ui_cursor = Some(serde_json::from_value(serde_json::json!({"kind":"hidden"})).unwrap());
        let mut expected = serde_json::to_value(&snapshot).unwrap();
        expected.as_object_mut().unwrap().remove("ui_image_batches");
        let fields = super::super::world_transport::prepare(std::iter::empty(), epoch()).unwrap();
        let sight = super::super::sight_transport::Prepared::prepare(&snapshot);
        assert_eq!(serde_json::to_value(Presentation(&snapshot, false, &fields, Packed::default(), None, &sight)).unwrap(), expected);
        let save = serde_json::value::to_raw_value(&serde_json::json!({"large":"x".repeat(64*1024)})).unwrap();
        for memory in [false, true] {
            INSTANCE_MEMORY.with(|v| v.set(memory));
            write("borrowed", &snapshot, Some(&save)).unwrap();
            let value = output();
            assert_eq!(restored_world(&value), expected);
            assert_eq!(value["observation_digest"], unone_engine::observation_digest(&snapshot).unwrap());
            assert_eq!(value.get("instance_transport").is_some(), memory);
            assert_eq!(definition(&value)["quads"][0]["asset"], "texture://borrowed");
            let pointer = OUTPUT.with(|v| v.borrow().as_ptr());
            for _ in 0..8 {
                write("borrowed", &snapshot, Some(&save)).unwrap();
                assert_eq!(OUTPUT.with(|v| v.borrow().as_ptr()), pointer);
            }
        }
    }
    #[test]
    fn unload_retires_leases_and_releases_the_canonical_cache() {
        load("texture://unload");
        assert_eq!(unone_web_set_ui_transport(1), 0);
        CANONICAL.with(|v| assert!(v.borrow().capacity() > 0));
        LEASES.with(|v| assert!(!v.borrow().is_empty()));
        unload();
        assert!(!enabled());
        CANONICAL.with(|v| assert_eq!(v.borrow().capacity(), 0));
        LEASES.with(|v| assert_eq!(v.borrow().capacity(), 0));
    }
    #[test]
    fn removing_the_last_resource_retires_resource_bytes_without_clearing_the_ui_lease() {
        let script = r#"return {start=function(api)
   api.ui.imageBatch.define('art',{bounds={x=0,y=0,width=100,height=100},quads={{asset='texture://release',rect={x=0,y=0,width=100,height=100}}}})
   api.ui.setRoot({kind='screen',id='s',node='s',children={{kind='image_batch',id='i',rect={x=0,y=0,width=100,height=100},content='art'}}})
   end,update=function(api)
   api.ui.setRoot({kind='screen',id='s',node='s',children={{kind='panel',id='empty',rect={x=0,y=0,width=1,height=1}}}})
   assert(api.ui.imageBatch.remove('art'))
   end}"#;
        let bytes =
            serde_json::to_vec(&serde_json::json!({"config":{"name":"release","entry_script":"main.luau"},"script":script})).unwrap();
        assert_eq!(unsafe { unone_web_load_project(bytes.as_ptr(), bytes.len(), 42) }, 0);
        assert_eq!(unone_web_set_ui_transport(1), 0);
        CANONICAL_HASHER.with(|v| assert!(v.borrow_mut().hash(&vec![0; 1024 * 1024]).1.cache_storage_bytes > 0));
        CANONICAL.with(|v| v.borrow_mut().reserve(4 * 1024 * 1024));
        assert_eq!(super::super::unone_web_tick(), 0);
        let value = output();
        assert!(value.get("ui_transport").is_none());
        CANONICAL.with(|v| assert!(v.borrow().capacity() < 1024 * 1024));
        LEASES.with(|v| assert_eq!(v.borrow().len(), 0));
        assert!(value["world"].get("ui").is_none());
        assert_eq!(ui(&value)["children"][0]["id"], "empty");
        CANONICAL_HASHER.with(|v| assert_eq!(v.borrow_mut().hash(b"").1.cache_storage_bytes, 0));
        RUNTIME.with(|v| {
            assert_eq!(value["observation_digest"], unone_engine::observation_digest(&v.borrow().as_ref().unwrap().observe()).unwrap())
        });
    }
    #[test]
    fn retained_resources_and_instances_share_both_transports_without_digest_or_lease_changes() {
        let script = r#"return {start=function(api)
   api.ui.imageBatch.define('art',{bounds={x=0,y=0,width=100,height=100},quads={{asset='texture://mixed',rect={x=0,y=0,width=100,height=100}}}})
   api.ui.setRoot({kind='screen',id='s',node='s',children={{kind='image_batch',id='i',rect={x=0,y=0,width=100,height=100},content='art'}}})
   local b=buffer.create(40);buffer.writef32(b,24,1);buffer.writef32(b,28,1);buffer.writef32(b,32,1);buffer.writef32(b,36,1)
   api.instances3d.set('crowd','mesh://unit',b)
   end,update=function()end}"#;
        let bytes = serde_json::to_vec(&serde_json::json!({"config":{"name":"mixed","entry_script":"main.luau"},"script":script})).unwrap();
        assert_eq!(unsafe { unone_web_load_project(bytes.as_ptr(), bytes.len(), 42) }, 0);
        let full = output();
        assert_eq!(unone_web_set_ui_transport(1), 0);
        for memory in [false, true] {
            assert_eq!(super::super::unone_web_set_instance_transport(i32::from(memory)), 0);
            let value = output();
            assert_eq!(value["observation_digest"], full["observation_digest"]);
            assert_eq!(definition(&value)["quads"][0]["asset"], "texture://mixed");
            assert_eq!(value["world"]["instances3d"]["crowd"].get("memory").is_some(), memory);
            assert_eq!(value["world"]["instances3d"]["crowd"].get("data").is_some(), !memory);
            INSTANCE_BUFFERS.with(|v| assert_eq!(v.borrow().len(), usize::from(memory)));
            LEASES.with(|v| assert_eq!(v.borrow().len(), 1));
        }
    }
    #[test]
    fn the_particle_registry_keeps_its_canonical_bytes_while_snapshots_share_it() {
        load("texture://particles");
        assert_eq!(unone_web_set_ui_transport(1), 0);
        let mut snapshot = RUNTIME.with(|r| r.borrow().as_ref().unwrap().observe());
        let spark: unone_engine::ParticleDefinition =
            serde_json::from_value(serde_json::json!({"version":1,"duration_frames":1,"emitters":[{"id":"sparks",
   "count":3,"interval_frames":1,"lifetime_frames":10,"size_start":1.5,"size_end":-0.0,"color_start":[1,1,1,1],"color_end":[1,1,1,0]}]}))
            .unwrap();
        unone_engine::Shared::make_mut(&mut snapshot.particle_effects).insert("spark".into(), spark.clone());
        let publish = |snapshot: &WorldSnapshot| {
            write("particles", snapshot, None).unwrap();
            let value = output();
            let mut expected = serde_json::to_value(snapshot).unwrap();
            expected.as_object_mut().unwrap().remove("ui_image_batches");
            assert_eq!(restored_world(&value), expected, "the published world is the complete canonical world");
            assert_eq!(value["observation_digest"], unone_engine::observation_digest(snapshot).unwrap(), "and its digest is exact");
        };
        publish(&snapshot);
        // Shared with the last snapshot: its kept bytes are written again.
        snapshot.frame += 1;
        publish(&snapshot);
        // A changed registry is a private copy without kept bytes, so it is encoded again.
        let mut changed = spark;
        changed.duration_frames += 1;
        unone_engine::Shared::make_mut(&mut snapshot.particle_effects).insert("spark".into(), changed);
        snapshot.frame += 1;
        publish(&snapshot);
        assert_eq!(restored_world(&output())["particle_effects"]["spark"]["duration_frames"], 2);
        // An empty registry is omitted.
        snapshot.particle_effects = Default::default();
        snapshot.frame += 1;
        write("particles", &snapshot, None).unwrap();
        assert!(restored_world(&output()).get("particle_effects").is_none());
        assert_eq!(unone_web_set_ui_transport(0), 0);
    }
    #[test]
    fn large_world_fields_lease_by_revision_and_unchanged_fields_keep_their_view() {
        load("texture://fields");
        assert_eq!(unone_web_set_ui_transport(1), 0);
        let mut snapshot = RUNTIME.with(|r| r.borrow().as_ref().unwrap().observe());
        snapshot.observations.insert("terrain".into(), serde_json::json!("x".repeat(4096)));
        write("fields", &snapshot, None).unwrap();
        let first = output();
        let observations = first["world_transport"]["fields"]["observations"].clone();
        assert_eq!(first["world_transport"]["format"], "world-fields-memory-v1");
        assert!(first["world"].get("observations").is_none());
        assert!(first["world_transport"]["fields"].get("frame").is_none());
        assert_eq!(first["world"]["frame"], snapshot.frame);
        let mut expected = serde_json::to_value(&snapshot).unwrap();
        expected.as_object_mut().unwrap().remove("ui_image_batches");
        assert_eq!(restored_world(&first), expected);
        assert_eq!(first["observation_digest"], unone_engine::observation_digest(&snapshot).unwrap());
        snapshot.frame += 1;
        write("fields", &snapshot, None).unwrap();
        let same = output();
        assert_eq!(same["world_transport"]["fields"]["observations"], observations);
        snapshot.observations.insert("terrain".into(), serde_json::json!("y".repeat(4096)));
        write("fields", &snapshot, None).unwrap();
        let changed = output();
        assert_ne!(changed["world_transport"]["fields"]["observations"]["revision"], observations["revision"]);
        assert_eq!(restored_world(&changed)["observations"]["terrain"].as_str().unwrap().as_bytes()[0], b'y');
        // Complete JSON restores every field inline and retires the leases.
        assert_eq!(unone_web_set_ui_transport(0), 0);
        let full = output();
        assert!(full.get("world_transport").is_none());
        assert!(full["world"]["observations"].is_object());
    }
    #[test]
    fn retained_meshes_publish_stable_memory_views_and_complete_base64_without_memory() {
        let script = r#"local v=buffer.create(3*36);local ix=buffer.create(12)
   for i=0,2 do buffer.writef32(v,i*36,i);for c=0,3 do buffer.writef32(v,i*36+20+c*4,1) end;buffer.writeu32(ix,i*4,i) end
   return {start=function(api)api.geometry3d.set('tri',{vertices=v,indices=ix})end,
    update=function(api)api.geometry3d.setTransform('tri',{position={x=1,y=0,z=0}})end}"#;
        let bytes = serde_json::to_vec(&serde_json::json!({"config":{"name":"mesh","entry_script":"main.luau"},"script":script})).unwrap();
        assert_eq!(unsafe { unone_web_load_project(bytes.as_ptr(), bytes.len(), 42) }, 0, "{}", output());
        // Without memory views the wire inlines base64; the canonical entry and its digest never carry bytes.
        let full = output();
        let inline = full["world"]["geometry3d"]["tri"].clone();
        assert!(inline["vertices"].is_string() && inline["indices"].is_string());
        assert_eq!(unone_web_set_ui_transport(1), 0);
        assert_eq!(super::super::unone_web_set_instance_transport(1), 0);
        let wire = output();
        let mesh = &wire["world"]["geometry3d"]["tri"];
        assert!(mesh.get("vertices").is_none());
        assert_eq!(mesh["revision"], inline["revision"]);
        assert_eq!(wire["observation_digest"], full["observation_digest"]);
        let read = |view: &serde_json::Value| {
            let pointer = view["offset"].as_u64().unwrap() as usize as *const u8;
            unsafe { std::slice::from_raw_parts(pointer, view["byte_length"].as_u64().unwrap() as usize) }.to_vec()
        };
        let snapshot = RUNTIME.with(|r| r.borrow().as_ref().unwrap().observe());
        let owned = &snapshot.geometry3d["tri"];
        assert!(serde_json::to_value(owned).unwrap().get("vertices").is_none());
        assert_eq!(read(&mesh["memory"]["vertices"]), owned.vertices.to_vec());
        assert_eq!(read(&mesh["memory"]["indices"]), owned.indices.to_vec());
        assert!(wire.get("world_transport").is_none_or(|t| t["fields"].get("geometry3d").is_none()), "meshes are never leased as JSON");
        // A placement-only tick keeps the same bytes and memory views.
        assert_eq!(super::super::unone_web_tick(), 0);
        let moved = output();
        assert_eq!(moved["world"]["geometry3d"]["tri"]["memory"], mesh["memory"]);
        assert_eq!(moved["world"]["geometry3d_placements"]["tri"]["transforms"][0]["position"]["x"], 1.0);
        assert_eq!(super::super::unone_web_set_instance_transport(0), 0);
        assert!(output()["world"]["geometry3d"]["tri"]["vertices"].is_string());
    }
    #[test]
    fn timed_effects_publish_their_rows_beside_the_world_and_resend_nothing_while_they_age() {
        let script = r#"return {start=function(api)api.fx.emit('ring',{at={x=1,y=0,z=0}})end,update=function()end}"#;
        let kinds = serde_json::json!({"ring": {"clock": "engine", "max_alive": 4, "life": "held", "fade": {"in": 0.1, "out": 0.2},
            "parts": {"p": {"shape": {"kind": "ring"}, "radius": {"speed": 1}}}}});
        let bytes = serde_json::to_vec(
            &serde_json::json!({"config":{"name":"fx","entry_script":"main.luau"},"script":script,"scene":{"fx_kinds":kinds}}),
        )
        .unwrap();
        assert_eq!(unsafe { unone_web_load_project(bytes.as_ptr(), bytes.len(), 42) }, 0, "{}", output());
        let full = output();
        assert!(full["world"]["fx_draw"]["rows"]["data"].is_string(), "base64 without memory views");
        assert_eq!(full["world"]["fx"]["kinds"]["ring"]["alive"], 1);
        assert_eq!(super::super::unone_web_set_instance_transport(1), 0);
        let wire = output();
        let draw = &wire["world"]["fx_draw"];
        assert_eq!(draw["format"], "fx-rows-v1");
        assert_eq!(wire["observation_digest"], full["observation_digest"], "the draw data is not observed");
        let read = |view: &serde_json::Value| {
            let pointer = view["offset"].as_u64().unwrap() as usize as *const u8;
            unsafe { std::slice::from_raw_parts(pointer, view["byte_length"].as_u64().unwrap() as usize) }.to_vec()
        };
        let row = read(&draw["rows"]["memory"]);
        let x = f32::from_le_bytes(row[32..36].try_into().unwrap());
        assert_eq!(x, 1.0, "the piece's point");
        assert_eq!(super::super::unone_web_tick(), 0);
        let later = output();
        assert_eq!(later["world"]["fx_draw"]["rows"], draw["rows"], "aging resends nothing");
        assert!(later["world"]["fx_draw"]["clocks"][0].as_f64().unwrap() > draw["clocks"][0].as_f64().unwrap());
        assert_eq!(super::super::unone_web_set_instance_transport(0), 0);
    }
    #[test]
    fn timed_effects_reach_the_player_however_many_kinds_a_scene_declares() {
        // Past a kilobyte the fx observation would be leased as JSON, and the draw rows that ride beside it lost.
        let script = r#"return {start=function(api)api.fx.emit('k0',{at={x=1,y=0,z=0}})end,update=function()end}"#;
        let kinds: serde_json::Map<String, serde_json::Value> = (0..60)
            .map(|i| {
                let kind = serde_json::json!({"clock": "engine", "max_alive": 4, "life": "held", "fade": {"in": 0, "out": 0},
                    "parts": {"p": {"shape": {"kind": "ring"}}}});
                (format!("k{i}"), kind)
            })
            .collect();
        let bytes = serde_json::to_vec(
            &serde_json::json!({"config":{"name":"fx","entry_script":"main.luau"},"script":script,"scene":{"fx_kinds":kinds}}),
        )
        .unwrap();
        assert_eq!(unsafe { unone_web_load_project(bytes.as_ptr(), bytes.len(), 42) }, 0, "{}", output());
        assert!(serde_json::to_string(&output()["world"]["fx"]).unwrap().len() > super::super::world_transport::MIN_LEASED_BYTES);
        assert_eq!(unone_web_set_ui_transport(1), 0);
        assert_eq!(super::super::unone_web_set_instance_transport(1), 0);
        for _ in 0..2 {
            let wire = output();
            assert!(wire["world"]["fx_draw"]["rows"]["memory"].is_object(), "the rows reach the player");
            assert_eq!(wire["world"]["fx"]["kinds"]["k0"]["alive"], 1);
            assert!(wire.get("world_transport").is_none_or(|t| t["fields"].get("fx").is_none()), "fx is never leased as JSON");
            assert_eq!(super::super::unone_web_tick(), 0);
        }
        assert_eq!(super::super::unone_web_set_instance_transport(0), 0);
        assert_eq!(unone_web_set_ui_transport(0), 0);
    }
    #[test]
    fn packed_mesh_copies_publish_their_bytes_beside_their_canonical_count() {
        let script = r#"local v=buffer.create(3*36);local ix=buffer.create(12)
   for i=0,2 do buffer.writef32(v,i*36,i);for c=0,3 do buffer.writef32(v,i*36+20+c*4,1) end;buffer.writeu32(ix,i*4,i) end
   local b=buffer.create(256)
   for i,f in {2,0,0, .5,1,0, 0,0,1, 3,0,0, 1,1,1,.5} do buffer.writef32(b,(i-1)*4,f) end
   local n=0
   return {start=function(api)api.geometry3d.set('tri',{vertices=v,indices=ix});api.geometry3d.setInstances('tri',b,1)end,
    update=function(api)n+=1;buffer.writef32(b,36,n);api.geometry3d.setInstances('tri',b,1)end}"#;
        let bytes =
            serde_json::to_vec(&serde_json::json!({"config":{"name":"copies","entry_script":"main.luau"},"script":script})).unwrap();
        assert_eq!(unsafe { unone_web_load_project(bytes.as_ptr(), bytes.len(), 42) }, 0, "{}", output());
        let full = output();
        let inline = full["world"]["geometry3d_instances"]["tri"].clone();
        assert_eq!((inline["count"].as_u64(), inline["format"].as_str()), (Some(1), Some("f32le-axes3-p3-rgba4-v1")));
        let snapshot = RUNTIME.with(|r| r.borrow().as_ref().unwrap().observe());
        let owned = snapshot.geometry3d_instances["tri"].clone();
        assert_eq!(owned.bytes.len(), 64, "only count records are kept");
        assert_eq!(inline["data"].as_str(), Some(owned.data()));
        assert!(serde_json::to_value(&owned).unwrap().get("data").is_none(), "canonical copies carry no bytes");
        assert_eq!(unone_web_set_ui_transport(1), 0);
        assert_eq!(super::super::unone_web_set_instance_transport(1), 0);
        let wire = output();
        let copies = &wire["world"]["geometry3d_instances"]["tri"];
        assert!(copies.get("data").is_none());
        assert_eq!(wire["observation_digest"], full["observation_digest"]);
        let view = &copies["memory"];
        let pointer = view["offset"].as_u64().unwrap() as usize as *const u8;
        assert_eq!(unsafe { std::slice::from_raw_parts(pointer, view["byte_length"].as_u64().unwrap() as usize) }, &owned.bytes[..]);
        assert!(
            wire.get("world_transport").is_none_or(|t| t["fields"].get("geometry3d_instances").is_none()),
            "copies are never leased as JSON"
        );
        assert_eq!(super::super::unone_web_tick(), 0);
        let moved = output();
        assert_ne!(moved["world"]["geometry3d_instances"]["tri"]["revision"], copies["revision"]);
        assert_eq!(
            moved["world"]["geometry3d"]["tri"]["revision"], wire["world"]["geometry3d"]["tri"]["revision"],
            "the mesh is untouched"
        );
        assert_eq!(super::super::unone_web_set_instance_transport(0), 0);
    }
    #[test]
    fn data_textures_publish_texels_beside_their_canonical_shape() {
        let script = r#"local t=buffer.create(16);for i=0,3 do buffer.writei32(t,i*4,-i) end
   return {start=function(api)api.texture.set('heights',{width=2,height=2,format='r32i',data=t})end,
    update=function(api)local c=buffer.create(4);buffer.writei32(c,0,99);api.texture.update('heights',{x=1,y=1,width=1,height=1,data=c})end}"#;
        let bytes =
            serde_json::to_vec(&serde_json::json!({"config":{"name":"texels","entry_script":"main.luau"},"script":script})).unwrap();
        assert_eq!(unsafe { unone_web_load_project(bytes.as_ptr(), bytes.len(), 42) }, 0, "{}", output());
        let full = output();
        let inline = full["world"]["data_textures"]["heights"].clone();
        assert_eq!((inline["width"].as_u64(), inline["format"].as_str()), (Some(2), Some("r32i")));
        let snapshot = RUNTIME.with(|r| r.borrow().as_ref().unwrap().observe());
        let owned = &snapshot.data_textures["heights"];
        assert_eq!(inline["data"].as_str(), Some(owned.encoded()));
        let decoded = owned.bytes.to_vec();
        assert_eq!(i32::from_le_bytes(decoded[12..16].try_into().unwrap()), -3);
        assert_eq!(unone_web_set_ui_transport(1), 0);
        assert_eq!(super::super::unone_web_set_instance_transport(1), 0);
        let wire = output();
        let texture = &wire["world"]["data_textures"]["heights"];
        assert!(texture.get("data").is_none());
        assert_eq!(wire["observation_digest"], full["observation_digest"]);
        let view = &texture["memory"];
        let pointer = view["offset"].as_u64().unwrap() as usize as *const u8;
        assert_eq!(unsafe { std::slice::from_raw_parts(pointer, view["byte_length"].as_u64().unwrap() as usize) }, &decoded[..]);
        assert!(wire.get("world_transport").is_none_or(|t| t["fields"].get("data_textures").is_none()), "texels are never leased as JSON");
        assert_eq!(super::super::unone_web_tick(), 0);
        let updated = output();
        assert_ne!(updated["world"]["data_textures"]["heights"]["revision"], texture["revision"]);
        assert_eq!(super::super::unone_web_set_instance_transport(0), 0);
    }
    #[test]
    fn ordinary_ui_without_registry_uses_a_stable_current_lease_and_complete_canonical_bytes() {
        let script = r#"return {start=function(api)api.ui.setRoot({kind='screen',id='s',node='s',children={{kind='text',id='text',rect={x=0,y=0,width=1,height=1},text='中文\\n\"\\'}}})end,update=function()end}"#;
        let bytes =
            serde_json::to_vec(&serde_json::json!({"config":{"name":"ordinary","entry_script":"main.luau"},"script":script})).unwrap();
        assert_eq!(unsafe { unone_web_load_project(bytes.as_ptr(), bytes.len(), 42) }, 0, "{}", output());
        let full = output();
        assert_eq!(unone_web_set_ui_transport(1), 0);
        let first = output();
        assert!(first.get("ui_transport").is_none());
        assert!(first["world"].get("ui").is_none());
        assert_eq!(ui(&first), full["world"]["ui"]);
        assert_eq!(first["observation_digest"], full["observation_digest"]);
        for _ in 0..8 {
            assert_eq!(super::super::unone_web_tick(), 0);
            assert_eq!(output()["ui_tree_transport"], first["ui_tree_transport"]);
        }
        let mut snapshot = RUNTIME.with(|r| r.borrow().as_ref().unwrap().observe());
        snapshot.observations.insert("nested".into(),serde_json::json!({"ui":{"ui_image_batches":"retain"},"ui_image_batches":{"ui":"retain"},"escape":"\\\"\n中文","number":1e-220}));
        let mut encoded = Vec::new();
        let (start, end) = span(&canonical(&mut encoded, &snapshot, Packed::default()).unwrap(), "ui").unwrap();
        assert_eq!(encoded, serde_json::to_vec(&snapshot).unwrap());
        assert_eq!(&encoded[start..end], serde_json::to_vec(snapshot.ui.as_ref().unwrap()).unwrap());
        snapshot.ui = None;
        assert!(span(&canonical(&mut encoded, &snapshot, Packed::default()).unwrap(), "ui").is_none());
        assert_eq!(encoded, serde_json::to_vec(&snapshot).unwrap());
    }
    #[test]
    fn a_screen_whose_children_are_kept_encodes_exactly_like_a_whole_one() {
        let script = r#"local n=0
   local function row(i,x)return {kind=i%3==0 and 'button' or 'text',id='r'..i,rect={x=x,y=i,width=9,height=1},text='第'..i..' "}],',action=i%3==0 and 'go' or nil,style={opacity=.5,color={1,1,1,1}}}end
   return {start=function()end,update=function(api)
    n=n+1;local list={}
    for i=1,(n==5 and 6 or 12) do list[i]=row(n==7 and 13-i or i,i==4 and n or 1.5) end
    if n~=3 then api.ui.setRoot({kind='screen',id=n==6 and 'other' or 's',node='s',children=list,budget={max_nodes=64+(n==8 and 1 or 0)}}) end
   end}"#;
        let bytes = serde_json::to_vec(&serde_json::json!({"config":{"name":"kept","entry_script":"main.luau"},"script":script})).unwrap();
        assert_eq!(unsafe { unone_web_load_project(bytes.as_ptr(), bytes.len(), 42) }, 0, "{}", output());
        let digest = observation_digest_enabled();
        unone_web_set_observation_digest(0);
        for _ in 0..10 {
            assert_eq!(super::super::unone_web_tick(), 0);
            let snapshot = RUNTIME.with(|r| r.borrow().as_ref().unwrap().observe());
            let mut encoded = Vec::new();
            canonical(&mut encoded, &snapshot, Packed::default()).unwrap();
            assert_eq!(encoded, serde_json::to_vec(&snapshot).unwrap());
        }
        unone_web_set_observation_digest(digest.into());
        super::super::ui_node_encoding::clear();
    }
    #[test]
    fn identical_ui_bytes_do_not_reuse_private_resource_usage_or_hide_registry_updates() {
        let script = r#"local q={asset='texture://usage',rect={x=0,y=0,width=1,height=1}}
   return {start=function(api)
    api.ui.imageBatch.define('art',{bounds={x=0,y=0,width=100,height=100},quads={q}})
    api.ui.setRoot({kind='screen',id='s',node='s',children={{kind='image_batch',id='i',rect={x=0,y=0,width=100,height=100},content='art'}}})
   end,update=function(api)
    api.ui.imageBatch.define('art',{bounds={x=0,y=0,width=100,height=100},quads={q,q}})
    api.ui.setRoot({kind='screen',id='s',node='s',children={{kind='image_batch',id='i',rect={x=0,y=0,width=100,height=100},content='art'}}})
   end}"#;
        let bytes = serde_json::to_vec(&serde_json::json!({"config":{"name":"usage","entry_script":"main.luau"},"script":script})).unwrap();
        assert_eq!(unsafe { unone_web_load_project(bytes.as_ptr(), bytes.len(), 42) }, 0);
        assert_eq!(unone_web_set_ui_transport(1), 0);
        let before = output();
        let usage = RUNTIME.with(|r| r.borrow().as_ref().unwrap().observe().ui.unwrap().usage().logical_nodes);
        assert_eq!(super::super::unone_web_tick(), 0);
        let after = output();
        assert_eq!(after["ui_tree_transport"], before["ui_tree_transport"]);
        assert_ne!(after["ui_transport"]["resources"]["art"]["revision"], before["ui_transport"]["resources"]["art"]["revision"]);
        assert_eq!(definition(&after)["quads"].as_array().unwrap().len(), 2);
        assert_eq!(RUNTIME.with(|r| r.borrow().as_ref().unwrap().observe().ui.unwrap().usage().logical_nodes), usage + 1);
    }
    #[test]
    fn no_ui_world_retires_the_previous_ui_lease_and_reuses_retained_scratch() {
        load("texture://direct");
        assert_eq!(unone_web_set_ui_transport(1), 0);
        let first = output();
        let snapshot = RUNTIME.with(|r| r.borrow().as_ref().unwrap().observe());
        let mut no_ui = snapshot.clone();
        no_ui.ui = None;
        no_ui.ui_image_batches.clear();
        assert_eq!(publish_snapshot("direct", &no_ui, None), 0);
        let direct = output();
        assert!(enabled());
        assert!(direct.get("ui_tree_transport").is_none());
        assert!(direct.get("ui_transport").is_none());
        assert_eq!(restored_world(&direct), serde_json::to_value(&no_ui).unwrap());
        assert_eq!(direct["observation_digest"], unone_engine::observation_digest(&no_ui).unwrap());
        // Later no-UI frames reuse the retained canonical scratch instead of reallocating it.
        let scratch = CANONICAL.with(|v| v.borrow().as_ptr());
        assert_eq!(publish_snapshot("direct", &no_ui, None), 0);
        CANONICAL.with(|v| assert_eq!(v.borrow().as_ptr(), scratch));
        assert_eq!(publish_snapshot("restore", &snapshot, None), 0);
        let restored = output();
        assert_eq!(restored["ui_tree_transport"]["epoch"], first["ui_tree_transport"]["epoch"]);
        let revision = first["ui_tree_transport"]["revision"].as_str().unwrap().parse::<u64>().unwrap();
        assert_eq!(restored["ui_tree_transport"]["revision"], (revision + 1).to_string());
    }
    #[test]
    fn failed_envelope_preserves_previous_ui_generation_and_clear_disable_reload_are_monotonic() {
        load("texture://transaction");
        assert_eq!(unone_web_set_ui_transport(1), 0);
        let first = output();
        let old = ui(&first);
        let old_pointer = first["ui_tree_transport"]["memory"]["offset"].clone();
        let epoch = epoch();
        let candidate = super::super::ui_tree_transport::prepare(Some(b"{\"changed\":true}"), epoch).unwrap();
        struct Fails;
        impl Serialize for Fails {
            fn serialize<S: serde::Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
                Err(serde::ser::Error::custom("injected envelope failure"))
            }
        }
        let save = super::super::save_transport::prepare(None, true, epoch).unwrap();
        let fields = super::super::world_transport::prepare(std::iter::empty(), epoch).unwrap();
        assert!(envelope("failed", &Fails, Some("digest"), &save, (BTreeMap::new(), &candidate), &fields, (None, None, None)).is_err());
        drop(candidate);
        assert_eq!(ui(&first), old);
        let snapshot = RUNTIME.with(|r| r.borrow().as_ref().unwrap().observe());
        write("transaction", &snapshot, None).unwrap();
        let retry = output();
        assert_eq!(retry["ui_tree_transport"]["memory"]["offset"], old_pointer);
        assert_eq!(retry["ui_tree_transport"]["revision"], first["ui_tree_transport"]["revision"]);
        let revision = first["ui_tree_transport"]["revision"].as_str().unwrap().parse::<u64>().unwrap();
        let mut cleared = snapshot.clone();
        cleared.ui = None;
        CANONICAL.with(|v| v.borrow_mut().reserve(4 * 1024 * 1024));
        write("clear", &cleared, None).unwrap();
        assert!(output().get("ui_tree_transport").is_none());
        CANONICAL.with(|v| assert!(v.borrow().capacity() < 1024 * 1024));
        write("restore", &snapshot, None).unwrap();
        assert_eq!(output()["ui_tree_transport"]["revision"], (revision + 1).to_string());
        assert_eq!(unone_web_set_ui_transport(0), 0);
        assert!(output().get("ui_tree_transport").is_none());
        assert_eq!(unone_web_set_ui_transport(1), 0);
        assert_eq!(output()["ui_tree_transport"]["revision"], (revision + 2).to_string());
        load("texture://transaction");
        assert_eq!(unone_web_set_ui_transport(1), 0);
        let reloaded = output();
        assert_ne!(reloaded["ui_tree_transport"]["epoch"], first["ui_tree_transport"]["epoch"]);
        assert_eq!(reloaded["ui_tree_transport"]["revision"], "1");
    }
    #[test]
    fn escaped_oversized_ui_falls_back_inline_and_releases_duplicate_scratch_after_success() {
        load("texture://oversized");
        assert_eq!(unone_web_set_ui_transport(1), 0);
        assert!(output().get("ui_tree_transport").is_some());
        let mut snapshot = RUNTIME.with(|r| r.borrow().as_ref().unwrap().observe());
        let size = super::super::ui_tree_transport::MAX_ENCODED_BYTES / 6 + 1;
        std::sync::Arc::make_mut(snapshot.ui.as_mut().unwrap()).id = "\u{1}".repeat(size);
        write("oversized", &snapshot, None).unwrap();
        CANONICAL.with(|v| assert_eq!(v.borrow().capacity(), 0));
        let value = output();
        assert!(value.get("ui_tree_transport").is_none());
        assert_eq!(value["world"]["ui"]["id"].as_str().unwrap().len(), size);
        assert_eq!(value["world"]["ui"]["children"][0]["id"], "i");
        assert_eq!(value["world"]["frame"], snapshot.frame);
        // Test-only large output is not a runtime lease after the test ends.
        OUTPUT.with(|v| *v.borrow_mut() = Vec::new());
    }
    #[cfg(feature = "dev-tools")]
    #[test]
    fn developer_reload_commits_new_resources_and_ui_only_after_success() {
        load("texture://reload-before");
        assert_eq!(unone_web_set_ui_transport(1), 0);
        let before = output();
        let owned = ui(&before);
        let success = r#"return {start=function()end,update=function()end,onReload=function(api)
   api.ui.imageBatch.define('art',{bounds={x=0,y=0,width=100,height=100},quads={{asset='texture://reload-after',rect={x=0,y=0,width=100,height=100}}}})
   api.ui.setRoot({kind='screen',id='changed',node='s',children={{kind='image_batch',id='new',rect={x=0,y=0,width=100,height=100},content='art'}}})end}"#;
        assert_eq!(unsafe { super::super::unone_web_reload_script(success.as_ptr(), success.len()) }, 0, "{}", output());
        let changed = output();
        assert_eq!(changed["ui_tree_transport"]["epoch"], before["ui_tree_transport"]["epoch"]);
        assert_ne!(changed["ui_tree_transport"]["revision"], before["ui_tree_transport"]["revision"]);
        assert_eq!(ui(&changed)["id"], "changed");
        assert_eq!(owned["id"], "s");
        assert_eq!(definition(&changed)["quads"][0]["asset"], "texture://reload-after");
        assert_ne!(changed["ui_transport"]["resources"]["art"]["revision"], before["ui_transport"]["resources"]["art"]["revision"]);
        let failure = success.replace("texture://reload-after", "texture://must-rollback").replace("end}", "error('reload rollback')end}");
        assert_eq!(unsafe { super::super::unone_web_reload_script(failure.as_ptr(), failure.len()) }, -1);
        // A failed reload emits diagnostics, but cannot retire the last successful
        // UI/resource memory views. The next observation must reuse both generations.
        assert_eq!(ui(&changed)["id"], "changed");
        assert_eq!(definition(&changed)["quads"][0]["asset"], "texture://reload-after");
        RUNTIME.with(|r| assert_eq!(write_runtime_snapshot(r.borrow().as_ref().unwrap()), 0));
        let retry = output();
        assert_eq!(retry["ui_tree_transport"], changed["ui_tree_transport"]);
        assert_eq!(retry["ui_transport"], changed["ui_transport"]);
        assert_eq!(retry["observation_digest"], changed["observation_digest"]);
    }
}
