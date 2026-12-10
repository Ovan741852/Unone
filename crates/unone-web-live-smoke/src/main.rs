use std::cell::RefCell;
use serde::Serialize;
mod ui_transport;
mod save_transport;
mod ui_tree_transport;
mod world_transport;
mod entity_pose_transport;
mod deferred_data;
mod publication;
mod requests;
mod staging;
use publication::{append_json, observation_digest_enabled, publish_snapshot, write_runtime_observation, write_runtime_snapshot};
#[cfg(any(feature = "dev-tools", feature = "preview-tools"))]
use publication::{PUBLICATION_PROFILE, PublicationProfile};
#[cfg(test)]
use publication::{unone_web_set_instance_transport, unone_web_set_observation_digest, unone_web_set_observation_keys};
#[cfg(test)]
use requests::{unone_web_host_time_request, unone_web_image_groups_request, unone_web_luau_heap_bytes, unone_web_profile_marks_request, unone_web_profile_marks_revision};
#[cfg(all(test, feature = "dev-tools"))]
use requests::unone_web_jobs_binary;
#[cfg(all(test, any(feature = "dev-tools", feature = "preview-tools")))]
use requests::unone_web_developer_request;
#[cfg(test)]
use staging::unone_web_alloc;
#[cfg(all(test, feature = "dev-tools"))]
use staging::{unone_web_bundle_begin, unone_web_bundle_finish, unone_web_bundle_write};
use unone_engine::{
    Diagnostic, EngineRuntime, HostInputState, HostProject, Vec2, WorldSnapshot, parse_input_frame,
};

#[cfg(all(test, feature = "dev-tools"))]
use unone_engine::SceneFile;

thread_local! {
    static RUNTIME: RefCell<Option<EngineRuntime>> = const { RefCell::new(None) };
    static INPUT: RefCell<HostInputState> = RefCell::new(HostInputState::default());
    static OUTPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static INPUT_BUFFER: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    /// Data asset bytes the host staged for the next unone_web_load_project.
    static STAGED_DATA: RefCell<std::collections::BTreeMap<String, Vec<u8>>> = const { RefCell::new(std::collections::BTreeMap::new()) };
    static PROJECT_NAME: RefCell<String> = const { RefCell::new(String::new()) };
    static CANONICAL_HASHER: RefCell<unone_engine::CanonicalHasher> = RefCell::new(unone_engine::CanonicalHasher::default());
    static INSTANCE_MEMORY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    // Pointers remain valid until the next successful world publication.
    static INSTANCE_BUFFERS: RefCell<Vec<std::sync::Arc<[u8]>>> = const { RefCell::new(Vec::new()) };
}

fn create_runtime(project: HostProject, seed: u64) -> Result<EngineRuntime, Box<Diagnostic>> {
    // Every load consumes what was staged, so a failed load never leaks bytes
    // into the next attempt.
    let data = STAGED_DATA.with(|staged| std::mem::take(&mut *staged.borrow_mut()));
    project.into_runtime_with_data(seed, data)
}

fn write_error(message: impl Into<String>) {
    write_diagnostic(&Diagnostic::error(
        "HOST_REQUEST_INVALID",
        "Invalid host request",
        message.into(),
    ));
}

fn write_diagnostic(diagnostic: &Diagnostic) {
    OUTPUT.with(|output| {
        *output.borrow_mut() =
            serde_json::to_vec(&unone_engine::host_error("web_error", diagnostic))
                .unwrap_or_default()
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn unone_web_init() -> i32 {
    0
}

/// Release the current project and host publication leases without advancing it.
#[unsafe(no_mangle)]
pub extern "C" fn unone_web_unload_project() -> i32 {
    RUNTIME.with(|v| *v.borrow_mut()=None);
    INPUT.with(|v| *v.borrow_mut()=HostInputState::default());
    PROJECT_NAME.with(|v| *v.borrow_mut()=String::new());
    OUTPUT.with(|v| *v.borrow_mut()=Vec::new());
    INPUT_BUFFER.with(|v| *v.borrow_mut()=Vec::new());
    INSTANCE_BUFFERS.with(|v| *v.borrow_mut()=Vec::new());
    INSTANCE_MEMORY.with(|v|v.set(false));
    CANONICAL_HASHER.with(|v| *v.borrow_mut()=unone_engine::CanonicalHasher::default());
    ui_transport::unload();
    #[cfg(any(feature="dev-tools",feature="preview-tools"))]
    PUBLICATION_PROFILE.with(|v| *v.borrow_mut()=PublicationProfile::default());
    0
}

#[unsafe(no_mangle)]
/// # Safety
///
/// `pointer` must reference `length` readable bytes for the duration of this
/// call. The bytes must contain a valid UTF-8 JSON host project payload.
pub unsafe extern "C" fn unone_web_load_project(
    pointer: *const u8,
    length: usize,
    seed: u64,
) -> i32 {
    if pointer.is_null() {
        write_error("project payload pointer is null");
        return -1;
    }
    let bytes = unsafe { std::slice::from_raw_parts(pointer, length) };
    let payload = match HostProject::parse(bytes) {
        Ok(payload) => payload,
        Err(error) => {
            write_diagnostic(&error);
            return -1;
        }
    };
    let project_name = payload.config.name.clone();
    match create_runtime(payload, seed) {
        Ok(runtime_value) => {
            if let Err(error)=deferred_data::new_session() {write_error(error);return -1;}
            if let Err(error)=ui_transport::new_runtime() {write_error(error);return -1;}
            CANONICAL_HASHER.with(|h| *h.borrow_mut() = unone_engine::CanonicalHasher::default());
            INSTANCE_MEMORY.with(|mode| mode.set(false));
            #[cfg(any(feature = "dev-tools", feature = "preview-tools"))]
            PUBLICATION_PROFILE.with(|p| *p.borrow_mut() = PublicationProfile::default());
            INPUT.with(|input| *input.borrow_mut() = HostInputState::default());
            let snapshot = runtime_value.observe();
            let save_payload = runtime_value.serialized_save_payload();
            RUNTIME.with(|runtime| *runtime.borrow_mut() = Some(runtime_value));
            PROJECT_NAME.with(|project| *project.borrow_mut() = project_name.clone());
            publish_snapshot(&project_name, &snapshot, save_payload.as_deref())
        }
        Err(diagnostic) => {
            write_diagnostic(&diagnostic);
            -1
        }
    }
}

#[cfg(test)]
mod instance_memory_tests {
    use super::*;
    fn output() -> serde_json::Value {
        OUTPUT.with(|o| serde_json::from_slice(&o.borrow()).unwrap())
    }
    #[test]
    fn memory_transport_preserves_digest_and_owns_pointer_lifetime() {
        let payload = serde_json::to_vec(
            &serde_json::json!({"config":{"name":"binary","entry_script":"main.luau"},"script":r#"
local n=0
local function publish(api)
 local b=buffer.create(40);buffer.writef32(b,0,n);buffer.writef32(b,24,1)
 buffer.writef32(b,28,1);buffer.writef32(b,32,1);buffer.writef32(b,36,1)
 api.instances3d.set('crowd','mesh://unit',b)
end
return {start=publish,update=function(api)n+=1;publish(api)end}
"#}),
        )
        .unwrap();
        assert_eq!(
            unsafe { unone_web_load_project(payload.as_ptr(), payload.len(), 42) },
            0
        );
        let json = output();
        assert!(
            json["world"]["instances3d"]["crowd"]
                .get("data")
                .is_some()
        );
        assert_eq!(unone_web_set_instance_transport(1), 0);
        let binary = output();
        assert_eq!(binary["observation_digest"], json["observation_digest"]);
        assert!(
            binary["world"]["instances3d"]["crowd"]
                .get("data")
                .is_none()
        );
        let old = INSTANCE_BUFFERS.with(|b| {
            let b = b.borrow();
            assert_eq!(b[0].len(), 40);
            assert_eq!(
                binary["world"]["instances3d"]["crowd"]["memory"]["offset"],
                b[0].as_ptr() as usize
            );
            std::sync::Arc::downgrade(&b[0])
        });
        assert_eq!(unone_web_tick(), 0);
        let updated = output();
        assert_ne!(
            binary["world"]["instances3d"]["crowd"]["memory"]["revision"],
            updated["world"]["instances3d"]["crowd"]["memory"]["revision"]
        );
        assert!(old.upgrade().is_none());
        assert_eq!(unone_web_set_instance_transport(0), 0);
        assert_eq!(
            updated["observation_digest"],
            output()["observation_digest"]
        );
        assert!(INSTANCE_BUFFERS.with(|b| b.borrow().is_empty()));
        assert_eq!(unone_web_set_instance_transport(7), -1);
    }
}

/// Inject a host-loaded JSON save payload before the next tick.
///
/// # Safety
///
/// `pointer` must reference `length` readable UTF-8 JSON bytes for the
/// duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn unone_web_set_save_payload(pointer: *const u8, length: usize) -> i32 {
    if pointer.is_null() {
        write_error("save payload pointer is null");
        return -1;
    }
    let bytes = unsafe { std::slice::from_raw_parts(pointer, length) };
    let payload: serde_json::Value = match serde_json::from_slice(bytes) {
        Ok(payload) => payload,
        Err(error) => {
            write_error(format!("save payload is invalid JSON: {error}"));
            return -1;
        }
    };
    RUNTIME.with(|runtime| {
        let mut runtime = runtime.borrow_mut();
        let Some(runtime) = runtime.as_mut() else {
            write_error("web runtime is not initialized");
            return -1;
        };
        runtime.set_save_payload(Some(payload));
        write_runtime_snapshot(runtime)
    })
}

#[unsafe(no_mangle)]
/// # Safety
///
/// `pointer` must reference `length` readable UTF-8 bytes for the duration of
/// this call.
#[cfg(feature = "dev-tools")]
pub unsafe extern "C" fn unone_web_reload_script(pointer: *const u8, length: usize) -> i32 {
    if pointer.is_null() {
        write_error("script payload pointer is null");
        return -1;
    }
    let bytes = unsafe { std::slice::from_raw_parts(pointer, length) };
    let source = match std::str::from_utf8(bytes) {
        Ok(source) => source,
        Err(error) => {
            write_error(format!("script payload is not valid UTF-8: {error}"));
            return -1;
        }
    };
    RUNTIME.with(|runtime| {
        let mut runtime = runtime.borrow_mut();
        let Some(runtime) = runtime.as_mut() else {
            write_error("web runtime is not loaded");
            return -1;
        };
        match runtime.reload_source(source) {
            Ok(()) => write_runtime_snapshot(runtime),
            Err(diagnostic) => {
                write_diagnostic(&diagnostic);
                -1
            }
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn unone_web_set_pointer(x: f64, y: f64, down: i32) {
    if let Err(diagnostic) =
        INPUT.with(|input| input.borrow_mut().set_pointer(Vec2 { x, y }, down != 0))
    {
        write_diagnostic(&diagnostic);
    }
}

/// Set the complete host-normalized input frame for the next tick.
///
/// This is the generic Web host path. The older scalar pointer setters remain
/// available for the focused pointer smoke and are used when no frame payload
/// has been supplied.
#[unsafe(no_mangle)]
/// # Safety
///
/// `pointer` must reference `length` readable UTF-8 JSON bytes for the
/// duration of this call. The payload must be an `InputFrame`.
pub unsafe extern "C" fn unone_web_set_input_frame(pointer: *const u8, length: usize) -> i32 {
    if pointer.is_null() {
        write_error("input frame pointer is null");
        return -1;
    }
    let bytes = unsafe { std::slice::from_raw_parts(pointer, length) };
    let frame = match parse_input_frame(bytes) {
        Ok(frame) => frame,
        Err(error) => {
            write_diagnostic(&error);
            return -1;
        }
    };
    match INPUT.with(|input| input.borrow_mut().try_queue_frame(frame)) {
        Ok(())=>0,Err(error)=>{write_error(&error);-1}
    }
}

/// Tell the engine the shape of the canvas it is drawing into.
///
/// Anchored UI nodes resolve against this, so a phone-shaped viewport keeps the
/// same corners and proportions a 16:9 one has.
#[unsafe(no_mangle)]
pub extern "C" fn unone_web_set_viewport_aspect(aspect: f64) -> i32 {
    RUNTIME.with(|runtime| match runtime.borrow_mut().as_mut() {
        Some(runtime) => match runtime.set_viewport_aspect(aspect) {
            Ok(()) => 0,
            Err(diagnostic) => {
                write_diagnostic(&diagnostic);
                -1
            }
        },
        None => {
            write_error("no project is loaded");
            -1
        }
    })
}

/// Normalized percentages of the visible game stage, in left/top/right/bottom order.
#[unsafe(no_mangle)]
pub extern "C" fn unone_web_set_viewport_safe_area(left:f64,top:f64,right:f64,bottom:f64)->i32 {
    RUNTIME.with(|cell| match cell.borrow_mut().as_mut() {
        Some(runtime)=>match runtime.set_viewport_safe_area(left,top,right,bottom) {
            Ok(())=>0,
            Err(diagnostic)=>{ write_diagnostic(&diagnostic); -1 }
        },
        None=>{ write_error("no project is loaded"); -1 }
    })
}

/// Physical drawing-buffer dimensions; available before the following simulation tick.
#[unsafe(no_mangle)]
pub extern "C" fn unone_web_set_viewport_size(width:u32,height:u32)->i32 {
    RUNTIME.with(|cell|match cell.borrow_mut().as_mut() {
        Some(runtime)=>match runtime.set_viewport_size(width,height) {
            Ok(())=>write_runtime_snapshot(runtime),
            Err(diagnostic)=>{write_diagnostic(&diagnostic);-1}
        },
        None=>{write_error("no project is loaded");-1}
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn unone_web_set_screen_pointer(x: f64, y: f64) -> i32 {
    match INPUT.with(|input| input.borrow_mut().set_screen_pointer(Vec2 { x, y })) {
        Ok(()) => 0,
        Err(diagnostic) => {
            write_diagnostic(&diagnostic);
            -1
        }
    }
}

/// Whether the next tick's output can reach the screen (api.application.presenting).
#[unsafe(no_mangle)]
pub extern "C" fn unone_web_set_presenting(presenting: i32) -> i32 {
    unone_engine::set_host_presenting(presenting != 0);
    0
}

#[unsafe(no_mangle)]
pub extern "C" fn unone_web_tick() -> i32 {
    if unone_web_init() != 0 {
        return -1;
    }
    RUNTIME.with(|runtime| {
        let mut runtime = runtime.borrow_mut();
        let Some(runtime) = runtime.as_mut() else {
            write_error("web runtime is not initialized");
            return -1;
        };
        let frame = INPUT.with(|input| input.borrow_mut().consume_frame());
        match runtime.tick_with_input(&frame) {
            Ok(snapshot) => write_runtime_observation(runtime, &snapshot),
            Err(diagnostic) => {
                #[cfg(any(feature = "dev-tools", feature = "preview-tools"))]
                PUBLICATION_PROFILE.with(|p| p.borrow_mut().active = false);
                write_diagnostic(&diagnostic);
                -1
            }
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn unone_web_observation_ptr() -> *const u8 {
    OUTPUT.with(|output| output.borrow().as_ptr())
}

/// UI-only virtual window request; never ticks the simulation.
/// # Safety
/// pointer must reference length readable JSON bytes during this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn unone_web_ui_request(pointer: *const u8, length: usize) -> i32 {
    if pointer.is_null() || length > 4096 { write_error("UI_REQUEST_INVALID"); return -1; }
    let request = match serde_json::from_slice(unsafe { std::slice::from_raw_parts(pointer, length) }) {
        Ok(value) => value, Err(e) => { write_error(e.to_string()); return -1; }
    };
    RUNTIME.with(|r| match r.borrow_mut().as_mut() {
        Some(runtime) => match runtime.ui_request(request) {
            Ok(()) => write_runtime_snapshot(runtime),
            Err(e) => { write_error(e); -1 }
        },
        None => { write_error("RUNTIME_NOT_LOADED"); -1 }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn unone_web_observation_len() -> usize {
    OUTPUT.with(|output| output.borrow().len())
}

fn main() {}

#[cfg(all(test, feature = "dev-tools"))]
mod tests {
    use super::{
        EngineRuntime, OUTPUT, SceneFile, unone_web_bundle_begin, unone_web_bundle_finish,
        unone_web_bundle_write, unone_web_load_project, unone_web_reload_script,
        unone_web_set_input_frame, unone_web_set_pointer, unone_web_set_save_payload,
        unone_web_set_screen_pointer, unone_web_tick,
    };
    use serde_json::json;
    use unone_engine::InputFrame;

    #[test]
    fn ordered_physical_direct_abi_rejects_overwrite_and_commits_only_the_first_batch(){
        let payload=serde_json::to_vec(&json!({"config":{"name":"physical-abi","entry_script":"main.luau"},
            "script":"return {start=function()end,update=function(api) local b=api.input.getPhysicalBatch(); api.observation.set('epoch',b and b.epoch or -1) end}"})).unwrap();
        assert_eq!(unsafe{unone_web_load_project(payload.as_ptr(),payload.len(),42)},0);
        let batch=|epoch|serde_json::to_vec(&json!({"physical":{"profile":"ordered_physical_v1","epoch":epoch,"after_sequence":0,"through_sequence":1,"events":[{"sequence":1,"received_us":10,"origin":"fixture","route":"control","kind":"reset","scope":"all","reason":"load"}]}})).unwrap();
        let first=batch(2);let second=batch(3);
        assert_eq!(unsafe{unone_web_set_input_frame(first.as_ptr(),first.len())},0);
        assert_eq!(unsafe{unone_web_set_input_frame(second.as_ptr(),second.len())},-1);
        assert!(output()["error"].as_str().unwrap().contains("ALREADY_QUEUED"));
        assert_eq!(unone_web_tick(),0);assert_eq!(output()["world"]["observations"]["epoch"],2);
        assert_eq!(output()["world"]["physical_input_receipt"],json!({"profile":"ordered_physical_v1","epoch":2,"through_sequence":1}));
    }

    #[test]
    fn web_publication_preserves_binary64_through_instance_envelope() {
        // Publication reparses canonical JSON before adding instance transport
        // metadata. That extra parse must not lose a ULP from ordinary geometry
        // or from arbitrary semantic observations.
        let script = r#"return {start=function(api)
local padding=3.1
local width=100-padding-padding
local title=100-(54.12+.08)
api.observation.set('numbers',{width=width,title=title,tiny=1e-220})
api.ui.setRoot({kind='screen',id='precision',node='precision',children={
    {kind='panel',id='computed',rect={x=padding,y=title,width=width,height=.08}},
}})
end,update=function()end}"#;
        let payload = serde_json::to_vec(&json!({
            "config":{"name":"json-precision","entry_script":"main.luau","systems":{"ui":true}},
            "script":script,
        }))
        .unwrap();
        let mut core = unone_engine::HostProject::parse(&payload)
            .unwrap()
            .into_runtime(42)
            .unwrap();
        assert_eq!(
            unsafe { unone_web_load_project(payload.as_ptr(), payload.len(), 42) },
            0
        );
        for frame in 0..=1 {
            if frame != 0 {
                core.tick().unwrap();
                assert_eq!(unone_web_tick(), 0);
            }
            let expected = core.observe();
            let expected_numbers = &expected.observations["numbers"];
            assert_eq!(
                expected_numbers["width"].as_f64().unwrap().to_bits(),
                0x4057_7333_3333_3334
            );
            for mode in [0, 1] {
                assert_eq!(super::unone_web_set_instance_transport(mode), 0);
                let actual: serde_json::Value = OUTPUT
                    .with(|bytes| serde_json::from_slice(&bytes.borrow()).unwrap());
                for name in ["width", "title", "tiny"] {
                    assert_eq!(
                        actual["world"]["observations"]["numbers"][name]
                            .as_f64()
                            .unwrap()
                            .to_bits(),
                        expected_numbers[name].as_f64().unwrap().to_bits(),
                        "frame {frame}, instance mode {mode}, observation {name}"
                    );
                }
                assert_eq!(
                    actual["world"]["ui"]["children"][0]["rect"]["width"]
                        .as_f64()
                        .unwrap()
                        .to_bits(),
                    0x4057_7333_3333_3334
                );
                assert_eq!(
                    actual["observation_digest"],
                    unone_engine::observation_digest(&expected).unwrap()
                );
                assert_eq!(actual["world"], serde_json::to_value(&expected).unwrap());
            }
        }
        assert_eq!(super::unone_web_set_instance_transport(0), 0);
    }

    #[test]
    fn binary_job_abi_preserves_raw_bytes_and_rejects_invalid_framing() {
        for length in [0usize,256,262144] {
            let header=serde_json::to_vec(&json!({"kind":"execute","id":"test","path":"copy.luau","source":"return function(b)return b end"})).unwrap();
            let data:Vec<u8>=(0..length).map(|i|i as u8).collect();
            let mut packet=b"UJB1".to_vec();packet.extend_from_slice(&(header.len() as u32).to_le_bytes());packet.extend_from_slice(&(length as u32).to_le_bytes());packet.extend_from_slice(&header);packet.extend_from_slice(&data);
            assert_eq!(unsafe{super::unone_web_jobs_binary(packet.as_ptr(),packet.len(),1)},0);
            OUTPUT.with(|output|{let bytes=output.borrow();assert_eq!(&bytes[..4],b"UJB1");let n=u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;assert_eq!(&bytes[12+n..],data);});
            packet[3]=b'2';assert_eq!(unsafe{super::unone_web_jobs_binary(packet.as_ptr(),packet.len(),1)},-1);
            assert_eq!(unsafe{super::unone_web_jobs_binary(packet.as_ptr(),packet.len(),2)},-1);
        }
    }
    #[test]
    fn web_normalized_3d_replay_matches_core_every_frame() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../unone-engine/tests/fixtures/host-parity.json"
        ))
        .unwrap();
        let payload = serde_json::to_vec(&fixture["project"]).unwrap();
        let mut core = unone_engine::HostProject::parse(&payload)
            .unwrap()
            .into_runtime(42)
            .unwrap();
        assert_eq!(
            unsafe { unone_web_load_project(payload.as_ptr(), payload.len(), 42) },
            0
        );
        let output = || {
            OUTPUT
                .with(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes.borrow()).unwrap())
        };
        assert_eq!(
            output()["world"],
            serde_json::to_value(core.observe()).unwrap()
        );
        for frame in fixture["frames"].as_array().unwrap() {
            let bytes = serde_json::to_vec(frame).unwrap();
            assert_eq!(
                unsafe { unone_web_set_input_frame(bytes.as_ptr(), bytes.len()) },
                0
            );
            assert_eq!(unone_web_tick(), 0);
            let expected = core
                .tick_with_input(&unone_engine::parse_input_frame(&bytes).unwrap())
                .unwrap();
            assert_eq!(output()["world"], serde_json::to_value(&expected).unwrap());
            assert_eq!(
                output()["observation_digest"],
                unone_engine::observation_digest(&expected).unwrap()
            );
        }
    }
    const PROJECT_SCRIPT: &str = r#"--!strict
type Vec2 = { x: number, y: number }
type EntityApi = { getPosition: (id: string) -> Vec2, setPosition: (id: string, position: Vec2) -> () }
type ObservationValue = nil | boolean | number | string | {[string]: ObservationValue} | {ObservationValue}
type ObservationApi = { set: (key: string, value: ObservationValue) -> () }
type InputApi = { getPointerPosition: () -> Vec2, getScreenPointerPosition: () -> Vec2, isPointerDown: () -> boolean }
type EngineApi = { entity: EntityApi, input: InputApi, observation: ObservationApi }
local Game = {}
function Game.start(_api: EngineApi) end
function Game.update(api: EngineApi, _dt: number)
    if api.input.isPointerDown() then
        api.entity.setPosition("web_probe", api.input.getPointerPosition())
    end
    api.observation.set("screen_pointer", api.input.getScreenPointerPosition() :: any)
end
return Game
"#;

    const RELOAD_SCRIPT: &str = r#"--!strict
type Vec2 = { x: number, y: number }
type EntityApi = { getPosition: (id: string) -> Vec2, setPosition: (id: string, position: Vec2) -> () }
type InputApi = { getPointerPosition: () -> Vec2, isPointerDown: () -> boolean }
type EngineApi = { entity: EntityApi, input: InputApi }
local Game = {}
function Game.start(_api: EngineApi) end
function Game.update(api: EngineApi, dt: number)
    local position = api.entity.getPosition("web_probe")
    position.x += dt
    api.entity.setPosition("web_probe", position)
end
return Game
"#;

    const SAVE_SCRIPT: &str = r#"
local Game = {}
function Game.start(_api) end
function Game.update(api, _dt)
    local payload = api.save.get()
    if payload ~= nil then
        api.observation.set("loaded_node", payload.node)
    end
end
return Game
"#;

    const INPUT_FRAME_SCRIPT: &str = r#"
local Game = {}
function Game.start(_api) end
function Game.update(api, _dt)
    api.observation.set("shoot_down", api.input.isDown("Shoot"))
end
return Game
"#;

    fn project_payload() -> Vec<u8> {
        serde_json::to_vec(&json!({
            "config": {"name": "NativeAbiTest"},
            "script": PROJECT_SCRIPT,
            "scene": {"entities": [{
                "id": "web_probe",
                "transform": {"x": 0.0, "y": 0.0}
            }]}
        }))
        .unwrap()
    }

    fn save_project_payload() -> Vec<u8> {
        serde_json::to_vec(&json!({
            "config": {"name": "WebSaveAbiTest"},
            "script": SAVE_SCRIPT,
        }))
        .unwrap()
    }

    fn output() -> serde_json::Value {
        OUTPUT.with(|output| serde_json::from_slice(output.borrow().as_slice()).unwrap())
    }

    fn observation_digest(value: &serde_json::Value) -> String {
        let digest = value["observation_digest"]
            .as_str()
            .expect("snapshot envelope should expose observation_digest");
        let hex = digest
            .strip_prefix("sha256:")
            .expect("observation_digest should use the sha256: prefix");
        assert_eq!(hex.len(), 64, "observation digest should be 32-byte hex");
        assert!(
            hex.chars()
                .all(|character| character.is_ascii_digit() || ('a'..='f').contains(&character)),
            "observation digest should use lowercase hex"
        );
        digest.to_string()
    }

    fn cli_runtime() -> EngineRuntime {
        let scene = serde_json::from_value::<SceneFile>(json!({
            "entities": [{
                "id": "web_probe",
                "transform": {"x": 0.0, "y": 0.0}
            }]
        }))
        .unwrap();
        EngineRuntime::load_source_with_seed(
            "NativeAbiTest",
            "main.luau",
            PROJECT_SCRIPT,
            Some(scene),
            42,
        )
        .unwrap()
    }

    #[test]
    fn c_abi_scene_fragment_uses_shared_diagnostic_context() {
        let payload = serde_json::to_vec(&json!({
            "config": {"name": "WebInvalidScene"},
            "script": PROJECT_SCRIPT,
            "scene": {"entities": [], "typo": true}
        }))
        .unwrap();

        assert_eq!(
            unsafe { unone_web_load_project(payload.as_ptr(), payload.len(), 42) },
            -1
        );
        let value = output();
        let diagnostic = &value["diagnostic"];
        assert_eq!(diagnostic["code"], json!("SCENE_INVALID"));
        assert_eq!(
            diagnostic["facts"]["source_kind"],
            json!("host_payload_scene")
        );
        assert_eq!(
            diagnostic["facts"]["location_scope"],
            json!("scene_fragment")
        );
        assert_eq!(diagnostic["facts"]["pointer_base"], json!("/scene"));
        assert!(diagnostic["facts"]["line"].is_number());
        assert!(diagnostic["facts"]["column"].is_number());
        assert!(diagnostic["source"].is_null());
    }

    #[test]
    fn c_abi_rejects_negative_scene_fixture_matrix() {
        let fixtures = [
            (
                "root-typo",
                r#"{"entities":[],"typo":true}"#,
                "SCENE_INVALID",
                None,
            ),
            (
                "deep-vector-typo",
                r#"{"entities":[{"id":"player","transform":{"x":0,"y":0,"z":0}}]}"#,
                "SCENE_INVALID",
                None,
            ),
            (
                "blank-id",
                r#"{"entities":[{"id":"  \t"}]}"#,
                "SCENE_ENTITY_ID_INVALID",
                Some("/entities/0/id"),
            ),
            (
                "duplicate-id",
                r#"{"entities":[{"id":"player"},{"id":"player"}]}"#,
                "SCENE_ENTITY_ID_DUPLICATE",
                Some("/entities/1/id"),
            ),
            (
                "invalid-geometry",
                r#"{"entities":[{"id":"player","sprite":{"asset":"asset://player","size":{"x":0,"y":1}}}]}"#,
                "SCENE_SPRITE_INVALID",
                None,
            ),
        ];

        for (name, scene, code, json_pointer) in fixtures {
            let valid_payload = project_payload();
            assert_eq!(
                unsafe { unone_web_load_project(valid_payload.as_ptr(), valid_payload.len(), 42) },
                0,
                "valid fixture setup"
            );
            let before_entities = output()["world"]["entities"].clone();
            unone_web_set_pointer(0.0, 0.0, 0);
            let scene: serde_json::Value = serde_json::from_str(scene).unwrap();
            let payload = serde_json::to_vec(&json!({
                "config": {"name": format!("WebInvalidScene-{name}")},
                "script": PROJECT_SCRIPT,
                "scene": scene,
            }))
            .unwrap();
            assert_eq!(
                unsafe { unone_web_load_project(payload.as_ptr(), payload.len(), 42) },
                -1,
                "fixture {name}"
            );
            let diagnostic = &output()["diagnostic"];
            assert_eq!(diagnostic["code"], json!(code), "fixture {name}");
            assert_eq!(
                diagnostic["facts"]["source_kind"],
                json!("host_payload_scene"),
                "fixture {name}"
            );
            assert_eq!(
                diagnostic["facts"]["location_scope"],
                json!("scene_fragment"),
                "fixture {name}"
            );
            assert_eq!(diagnostic["facts"]["pointer_base"], json!("/scene"));
            assert!(diagnostic["source"].is_null(), "fixture {name}");
            if code == "SCENE_INVALID" {
                assert!(diagnostic["facts"]["line"].is_number(), "fixture {name}");
                assert!(diagnostic["facts"]["column"].is_number(), "fixture {name}");
            } else {
                assert!(diagnostic["facts"]["line"].is_null(), "fixture {name}");
                assert!(diagnostic["facts"]["column"].is_null(), "fixture {name}");
            }
            match json_pointer {
                Some(pointer) => assert_eq!(diagnostic["facts"]["json_pointer"], json!(pointer)),
                None => assert!(diagnostic["facts"]["json_pointer"].is_null()),
            }
            assert_eq!(unone_web_tick(), 0, "fixture {name}");
            let after_failed_load = output();
            assert_eq!(
                after_failed_load["world"]["entities"], before_entities,
                "failed scene load replaced the web runtime: {name}"
            );
        }
    }

    #[test]
    fn c_abi_load_tick_and_reload_preserve_runtime_contract() {
        let bundle = b"bundle-content";
        let bundle_spec = serde_json::to_vec(&json!({
            "id": "test-bundle",
            "version": "1",
            "source": "memory",
            "sha256": "17cc744c34dd53bc69277fd7b622b0e1c99d9157e0714d1afffc8264893b2ea3",
            "size_bytes": bundle.len(),
            "dependencies": []
        }))
        .unwrap();
        assert_eq!(
            unsafe { unone_web_bundle_begin(bundle_spec.as_ptr(), bundle_spec.len()) },
            0
        );
        assert_eq!(unsafe { unone_web_bundle_write(bundle.as_ptr(), 6) }, 0);
        assert_eq!(
            unsafe { unone_web_bundle_write(bundle[6..].as_ptr(), bundle.len() - 6) },
            0
        );
        assert_eq!(unone_web_bundle_finish(), 0);
        assert_eq!(output()["status"], json!("verified"));

        let payload = project_payload();
        let loaded = unsafe { unone_web_load_project(payload.as_ptr(), payload.len(), 42) };
        assert_eq!(loaded, 0);
        let loaded_snapshot = output();
        assert_eq!(loaded_snapshot["world"]["frame"], json!(0));
        assert_eq!(loaded_snapshot["world"]["observations"], json!({}));
        let load_digest = observation_digest(&loaded_snapshot);

        unone_web_set_pointer(3.0, 4.0, 1);
        assert_eq!(unone_web_set_screen_pointer(20.0, 15.0), 0);
        assert_eq!(unone_web_tick(), 0);
        let tick_snapshot = output();
        assert_eq!(tick_snapshot["world"]["frame"], json!(1));
        assert_eq!(
            tick_snapshot["world"]["observations"]["screen_pointer"],
            json!({"x": 20, "y": 15})
        );
        let tick_digest = observation_digest(&tick_snapshot);
        assert_ne!(
            tick_digest, load_digest,
            "changed state should change digest"
        );

        // The CLI `run --input-sequence` report is produced by this same
        // public engine runtime; compare its report instead of calculating an
        // expected hash here.
        let cli_frame = serde_json::from_value::<InputFrame>(json!({
            "actions": {},
            "pointer": {
                "position": {"x": 3.0, "y": 4.0},
                "down": true,
                "screen_position": {"x": 20.0, "y": 15.0}
            }
        }))
        .unwrap();
        let cli_report = cli_runtime()
            .run_with_input_sequence(1, 42, &[cli_frame])
            .value
            .unwrap();
        assert_eq!(cli_report.world.frame, 1);
        assert_eq!(tick_digest, cli_report.observation_digest);

        let position = tick_snapshot["world"]["entities"]["web_probe"]["transform"].clone();
        assert_eq!(position, json!({"x": 3.0, "y": 4.0}));

        let reloaded =
            unsafe { unone_web_reload_script(RELOAD_SCRIPT.as_ptr(), RELOAD_SCRIPT.len()) };
        assert_eq!(reloaded, 0);
        let reloaded_snapshot = output();
        assert_eq!(reloaded_snapshot["world"]["frame"], json!(1));
        assert_eq!(
            reloaded_snapshot["world"]["observations"],
            tick_snapshot["world"]["observations"]
        );
        assert_eq!(observation_digest(&reloaded_snapshot), tick_digest);

        unone_web_set_pointer(3.0, 4.0, 0);
        assert_eq!(unone_web_tick(), 0);
        let post_reload_snapshot = output();
        assert_eq!(post_reload_snapshot["project"], json!("NativeAbiTest"));
        assert_eq!(post_reload_snapshot["world"]["frame"], json!(2));
        assert_ne!(
            observation_digest(&post_reload_snapshot),
            tick_digest,
            "post-reload state change should change digest"
        );
        assert!(
            post_reload_snapshot["world"]["entities"]["web_probe"]["transform"]["x"]
                .as_f64()
                .unwrap()
                > 3.0
        );
    }

    #[test]
    fn c_abi_reload_failure_preserves_semantic_diagnostic_and_previous_runtime() {
        let payload = project_payload();
        assert_eq!(
            unsafe { unone_web_load_project(payload.as_ptr(), payload.len(), 42) },
            0
        );
        let invalid_source = b"return {";
        assert_eq!(
            unsafe { unone_web_reload_script(invalid_source.as_ptr(), invalid_source.len()) },
            -1
        );
        let failure = output();
        assert_eq!(failure["ok"], json!(false));
        assert_eq!(failure["kind"], json!("web_error"));
        assert!(failure.get("observation_digest").is_none());
        assert!(failure["diagnostic"]["code"].as_str().is_some());
        assert!(failure["diagnostic"]["explanation"].as_str().is_some());

        unone_web_set_pointer(7.0, 8.0, 1);
        assert_eq!(unone_web_tick(), 0);
        let recovered = output();
        assert_eq!(recovered["world"]["frame"], json!(1));
        observation_digest(&recovered);
        assert_eq!(
            recovered["world"]["entities"]["web_probe"]["transform"],
            json!({"x": 7.0, "y": 8.0})
        );
    }

    /// The official player's load payload carries error_policy. Released
    /// players keep the previous screen and keep ticking; strict ones fail.
    #[test]
    fn c_abi_error_policy_keeps_the_previous_screen_or_fails_strictly() {
        const GROWING: &str = r#"
local function screen(count)
    local children={}
    for i=1,count do children[i]={kind='panel',id='panel-'..i,rect={x=0,y=0,width=10,height=10}} end
    return {kind='screen',id='screen',node='screen',budget={max_nodes=3},children=children}
end
return {start=function(api) api.ui.setRoot(screen(2)) end,update=function(api)
    api.observation.set('published',api.ui.setRoot(screen(api.input.isDown('Grow') and 4 or 2)))
    if api.input.isDown('Boom') then error('boom') end
end}"#;
        let load = |policy: Option<serde_json::Value>| {
            let mut payload = json!({"config":{"name":"web-error-policy","entry_script":"main.luau"},"script":GROWING});
            if let Some(policy) = policy { payload["error_policy"] = policy; }
            let payload = serde_json::to_vec(&payload).unwrap();
            assert_eq!(unsafe { unone_web_load_project(payload.as_ptr(), payload.len(), 42) }, 0);
        };
        let tick_with = |actions: serde_json::Value| {
            let frame = serde_json::to_vec(&json!({"actions": actions})).unwrap();
            assert_eq!(unsafe { unone_web_set_input_frame(frame.as_ptr(), frame.len()) }, 0);
            unone_web_tick()
        };
        let panels = |world: &serde_json::Value| world["ui"]["children"].as_array().unwrap().len();

        load(Some(json!({"ui_capacity":"keep_previous","script_errors":"continue","max_consecutive_script_errors":2})));
        assert_eq!(tick_with(json!({"Grow": true})), 0);
        let world = output()["world"].clone();
        assert_eq!((world["frame"].clone(), panels(&world)), (json!(1), 2));
        assert_eq!(world["observations"]["published"], json!(false));
        assert_eq!(world["recovered_errors"]["ui_rejections"], json!(1));
        assert_eq!(world["recovered_errors"]["last_ui_rejection"]["node"], json!("panel-4"));
        assert_eq!(tick_with(json!({"Boom": true})), 0, "one failing update is skipped");
        let world = output()["world"].clone();
        assert_eq!(world["frame"], json!(2));
        assert_eq!(world["recovered_errors"]["script_errors"], json!(1));
        assert_eq!(tick_with(json!({"Boom": true})), -1, "the second in a row reaches the limit");
        let failure = output();
        assert_eq!((failure["kind"].clone(), failure["diagnostic"]["code"].clone()), (json!("web_error"), json!("SCRIPT_ERROR_LIMIT")));

        load(None);
        assert_eq!(tick_with(json!({})), 0);
        assert!(output()["world"].get("recovered_errors").is_none(), "strict snapshots are unchanged");
        assert_eq!(tick_with(json!({"Grow": true})), -1);
        let failure = output();
        assert_eq!(failure["diagnostic"]["code"], json!("LUAU_RUNTIME_ERROR"));
        assert!(failure["diagnostic"]["explanation"].as_str().unwrap().contains("UI_NODE_LIMIT"));
    }

    #[test]
    fn c_abi_save_payload_reaches_luau_and_snapshot() {
        let payload = save_project_payload();
        assert_eq!(
            unsafe { unone_web_load_project(payload.as_ptr(), payload.len(), 42) },
            0
        );
        let save = serde_json::to_vec(&json!({"version": 1, "node": "brave"})).unwrap();
        assert_eq!(
            unsafe { unone_web_set_save_payload(save.as_ptr(), save.len()) },
            0
        );
        assert_eq!(unone_web_tick(), 0);
        let value = output();
        assert_eq!(value["project"], json!("WebSaveAbiTest"));
        assert_eq!(
            value["world"]["observations"]["loaded_node"],
            json!("brave")
        );
        assert_eq!(
            value["save_payload"],
            json!({"version": 1, "node": "brave"})
        );
    }

    #[test]
    fn c_abi_complete_input_frame_replaces_scalar_pointer_for_one_tick() {
        let payload = serde_json::to_vec(&json!({
            "config": {"name": "WebInputFrameTest"},
            "script": INPUT_FRAME_SCRIPT,
        }))
        .unwrap();
        assert_eq!(
            unsafe { unone_web_load_project(payload.as_ptr(), payload.len(), 42) },
            0
        );
        let frame = serde_json::to_vec(&json!({
            "actions": {"Shoot": true},
            "pointer": {"position": {"x": 1, "y": 2}, "down": false}
        }))
        .unwrap();
        assert_eq!(
            unsafe { unone_web_set_input_frame(frame.as_ptr(), frame.len()) },
            0
        );
        assert_eq!(unone_web_tick(), 0);
        assert_eq!(output()["world"]["observations"]["shoot_down"], json!(true));

        assert_eq!(unone_web_tick(), 0);
        assert_eq!(
            output()["world"]["observations"]["shoot_down"],
            json!(false)
        );
    }
}

#[cfg(all(test, any(feature="dev-tools",feature="preview-tools")))]
#[test]
fn actual_publication_phase_windows_cover_all_paths_preserve_digest_and_freeze(){
    fn output()->serde_json::Value{OUTPUT.with(|v|serde_json::from_slice(&v.borrow()).unwrap())}
    fn request(text:&str)->serde_json::Value{
        assert_eq!(unsafe{unone_web_developer_request(text.as_ptr(),text.len())},0,"{}",output());output()["value"].clone()
    }
    for (retained,instances,path) in [(false,false,"direct"),(false,true,"instances"),(true,false,"retained"),(true,true,"retained-instances")]{
        let mut start=String::new();
        if retained{start.push_str("api.ui.imageBatch.define('art',{bounds={x=0,y=0,width=1,height=1},quads={{asset='texture://x',rect={x=0,y=0,width=1,height=1}}}})");}
        if instances{start.push_str("local b=buffer.create(40);buffer.writef32(b,24,1);buffer.writef32(b,28,1);buffer.writef32(b,32,1);buffer.writef32(b,36,1);api.instances3d.set('crowd','mesh://x',b)");}
        let script=format!("return {{start=function(api){start} end,update=function(api) api.observation.set('advanced',true) end}}");
        let bytes=serde_json::to_vec(&serde_json::json!({"config":{"name":"publication phase","entry_script":"main.luau"},"script":script})).unwrap();
        assert_eq!(unsafe{unone_web_load_project(bytes.as_ptr(),bytes.len(),42)},0,"{}",output());
        // The official retained wire publishes every world through one writer;
        // complete JSON keeps the direct and instance writers.
        assert_eq!(ui_transport::unone_web_set_ui_transport(i32::from(retained)),0);assert_eq!(unone_web_set_instance_transport(1),0);
        request(r#"{"method":"profile_start","sampling":false}"#);
        for _ in 0..3{assert_eq!(unone_web_tick(),0);RUNTIME.with(|v|assert_eq!(output()["observation_digest"],unone_engine::observation_digest(&v.borrow().as_ref().unwrap().observe()).unwrap()));}
        let report=request(r#"{"method":"profile"}"#);
        let publication=&report["publication"];
        assert_eq!(publication["publications"],3);assert_eq!(publication["frames"][0]["frame"],1);assert_eq!(publication["frames"][2]["frame"],3);
        assert!(publication["frames"].as_array().unwrap().iter().all(|s|s["path"]==path&&s["phases_ms"].as_array().unwrap().iter().all(|n|n.as_f64().unwrap()>=0.)));
        assert!(publication["hash_work"]["input_bytes"].as_u64().unwrap()>0);
        let stopped=request(r#"{"method":"profile_stop"}"#)["publication"].clone();assert_eq!(stopped["active"],false);
        assert_eq!(unone_web_tick(),0);assert_eq!(request(r#"{"method":"profile"}"#)["publication"],stopped);
        unone_web_unload_project();
    }
}

#[cfg(test)]
#[test]
fn image_group_abi_returns_the_held_groups_only_when_they_change() {
    let script=r#"return {start=function(api) api.assets.imageGroups.preload('town') end,update=function(api)
        if api.input.isDown('Enter') then api.assets.imagePreloads.setOwner('scene', {town='load', portrait='preload'}) end
        api.observation.set('state',api.assets.imageGroups.status('town').state)
        api.observation.set('portrait',api.assets.imagePreloads.status('portrait').state)
    end}"#;
    let payload=serde_json::to_vec(&serde_json::json!({"config":{"name":"groups","entry_script":"main.luau"},"script":script,"image_groups":["town"],
        "image_group_host":true,"image_streams":["portrait"],"asset_catalog":[{"id":"portrait","kind":"texture2d"}]})).unwrap();
    assert_eq!(unsafe { unone_web_load_project(payload.as_ptr(),payload.len(),42) },0);
    let plan=|after:serde_json::Value|{
        let request=serde_json::to_vec(&serde_json::json!({"kind":"plan","after":after})).unwrap();
        let pointer=unone_web_alloc(request.len());
        unsafe { std::ptr::copy_nonoverlapping(request.as_ptr(),pointer,request.len()); }
        assert_eq!(unsafe { unone_web_image_groups_request(pointer,request.len()) },0);
        OUTPUT.with(|o|serde_json::from_slice::<serde_json::Value>(&o.borrow()).unwrap())
    };
    assert_eq!(plan(serde_json::Value::Null),serde_json::json!({"revision":1,"groups":{"town":"preload"}}));
    assert_eq!(plan(serde_json::json!(1)),serde_json::json!({"revision":1}));
    let frame=serde_json::to_vec(&serde_json::json!({"actions":{"Enter":true},"presentation_resources":{"image_groups":[
        {"name":"town","state":"loading","total":2,"ready":1,"bytes":64},{"name":"portrait","state":"ready","total":1,"ready":1,"bytes":4}
    ]}})).unwrap();
    assert_eq!(unsafe { unone_web_set_input_frame(frame.as_ptr(),frame.len()) },0);
    assert_eq!(unone_web_tick(),0);
    let world=OUTPUT.with(|o|serde_json::from_slice::<serde_json::Value>(&o.borrow()).unwrap())["world"].clone();
    assert_eq!(world["observations"]["state"],"loading");
    assert_eq!(world["observations"]["portrait"],"ready");
    assert!(world.get("image_groups").is_none(),"requests never enter the World snapshot");
    assert_eq!(plan(serde_json::json!(1)),serde_json::json!({"revision":2,"groups":{"town":"load","portrait":"preload"}}));
    let request=br#"{"kind":"plan","after":null}"#;
    assert_eq!(unsafe { unone_web_image_groups_request(request.as_ptr(),request.len()) },-1,"only the owned allocation is read");
    assert_eq!(RUNTIME.with(|r|r.borrow().as_ref().unwrap().current_frame()),1);
    unone_web_unload_project();
}

#[cfg(test)]
#[test]
fn profile_mark_abi_reports_frames_beside_the_world_without_changing_it() {
    assert_eq!(unone_web_profile_marks_revision(),0,"no runtime, no marks");
    let script="return {start=function(api) api.profile.mark('boot') end,update=function(api) if api.input.isDown('Enter') then api.profile.mark('city.interactive') end api.observation.set('n',1) end}";
    let payload=serde_json::to_vec(&serde_json::json!({"config":{"name":"marks","entry_script":"main.luau"},"script":script})).unwrap();
    assert_eq!(unsafe { unone_web_load_project(payload.as_ptr(),payload.len(),42) },0);
    let marks=|after:u64|{
        let request=serde_json::to_vec(&serde_json::json!({"kind":"marks","after":after})).unwrap();
        let pointer=unone_web_alloc(request.len());
        unsafe { std::ptr::copy_nonoverlapping(request.as_ptr(),pointer,request.len()); }
        assert_eq!(unsafe { unone_web_profile_marks_request(pointer,request.len()) },0);
        OUTPUT.with(|o|serde_json::from_slice::<serde_json::Value>(&o.borrow()).unwrap())
    };
    assert_eq!(unone_web_profile_marks_revision(),1);
    assert_eq!(marks(0),serde_json::json!({"revision":1,"marks":[{"name":"boot","frame":0,"sequence":1}],"dropped":0}));
    assert_eq!(unone_web_tick(),0);
    let quiet=OUTPUT.with(|o|serde_json::from_slice::<serde_json::Value>(&o.borrow()).unwrap());
    assert_eq!(unone_web_profile_marks_revision(),1,"a frame without a mark leaves the revision");
    let frame=serde_json::to_vec(&serde_json::json!({"actions":{"Enter":true}})).unwrap();
    assert_eq!(unsafe { unone_web_set_input_frame(frame.as_ptr(),frame.len()) },0);
    assert_eq!(unone_web_tick(),0);
    let marked=OUTPUT.with(|o|serde_json::from_slice::<serde_json::Value>(&o.borrow()).unwrap());
    assert!(marked.get("profile_marks").is_none()&&marked["world"].get("marks").is_none(),"marks never enter the publication");
    assert_eq!(marked["world"]["observations"],quiet["world"]["observations"]);
    assert_eq!(unone_web_profile_marks_revision(),2);
    assert_eq!(marks(1),serde_json::json!({"revision":2,"marks":[{"name":"city.interactive","frame":2,"sequence":2}],"dropped":0}));
    assert_eq!(marks(2)["marks"],serde_json::json!([]));
    let request=br#"{"kind":"marks","after":0}"#;
    assert_eq!(unsafe { unone_web_profile_marks_request(request.as_ptr(),request.len()) },-1,"only the owned allocation is read");
    unone_web_unload_project();
}

#[cfg(test)]
#[test]
fn luau_heap_abi_reads_the_vm_without_collecting_or_ticking() {
    assert_eq!(unone_web_luau_heap_bytes(),-1.0,"no runtime, no heap");
    let script="local kept={} return {start=function()end,update=function(api) if api.input.isDown('Enter') then for i=1,20000 do kept[i]={i} end end api.observation.set('n',#kept) end}";
    let payload=serde_json::to_vec(&serde_json::json!({"config":{"name":"heap","entry_script":"main.luau"},"script":script})).unwrap();
    assert_eq!(unsafe { unone_web_load_project(payload.as_ptr(),payload.len(),42) },0);
    let loaded=unone_web_luau_heap_bytes();
    assert!(loaded>0.0);
    assert_eq!(unone_web_luau_heap_bytes(),loaded,"a read changes nothing");
    assert_eq!(RUNTIME.with(|r|r.borrow().as_ref().unwrap().current_frame()),0,"a read never ticks");
    let frame=serde_json::to_vec(&serde_json::json!({"actions":{"Enter":true}})).unwrap();
    assert_eq!(unsafe { unone_web_set_input_frame(frame.as_ptr(),frame.len()) },0);
    assert_eq!(unone_web_tick(),0);
    assert!(unone_web_luau_heap_bytes()>loaded+20000.0*16.0,"tables the game keeps show up");
    unone_web_unload_project();
    assert_eq!(unone_web_luau_heap_bytes(),-1.0);
}

#[cfg(test)]
#[test]
fn host_time_abi_is_readonly_owned_bounded_and_never_ticks() {
    let payload=serde_json::to_vec(&serde_json::json!({"config":{"name":"clock","host_time":{"mode":"record"}},
        "script":"return {start=function(api) api.hostTime.sample('start') end,update=function()end}"})).unwrap();
    assert_eq!(unsafe { unone_web_load_project(payload.as_ptr(),payload.len(),42) },0);
    let request=br#"{"kind":"report"}"#;
    let pointer=unone_web_alloc(request.len());
    unsafe { std::ptr::copy_nonoverlapping(request.as_ptr(),pointer,request.len()); }
    assert_eq!(unsafe { unone_web_host_time_request(pointer,request.len()) },0);
    let report:serde_json::Value=OUTPUT.with(|o|serde_json::from_slice(&o.borrow()).unwrap());
    assert_eq!(report["physical_source_calls"],1);
    assert_eq!(report["committed_transactions"],1);
    assert_eq!(unsafe { unone_web_host_time_request(request.as_ptr(),request.len()) },-1);
    assert_eq!(RUNTIME.with(|r|r.borrow().as_ref().unwrap().current_frame()),0);
    assert_eq!(unsafe { unone_web_host_time_request(pointer,request.len()) },0);
    assert_eq!(OUTPUT.with(|o|serde_json::from_slice::<serde_json::Value>(&o.borrow()).unwrap()),report);
}

#[cfg(test)]
mod observation_digest_switch_tests {
    use super::*;
    fn output() -> serde_json::Value { OUTPUT.with(|o| serde_json::from_slice(&o.borrow()).unwrap()) }
    fn current_digest() -> serde_json::Value {
        RUNTIME.with(|r| unone_engine::observation_digest(&r.borrow().as_ref().unwrap().observe()).unwrap()).into()
    }
    #[test]
    fn a_host_can_publish_without_the_digest_on_every_wire_and_get_the_exact_digest_back() {
        // Even frames carry an instance batch (its bytes ride the wire), odd frames do not (direct publication).
        let payload = serde_json::to_vec(&serde_json::json!({"config":{"name":"digest","entry_script":"main.luau"},"script":r#"
local n=0
local function publish(api)
 api.observation.set('n',n)
 if n%2==0 then
  local b=buffer.create(40);buffer.writef32(b,0,n);buffer.writef32(b,24,1)
  buffer.writef32(b,28,1);buffer.writef32(b,32,1);buffer.writef32(b,36,1)
  api.instances3d.set('crowd','mesh://unit',b)
 else api.instances3d.remove('crowd') end
end
return {start=publish,update=function(api)n+=1;publish(api)end}
"#})).unwrap();
        assert_eq!(unsafe { unone_web_load_project(payload.as_ptr(), payload.len(), 42) }, 0);
        assert_eq!(output()["observation_digest"], current_digest(), "digests are on by default");
        for ui in [0, 1] {
            assert_eq!(ui_transport::unone_web_set_ui_transport(ui), 0);
            for round in 0..2 {
                // Shift by one frame so each setting meets both publication paths.
                if round == 1 { assert_eq!(unone_web_tick(), 0); }
                assert_eq!(unone_web_set_observation_digest(0), 0);
                assert_eq!(unone_web_tick(), 0);
                let off = output();
                assert!(off.get("observation_digest").is_none(), "ui transport {ui}: no digest while it is off");
                assert_eq!(unone_web_set_observation_digest(1), 0);
                assert_eq!(unone_web_tick(), 0);
                let on = output();
                assert_eq!(on["observation_digest"], current_digest(), "ui transport {ui}: the exact digest once it is back on");
                assert_eq!(on["world"]["frame"].as_u64(), off["world"]["frame"].as_u64().map(|f| f + 1), "the world still advances and publishes");
            }
        }
        assert_eq!(ui_transport::unone_web_set_ui_transport(0), 0);
    }
}
