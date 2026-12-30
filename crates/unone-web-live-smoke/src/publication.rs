//! Publishing a world: the observation envelope, its digest, instance
//! transport, and the publication phase profile.

use super::*;

#[cfg(any(feature = "dev-tools", feature = "preview-tools"))]
#[derive(Default)]
pub(crate) struct PublicationProfile {
    active: bool,
    id: u64,
    count: u64,
    input_bytes: u64,
    reused_bytes: u64,
    hashed_bytes: u64,
    cache_hits: u64,
    cache_storage_bytes: usize,
    totals: [f64; 4],
    samples: std::collections::VecDeque<PublicationSample>,
}

#[cfg(any(feature = "dev-tools", feature = "preview-tools"))]
#[derive(Serialize)]
struct PublicationSample {
    frame: u64,
    path: &'static str,
    phases_ms: [f64; 4],
}

#[cfg(any(feature = "dev-tools", feature = "preview-tools"))]
impl PublicationProfile {
    /// A fresh window that records from now on.
    pub(crate) fn window(id: u64) -> Self {
        Self { active: true, id, ..Default::default() }
    }
    /// Keep what was recorded, and record no more.
    pub(crate) fn stop(&mut self) {
        self.active = false;
    }
    pub(crate) fn is_recording(&self) -> bool {
        self.active
    }
    pub(crate) fn record(&mut self, sample: [f64; 4], work: unone_engine::CanonicalHashWork, frame: u64, path: &'static str) {
        if !self.active {
            return;
        }
        self.count += 1;
        self.cache_storage_bytes = work.cache_storage_bytes;
        self.input_bytes += work.input_bytes as u64;
        self.reused_bytes += work.reused_bytes as u64;
        self.hashed_bytes += work.hashed_bytes as u64;
        if work.reused_bytes > 0 {
            self.cache_hits += 1;
        }
        for (total, value) in self.totals.iter_mut().zip(sample) {
            *total += value;
        }
        if self.samples.len() == 1024 {
            self.samples.pop_front();
        }
        self.samples.push_back(PublicationSample { frame, path, phases_ms: sample });
    }
    pub(crate) fn report(&self) -> serde_json::Value {
        let mut phases = serde_json::Map::new();
        for (i, name) in ["canonical_encode_ms", "canonical_hash_ms", "presentation_ms", "envelope_ms"].iter().enumerate() {
            let mut values: Vec<f64> = self.samples.iter().map(|v| v.phases_ms[i]).collect();
            values.sort_by(f64::total_cmp);
            phases.insert(
                name.to_string(),
                serde_json::json!({"total_ms": self.totals[i],
                "mean_ms": if self.count == 0 { 0. } else { self.totals[i] / self.count as f64 },
                "p50_ms": if values.is_empty() { None } else { Some(values[values.len().div_ceil(2)-1]) },
                "p95_ms": if values.is_empty() { None } else { Some(values[(values.len()*95).div_ceil(100)-1]) },
                "p99_ms": if values.is_empty() { None } else { Some(values[(values.len()*99).div_ceil(100)-1]) }}),
            );
        }
        serde_json::json!({"id":self.id,"active":self.active,"publications":self.count,"retained":self.samples.len(),"limit":1024,"phases":phases,"frames":self.samples,"phase_order":["canonical_encode_ms","canonical_hash_ms","presentation_ms","envelope_ms"],"frame_join":"Completed world frame; successful publications only, multiple host publications can share a simulation frame.","hash_work":{"input_bytes":self.input_bytes,"reused_bytes":self.reused_bytes,"hashed_bytes":self.hashed_bytes,"cache_hit_publications":self.cache_hits,"max_retained_prefix_bytes":unone_engine::CanonicalHasher::MAX_PREFIX_BYTES,"last_cache_storage_bytes":self.cache_storage_bytes},
            "note":"Disjoint successful world-publication CPU spans. Excludes simulation and initial world capture; includes extra timing/collection overhead. Totals span the window; p95 uses retained samples. Not GPU or browser decode time."})
    }
}

#[cfg(any(feature = "dev-tools", feature = "preview-tools"))]
thread_local! { pub(crate) static PUBLICATION_PROFILE: RefCell<PublicationProfile> = RefCell::new(PublicationProfile::default()); }

#[derive(Serialize)]
struct ProjectObservation<'a> {
    compiled_systems: &'static [String],
    project: &'a str,
    world: &'a serde_json::value::RawValue,
    #[serde(skip_serializing_if = "Option::is_none")]
    observation_digest: Option<&'a str>,
    #[serde(flatten)]
    save: &'a save_transport::Prepared<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    instance_transport: Option<&'static str>,
}

fn write_snapshot(project: &str, snapshot: &WorldSnapshot, save_payload: Option<&serde_json::value::RawValue>) -> Result<(), String> {
    let save = save_transport::prepare(save_payload, ui_transport::enabled(), ui_transport::epoch())?;
    write_snapshot_prepared(project, snapshot, &save)?;
    save.commit();
    Ok(())
}

fn write_snapshot_prepared(project: &str, snapshot: &WorldSnapshot, save: &save_transport::Prepared<'_>) -> Result<(), String> {
    if ui_transport::enabled() {
        return ui_transport::write(project, snapshot, save);
    }
    // Instance batches, meshes and data textures carry their bytes only on the wire.
    if !byte_transport::has_byte_transport(snapshot) {
        return write_direct_snapshot(project, snapshot, save);
    }
    write_instance_snapshot(project, snapshot, save)
}

/// Whether a publication profile window is open.
#[cfg(any(feature = "dev-tools", feature = "preview-tools"))]
pub(crate) fn measuring() -> bool {
    PUBLICATION_PROFILE.with(|p| p.borrow().is_recording())
}

/// Builds without the profile never measure.
#[cfg(not(any(feature = "dev-tools", feature = "preview-tools")))]
pub(crate) fn measuring() -> bool {
    false
}

/// Adds one publication's phases to the open profile window. Every
/// publication path, the retained UI one in ui_transport.rs included,
/// records here.
#[cfg(any(feature = "dev-tools", feature = "preview-tools"))]
pub(crate) fn record(phases: [f64; 4], work: unone_engine::CanonicalHashWork, frame: u64, path: &'static str) {
    PUBLICATION_PROFILE.with(|p| p.borrow_mut().record(phases, work, frame, path));
}

#[cfg(not(any(feature = "dev-tools", feature = "preview-tools")))]
pub(crate) fn record(_phases: [f64; 4], _work: unone_engine::CanonicalHashWork, _frame: u64, _path: &'static str) {}

/// Milliseconds since `started`; 0 when not measuring.
pub(crate) fn elapsed_ms(started: Option<std::time::Instant>) -> f64 {
    started.map_or(0., |s| s.elapsed().as_secs_f64() * 1000.)
}

/// The digest of canonical world bytes, when publications carry one.
fn hash_world(bytes: &[u8]) -> (Option<String>, unone_engine::CanonicalHashWork) {
    if observation_digest_enabled() {
        let (digest, work) = CANONICAL_HASHER.with(|h| h.borrow_mut().hash(bytes));
        (Some(digest), work)
    } else {
        (None, unone_engine::CanonicalHashWork::default())
    }
}

/// The instance path. The digest covers the canonical world bytes; the
/// published world carries each instance batch's transport, encoded directly
/// in one pass.
fn write_instance_snapshot(project: &str, snapshot: &WorldSnapshot, save: &save_transport::Prepared<'_>) -> Result<(), String> {
    let measuring = measuring();
    let encode_started = measuring.then(std::time::Instant::now);
    let world = serde_json::value::to_raw_value(snapshot).map_err(|e| e.to_string())?;
    let encode_ms = elapsed_ms(encode_started);
    let hash_started = measuring.then(std::time::Instant::now);
    let (observation_digest, hash_work) = hash_world(world.get().as_bytes());
    let hash_ms = elapsed_ms(hash_started);
    let presentation_started = measuring.then(std::time::Instant::now);
    let sight = sight_transport::Prepared::prepare(snapshot);
    let world = serde_json::value::to_raw_value(&world_presentation::InstanceWorld(snapshot, &sight)).map_err(|e| e.to_string())?;
    let retained = byte_transport::instance_leases(snapshot, &sight);
    let presentation_ms = elapsed_ms(presentation_started);
    let envelope_started = measuring.then(std::time::Instant::now);
    let observation = ProjectObservation {
        compiled_systems: unone_engine::compiled_systems(),
        project,
        world: &world,
        observation_digest: observation_digest.as_deref(),
        save,
        instance_transport: INSTANCE_MEMORY.with(|m| m.get().then_some("wasm-memory-v1")),
    };
    OUTPUT.with(|output| {
        let mut bytes = output.borrow_mut();
        bytes.clear();
        serde_json::to_writer(&mut *bytes, &observation).map_err(|error| format!("snapshot serialization failed: {error}"))
    })?;
    INSTANCE_BUFFERS.with(|buffers| *buffers.borrow_mut() = retained);
    sight.commit();
    if envelope_started.is_some() {
        let phases = [encode_ms, hash_ms, presentation_ms, elapsed_ms(envelope_started)];
        record(phases, hash_work, snapshot.frame, "instances");
    }
    Ok(())
}

pub(crate) fn append_json<T: Serialize + ?Sized>(bytes: &mut Vec<u8>, value: &T) -> Result<(), String> {
    serde_json::to_writer(bytes, value).map_err(|error| format!("snapshot serialization failed: {error}"))
}

// With no presentation-only instance rewrite, serialize the canonical world
// directly into its final envelope. Hash exactly that byte range before
// appending the remaining fields; no temporary RawValue/world-sized copy.
// Only constant JSON punctuation is authored here: every value uses serde.
fn write_direct_snapshot(project: &str, snapshot: &WorldSnapshot, save: &save_transport::Prepared<'_>) -> Result<(), String> {
    let measuring = measuring();
    let (phases, work) = OUTPUT.with(|output| {
        let mut bytes = output.borrow_mut();
        bytes.clear();
        let prefix_started = measuring.then(std::time::Instant::now);
        bytes.extend_from_slice(b"{\"compiled_systems\":");
        append_json(&mut bytes, unone_engine::compiled_systems())?;
        bytes.extend_from_slice(b",\"project\":");
        append_json(&mut bytes, project)?;
        bytes.extend_from_slice(b",\"world\":");
        let prefix_ms = elapsed_ms(prefix_started);
        let encode_started = measuring.then(std::time::Instant::now);
        let start = bytes.len();
        append_json(&mut bytes, snapshot)?;
        let end = bytes.len();
        let encode_ms = elapsed_ms(encode_started);
        let hash_started = measuring.then(std::time::Instant::now);
        let (digest, work) = hash_world(&bytes[start..end]);
        let hash_ms = elapsed_ms(hash_started);
        let suffix_started = measuring.then(std::time::Instant::now);
        if let Some(digest) = &digest {
            bytes.extend_from_slice(b",\"observation_digest\":");
            append_json(&mut bytes, digest)?;
        }
        save.append_fields(&mut bytes)?;
        if INSTANCE_MEMORY.with(|mode| mode.get()) {
            bytes.extend_from_slice(b",\"instance_transport\":");
            append_json(&mut bytes, "wasm-memory-v1")?;
        }
        bytes.push(b'}');
        let envelope_ms = prefix_ms + elapsed_ms(suffix_started);
        Ok::<_, String>(([encode_ms, hash_ms, 0., envelope_ms], work))
    })?;
    // Revoke the previous presentation's instance leases only after complete
    // publication, including when the last instance batch was removed.
    INSTANCE_BUFFERS.with(|buffers| buffers.borrow_mut().clear());
    if measuring {
        record(phases, work, snapshot.frame, "direct");
    }
    Ok(())
}

#[cfg(test)]
mod direct_publication_tests {
    use super::*;
    #[derive(Serialize)]
    struct PreviousEnvelope<'a> {
        compiled_systems: &'static [String],
        project: &'a str,
        world: &'a serde_json::value::RawValue,
        observation_digest: &'a str,
        save_payload: Option<serde_json::Value>,
        #[serde(skip_serializing_if = "Option::is_none")]
        instance_transport: Option<&'static str>,
    }
    #[test]
    fn direct_world_and_cached_save_match_the_previous_envelope_bytes_in_both_transports() {
        let mut runtime = EngineRuntime::load_source(
            "wire",
            "main.luau",
            r#"return {start=function(api)
            api.observation.set('values',{wide=2147483648,small=1e-220,fraction=100-3.1-3.1,
                escaped='繁中\\\"\n',array=api.observation.array()})
            end,update=function()end}"#,
            None,
        )
        .unwrap();
        let mut snapshot = runtime.tick().unwrap();
        snapshot.physical_input_receipt =
            Some(unone_engine::PhysicalReceipt { profile: "ordered_physical_v1", epoch: 2, through_sequence: 1 });
        let project = "project \"繁中\"\n\\";
        for save in [
            None,
            Some(serde_json::Value::Null),
            Some(serde_json::json!({"large":"x".repeat(112*1024),"escaped":"\n\"繁中\\","array":[],"fraction":1e-220})),
        ] {
            runtime.set_save_payload(save.clone());
            for memory in [false, true] {
                INSTANCE_MEMORY.with(|mode| mode.set(memory));
                let (world, digest) = unone_engine::encode_observation(&snapshot).unwrap();
                let expected = serde_json::to_vec(&PreviousEnvelope {
                    compiled_systems: unone_engine::compiled_systems(),
                    project,
                    world: &world,
                    observation_digest: &digest,
                    save_payload: save.clone(),
                    instance_transport: memory.then_some("wasm-memory-v1"),
                })
                .unwrap();
                let cached = runtime.serialized_save_payload();
                let prepared = save_transport::prepare(cached.as_deref(), false, 1).unwrap();
                let typed = serde_json::to_vec(&ProjectObservation {
                    compiled_systems: unone_engine::compiled_systems(),
                    project,
                    world: &world,
                    observation_digest: Some(&digest),
                    save: &prepared,
                    instance_transport: memory.then_some("wasm-memory-v1"),
                })
                .unwrap();
                assert_eq!(expected, typed, "cached raw values and the typed envelope preserve the previous wire contract");
                write_snapshot(project, &snapshot, cached.as_deref()).unwrap();
                OUTPUT.with(|out| assert_eq!(*out.borrow(), expected));
                assert_eq!(runtime.save_payload(), save);
            }
        }
        INSTANCE_MEMORY.with(|mode| mode.set(false));
    }

    #[test]
    fn removing_the_last_instance_publishes_directly_and_retires_its_previous_memory_lease() {
        let payload = serde_json::to_vec(&serde_json::json!({"config":{"name":"last-instance","entry_script":"main.luau"},
            "script":r#"return {start=function(api)
                local b=buffer.create(40);buffer.writef32(b,24,1)
                buffer.writef32(b,28,1);buffer.writef32(b,32,1);buffer.writef32(b,36,1)
                api.instances3d.set('crowd','mesh://unit',b)
                end,update=function(api)api.instances3d.remove('crowd')end}"#}))
        .unwrap();
        assert_eq!(unsafe { unone_web_load_project(payload.as_ptr(), payload.len(), 42) }, 0);
        assert_eq!(unone_web_set_instance_transport(1), 0);
        let lease = INSTANCE_BUFFERS.with(|buffers| std::sync::Arc::downgrade(&buffers.borrow()[0]));
        assert!(lease.upgrade().is_some());
        assert_eq!(unone_web_tick(), 0);
        assert!(INSTANCE_BUFFERS.with(|buffers| buffers.borrow().is_empty()));
        assert!(lease.upgrade().is_none());
        let result: serde_json::Value = OUTPUT.with(|bytes| serde_json::from_slice(&bytes.borrow()).unwrap());
        assert!(result["world"].get("instances3d").is_none());
        assert_eq!(result["instance_transport"], "wasm-memory-v1");
        RUNTIME.with(|runtime| {
            assert_eq!(
                result["observation_digest"],
                unone_engine::observation_digest(&runtime.borrow().as_ref().unwrap().observe()).unwrap()
            )
        });
    }
}

/// Opt in to presentation-only instance pointers. Canonical digest stays unchanged.
#[unsafe(no_mangle)]
pub extern "C" fn unone_web_set_instance_transport(mode: i32) -> i32 {
    if mode != 0 && mode != 1 {
        write_error("INSTANCE_TRANSPORT_INVALID: use 0 (JSON) or 1 (wasm-memory-v1)");
        return -1;
    }
    RUNTIME.with(|runtime| {
        let runtime = runtime.borrow();
        let Some(runtime) = runtime.as_ref() else {
            write_error("runtime is not initialized");
            return -1;
        };
        INSTANCE_MEMORY.with(|m| m.set(mode == 1));
        write_runtime_snapshot(runtime)
    })
}

pub(crate) fn publish_snapshot(project: &str, snapshot: &WorldSnapshot, save_payload: Option<&serde_json::value::RawValue>) -> i32 {
    match write_snapshot(project, snapshot, save_payload) {
        Ok(()) => {
            if !ui_transport::enabled() {
                ui_transport::retire();
            }
            0
        }
        Err(error) => {
            write_error(error);
            -1
        }
    }
}

pub(crate) fn write_runtime_observation(runtime: &EngineRuntime, snapshot: &WorldSnapshot) -> i32 {
    let save_payload = runtime.serialized_save_payload();
    sight_transport::set_aspect(runtime.viewport_aspect());
    PROJECT_NAME.with(|project| publish_snapshot(project.borrow().as_str(), snapshot, save_payload.as_deref()))
}

pub(crate) fn write_runtime_snapshot(runtime: &EngineRuntime) -> i32 {
    let snapshot = runtime.observe();
    write_runtime_observation(runtime, &snapshot)
}

thread_local! {
    // Whether publications carry observation_digest (unone_web_set_observation_digest); on unless the host turns it off.
    static OBSERVATION_DIGEST: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

pub(crate) fn observation_digest_enabled() -> bool {
    OBSERVATION_DIGEST.with(std::cell::Cell::get)
}

/// Whether publications carry `observation_digest`, the SHA-256 of the complete canonical world: on by default, 0
/// turns it off and anything else back on, from the next publication. Hashing every publication costs about as much as
/// encoding the world; a host that only presents (the official player) turns it off. Replay, parity and export checks
/// compare digests and leave it on.
#[unsafe(no_mangle)]
pub extern "C" fn unone_web_set_observation_digest(enabled: i32) -> i32 {
    let enabled = enabled != 0;
    OBSERVATION_DIGEST.with(|digest| digest.set(enabled));
    // A digest covers the complete world, so it restores every observation.
    if enabled {
        unone_engine::set_host_observation_keys(None);
    }
    // Without digests the hash prefix cache only holds memory.
    if !enabled {
        CANONICAL_HASHER.with(|h| *h.borrow_mut() = unone_engine::CanonicalHasher::default());
    }
    0
}

/// Which observation keys the page reads: a JSON array of distinct non-empty keys (at
/// most 256), or `null` for every key, the default. From the next publication only those
/// keys are carried, and `api.observation.wanted()` tells the game it may skip building
/// the rest. Digests compare the complete world, so keys need digests off.
///
/// # Safety
/// `pointer` must reference `length` readable JSON bytes for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn unone_web_set_observation_keys(pointer: *const u8, length: usize) -> i32 {
    if pointer.is_null() || length > 65536 {
        write_error("OBSERVATION_KEYS_INVALID: a JSON array of keys or null, at most 65536 bytes");
        return -1;
    }
    let bytes = unsafe { std::slice::from_raw_parts(pointer, length) };
    let keys = match serde_json::from_slice::<Option<Vec<String>>>(bytes) {
        Ok(keys) => keys,
        Err(error) => {
            write_error(format!("OBSERVATION_KEYS_INVALID: {error}"));
            return -1;
        }
    };
    let keys = match keys {
        None => None,
        Some(list) => {
            let count = list.len();
            let set: std::collections::BTreeSet<String> = list.into_iter().collect();
            if count > 256 || set.len() != count || set.iter().any(|key| key.trim().is_empty()) {
                write_error("OBSERVATION_KEYS_INVALID: at most 256 distinct non-empty keys");
                return -1;
            }
            if observation_digest_enabled() {
                write_error("OBSERVATION_KEYS_REQUIRE_DIGEST_OFF: digests compare every observation");
                return -1;
            }
            Some(set)
        }
    };
    unone_engine::set_host_observation_keys(keys);
    0
}

#[cfg(all(test, any(feature = "dev-tools", feature = "preview-tools")))]
#[test]
fn publication_profile_is_bounded_and_frozen_outside_window() {
    let mut p = PublicationProfile { active: true, id: 7, ..Default::default() };
    for frame in 0..1100 {
        p.record([1., 2., 3., 4.], unone_engine::CanonicalHashWork::default(), frame, "retained");
    }
    assert_eq!(p.report()["publications"], 1100);
    assert_eq!(p.report()["retained"], 1024);
    assert_eq!(p.report()["phases"]["canonical_hash_ms"]["mean_ms"], 2.);
    assert_eq!(p.report()["phases"]["canonical_hash_ms"]["p50_ms"], 2.);
    assert_eq!(p.report()["phases"]["canonical_hash_ms"]["p99_ms"], 2.);
    assert_eq!(p.report()["frames"][0]["frame"], 76);
    assert_eq!(p.report()["frames"][1023]["path"], "retained");
    p.stop();
    let stopped = p.report();
    p.record([99.; 4], unone_engine::CanonicalHashWork::default(), 1100, "direct");
    assert_eq!(p.report(), stopped);
}
