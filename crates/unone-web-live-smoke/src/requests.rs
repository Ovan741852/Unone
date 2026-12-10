//! Requests beside the tick: jobs, resource and image-group plans, profile
//! marks, host time, spatial work and developer tools. None advances the world.

use super::*;

/// Structured development-only inspection and Lua tool invocation.
/// # Safety
/// `pointer` must reference `length` readable JSON bytes for this call.
#[cfg(any(feature = "dev-tools", feature = "preview-tools"))]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn unone_web_developer_request(pointer: *const u8, length: usize) -> i32 {
    if pointer.is_null() || length > 65536 {
        write_error("Invalid developer request buffer (maximum 65536 bytes)");
        return -1;
    }
    let bytes = unsafe { std::slice::from_raw_parts(pointer, length) };
    let request = match serde_json::from_slice::<unone_engine::PreviewRequest>(bytes) {
        Ok(request) => request,
        Err(error) => {
            write_error(error.to_string());
            return -1;
        }
    };
    RUNTIME.with(|runtime| {
        let mut runtime = runtime.borrow_mut();
        let Some(runtime) = runtime.as_mut() else {
            write_error("Load a project before using developer tools");
            return -1;
        };
        let start_profile = matches!(&request, unone_engine::PreviewRequest::ProfileStart { .. });
        let stop_profile = matches!(&request, unone_engine::PreviewRequest::ProfileStop {});
        match runtime.preview_request(request) {
            Ok(mut value) => {
                if value.get("window").is_some() {
                    PUBLICATION_PROFILE.with(|p| {
                        let mut p = p.borrow_mut();
                        if start_profile {
                            *p = PublicationProfile::window(value["window"]["id"].as_u64().unwrap_or(0));
                        }
                        if stop_profile || value["window"]["active"] == false {
                            p.active = false;
                        }
                        value["publication"] = p.report();
                    });
                }
                OUTPUT.with(|output| {
                    *output.borrow_mut() = serde_json::to_vec(
                        &serde_json::json!({"ok":true,"value":value,"diagnostics":[],"effects":[]}),
                    )
                    .unwrap()
                });
                0
            }
            Err(error) => {
                write_diagnostic(&error);
                -1
            }
        }
    })
}

/// UJB1 binary jobs. mode=0 routes manager requests; mode=1 executes an isolated job.
/// # Safety
/// pointer must reference length readable bytes for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn unone_web_jobs_binary(pointer: *const u8, length: usize, mode: i32) -> i32 {
    if pointer.is_null() || length>2*1024*1024 || !(0..=1).contains(&mode) {write_error("JOB_BINARY_REQUEST_INVALID");return -1;}
    let bytes=unsafe{std::slice::from_raw_parts(pointer,length)};
    let result=if mode==1 {EngineRuntime::execute_job_binary(bytes)} else {
        RUNTIME.with(|r|r.borrow_mut().as_mut().ok_or_else(||"RUNTIME_NOT_LOADED".to_string())?.jobs_binary_request(bytes))
    };
    match result {
        Ok(bytes)=>{OUTPUT.with(|o|*o.borrow_mut()=bytes);0},
        Err(e)=>{write_error(e);-1}
    }
}

/// Host-only bounded job transport; kind=execute works without a loaded game.
/// # Safety
/// pointer must reference length readable bytes for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn unone_web_jobs_request(pointer: *const u8, length: usize) -> i32 {
    if pointer.is_null() || length > 2*1024*1024 { write_error("JOB_HOST_PAYLOAD_INVALID"); return -1; }
    let result=(|| -> Result<serde_json::Value,String> {
        let mut value: serde_json::Value=serde_json::from_slice(unsafe{std::slice::from_raw_parts(pointer,length)}).map_err(|e|e.to_string())?;
        if value["kind"]=="execute" {
            value.as_object_mut().ok_or("JOB_HOST_PAYLOAD_INVALID")?.remove("kind");
            EngineRuntime::execute_job_host(value)
        } else {
            RUNTIME.with(|r|r.borrow_mut().as_mut().ok_or_else(||"RUNTIME_NOT_LOADED".to_string())?.jobs_host_request(value))
        }
    })();
    match result {
        Ok(value)=>{OUTPUT.with(|o|*o.borrow_mut()=serde_json::to_vec(&value).unwrap());0},
        Err(e)=>{write_error(e);-1}
    }
}

/// Presentation-only resource intent transport. Feedback enters recorded input,
/// never this read-only endpoint or a promise-driven World mutation.
/// # Safety
/// `pointer` must be the current allocation returned by unone_web_alloc.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn unone_web_sprite_resources_request(pointer: *const u8, length: usize) -> i32 {
    #[derive(serde::Deserialize)]
    #[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
    enum Request { Plan { after: Option<u64> } }
    let result = (|| -> Result<serde_json::Value, String> {
        let request = INPUT_BUFFER.with(|input| {
            let input = input.borrow();
            if pointer.is_null() || pointer != input.as_ptr() || length != input.len() || length == 0 || length > 1024 {
                return Err("SPRITE_RESOURCE_REQUEST_INVALID: use current owned allocation, 1..1024 bytes".to_string());
            }
            serde_json::from_slice::<Request>(&input).map_err(|e| format!("SPRITE_RESOURCE_REQUEST_INVALID: {e}"))
        })?;
        RUNTIME.with(|runtime| {
            let runtime = runtime.borrow();
            let runtime = runtime.as_ref().ok_or("RUNTIME_NOT_LOADED")?;
            match request {
                Request::Plan { after } => {
                    if after.is_some_and(|revision| revision > 9_007_199_254_740_991) {
                        return Err("SPRITE_RESOURCE_REQUEST_INVALID: after must be a safe integer".into());
                    }
                    serde_json::to_value(runtime.sprite_resource_plan_since(after)).map_err(|e| e.to_string())
                }
            }
        })
    })();
    match result {
        // Reuse the publication buffer's capacity instead of replacing it per tick.
        Ok(value) => { OUTPUT.with(|output| { let mut output = output.borrow_mut(); output.clear();
            serde_json::to_writer(&mut *output, &value).expect("plain resource plan"); }); 0 },
        Err(error) => { write_error(error); -1 },
    }
}

/// The image groups the game wants held (api.assets.imageGroups), outside World.
/// Read-only: it never ticks, and the host reports group states back as input.
/// # Safety
/// `pointer` must be the current allocation returned by unone_web_alloc.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn unone_web_image_groups_request(pointer: *const u8, length: usize) -> i32 {
    #[derive(serde::Deserialize)]
    #[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
    enum Request { Plan { after: Option<u64> } }
    let result = (|| -> Result<serde_json::Value, String> {
        let request = INPUT_BUFFER.with(|input| {
            let input = input.borrow();
            if pointer.is_null() || pointer != input.as_ptr() || length != input.len() || length == 0 || length > 1024 {
                return Err("IMAGE_GROUP_REQUEST_INVALID: use current owned allocation, 1..1024 bytes".to_string());
            }
            serde_json::from_slice::<Request>(&input).map_err(|e| format!("IMAGE_GROUP_REQUEST_INVALID: {e}"))
        })?;
        RUNTIME.with(|runtime| {
            let runtime = runtime.borrow();
            let runtime = runtime.as_ref().ok_or("RUNTIME_NOT_LOADED")?;
            let Request::Plan { after } = request;
            if after.is_some_and(|revision| revision > 9_007_199_254_740_991) {
                return Err("IMAGE_GROUP_REQUEST_INVALID: after must be a safe integer".into());
            }
            serde_json::to_value(runtime.image_group_plan_since(after)).map_err(|e| e.to_string())
        })
    })();
    match result {
        Ok(value) => { OUTPUT.with(|output| { let mut output = output.borrow_mut(); output.clear();
            serde_json::to_writer(&mut *output, &value).expect("plain image group plan"); }); 0 },
        Err(error) => { write_error(error); -1 },
    }
}

/// Changes only when the game records an `api.profile.mark` (0 before any or
/// without a runtime), so the host polls one integer per tick and reads the
/// marks themselves only when it changed.
#[unsafe(no_mangle)]
pub extern "C" fn unone_web_profile_marks_revision() -> u32 {
    RUNTIME.with(|runtime| runtime.borrow().as_ref()
        .map_or(0, |runtime| u32::try_from(runtime.profile_marks_revision()).unwrap_or(u32::MAX)))
}

/// Bytes the main Luau VM holds, uncollected garbage included; -1 without a
/// runtime. A read never collects or ticks, so the host reads it every tick.
#[unsafe(no_mangle)]
pub extern "C" fn unone_web_luau_heap_bytes() -> f64 {
    RUNTIME.with(|runtime| runtime.borrow().as_ref().map_or(-1.0, |runtime| runtime.luau_heap_bytes() as f64))
}

/// The game's `api.profile.mark` milestones after a sequence, outside World.
/// Read-only: it never ticks and never touches a snapshot or digest.
/// # Safety
/// `pointer` must be the current allocation returned by unone_web_alloc.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn unone_web_profile_marks_request(pointer: *const u8, length: usize) -> i32 {
    #[derive(serde::Deserialize)]
    #[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
    enum Request { Marks { after: u64 } }
    let result = (|| -> Result<serde_json::Value, String> {
        let request = INPUT_BUFFER.with(|input| {
            let input = input.borrow();
            if pointer.is_null() || pointer != input.as_ptr() || length != input.len() || length == 0 || length > 1024 {
                return Err("PROFILE_MARKS_REQUEST_INVALID: use current owned allocation, 1..1024 bytes".to_string());
            }
            serde_json::from_slice::<Request>(&input).map_err(|e| format!("PROFILE_MARKS_REQUEST_INVALID: {e}"))
        })?;
        RUNTIME.with(|runtime| {
            let runtime = runtime.borrow();
            let runtime = runtime.as_ref().ok_or("RUNTIME_NOT_LOADED")?;
            let Request::Marks { after } = request;
            if after > 9_007_199_254_740_991 {
                return Err("PROFILE_MARKS_REQUEST_INVALID: after must be a safe integer".into());
            }
            serde_json::to_value(runtime.profile_marks_since(after)).map_err(|e| e.to_string())
        })
    })();
    match result {
        Ok(value) => { OUTPUT.with(|output| { let mut output = output.borrow_mut(); output.clear();
            serde_json::to_writer(&mut *output, &value).expect("plain profile marks"); }); 0 },
        Err(error) => { write_error(error); -1 },
    }
}

/// Detached host-time report/tape transport. It never samples or advances World.
/// # Safety
/// `pointer` must be the current allocation returned by unone_web_alloc.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn unone_web_host_time_request(pointer: *const u8, length: usize) -> i32 {
    #[derive(serde::Deserialize)]
    #[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
    enum Request { Report, Tape, Complete }
    let result = (|| -> Result<serde_json::Value, String> {
        let request = INPUT_BUFFER.with(|input| {
            let input = input.borrow();
            if pointer.is_null() || pointer != input.as_ptr() || length != input.len() || length == 0 || length > 1024 {
                return Err("HOST_TIME_REQUEST_INVALID: use current owned allocation, 1..1024 bytes".to_string());
            }
            serde_json::from_slice::<Request>(&input).map_err(|e| format!("HOST_TIME_REQUEST_INVALID: {e}"))
        })?;
        RUNTIME.with(|runtime| {
            let runtime = runtime.borrow();
            let runtime = runtime.as_ref().ok_or("RUNTIME_NOT_LOADED")?;
            match request {
                Request::Report => Ok(runtime.host_time_report()),
                Request::Tape => serde_json::to_value(runtime.host_time_tape()).map_err(|e| e.to_string()),
                Request::Complete => { runtime.host_time_replay_complete()?; Ok(serde_json::json!({"complete":true})) },
            }
        })
    })();
    match result {
        Ok(value) => { OUTPUT.with(|o| *o.borrow_mut() = serde_json::to_vec(&value).expect("plain host-time report")); 0 },
        Err(error) => { write_error(error); -1 },
    }
}

/// Official host spatial transport. GPU work is completed between fixed ticks.
/// # Safety
/// `pointer` must be the current allocation returned by unone_web_alloc.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn unone_web_spatial_request(pointer: *const u8, length: usize) -> i32 {
    #[derive(serde::Deserialize)]
    #[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
    enum Request {
        Configure { backend: String },
        Drain,
        Complete { id: u64, result: unone_engine::spatial::SpatialBatchResult,
            #[serde(default)] profile: Option<unone_engine::spatial::SpatialExecutionProfile> },
        Report,
        Profile,
        Diagnostic,
        Fault { message: String },
    }
    let result = (|| -> Result<serde_json::Value, String> {
        let request = INPUT_BUFFER.with(|input| {
            let input = input.borrow();
            if pointer.is_null() || pointer != input.as_ptr() || length != input.len()
                || length == 0 || length > 16 * 1024 * 1024 {
                return Err("SPATIAL_HOST_PAYLOAD_INVALID".to_string());
            }
            serde_json::from_slice::<Request>(&input).map_err(|e| e.to_string())
        })?;
        RUNTIME.with(|runtime| {
            let mut runtime = runtime.borrow_mut();
            let runtime = runtime.as_mut().ok_or("RUNTIME_NOT_LOADED")?;
            match request {
                Request::Configure { backend } => {
                    if backend != "webgpu" { return Err("SPATIAL_BACKEND_INVALID".into()); }
                    runtime.set_spatial_external_backend(backend)?;
                    Ok(runtime.spatial_report())
                },
                Request::Drain => serde_json::to_value(runtime.drain_spatial_tasks()).map_err(|e| e.to_string()),
                Request::Complete { id, result, profile } => {
                    runtime.complete_spatial_task_with_profile(id, result, profile)?;
                    Ok(serde_json::Value::Null)
                },
                Request::Report => Ok(runtime.spatial_report()),
                Request::Profile => Ok(runtime.spatial_profile()),
                Request::Diagnostic => serde_json::to_value(runtime.spatial_diagnostic()).map_err(|e| e.to_string()),
                Request::Fault { message } => {
                    runtime.fail_spatial(message);
                    Ok(serde_json::Value::Null)
                },
            }
        })
    })();
    match result {
        Ok(value) => {
            OUTPUT.with(|output| *output.borrow_mut() = serde_json::to_vec(&value).unwrap());
            0
        },
        Err(error) => { write_error(error); -1 },
    }
}
