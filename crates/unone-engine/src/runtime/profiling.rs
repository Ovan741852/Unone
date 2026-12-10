//! Development-only, bounded VM-safe-point sampling. Never exposes time to Lua.
use super::*;
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct Profile {
    pub id: u64,
    pub active: bool,
    pub first_frame: u64,
    pub last_frame: u64,
    pub sampling: bool,
    pub sampling_suspended: bool,
    pub samples: u64,
    pub dropped: u64,
    pub truncated: u64,
    pub functions: BTreeMap<String, FunctionSamples>,
    pub stacks: BTreeMap<Vec<String>, u64>,
    last_sample: Option<Instant>,
    hooks: u64,
    vm_frames: std::collections::VecDeque<super::vm_metrics::Frame>,
    vm_total: super::vm_metrics::Frame,
    vm_ticks: u64,
    #[cfg(feature = "phase-profile")]
    pub(super) phases: super::phase_profile::Profile,
}
#[derive(Default, Serialize)]
pub(super) struct FunctionSamples {
    source: String,
    line: Option<usize>,
    name: String,
    self_samples: u64,
    inclusive_samples: u64,
}
impl Profile {
    #[cfg(not(feature = "phase-profile"))]
    pub fn record_vm(&mut self, frame: super::vm_metrics::Frame) {
        self.vm_ticks += 1;
        self.vm_total.allocation_growth_bytes = self
            .vm_total
            .allocation_growth_bytes
            .saturating_add(frame.allocation_growth_bytes);
        self.vm_total.allocation_growth_events = self
            .vm_total
            .allocation_growth_events
            .saturating_add(frame.allocation_growth_events);
        self.vm_total.incremental_gc_steps += frame.incremental_gc_steps;
        self.vm_total.incremental_gc_ms += frame.incremental_gc_ms;
        self.vm_total.incremental_gc_max_step_ms = self
            .vm_total
            .incremental_gc_max_step_ms
            .max(frame.incremental_gc_max_step_ms);
        if self.vm_frames.len() == 1024 {
            self.vm_frames.pop_front();
        }
        self.vm_frames.push_back(frame);
    }
    pub fn report(&self) -> serde_json::Value {
        let mut report=serde_json::json!({"id":self.id,"active":self.active,"first_frame":self.first_frame,"last_frame":self.last_frame,
            "sampling":self.sampling,"samples":self.samples,"dropped_samples":self.dropped,"truncated_stacks":self.truncated,
            "vm":{"schema_version":2,"scope":"Luau update call, including engine callbacks; manual tools and load/start are excluded",
                "allocation_method":"Luau onallocate: sum(max(new_size-old_size,0)) on successful requests; excludes frees, allocator overhead and Rust/JS allocations",
                "gc_method":"Luau paired incremental-step interrupts; includes automatic assists, excludes full collections; timing includes instrumentation overhead",
                "capabilities":{"allocation_growth":true,"incremental_gc_wall_time":true,"full_gc_wall_time":false,"js_gc":false,"rust_allocations":false},
                "availability":{"allocation_growth":"measured","incremental_gc_wall_time":"measured","full_gc_wall_time":"unsupported","js_gc":"not-applicable","rust_allocations":"not-collected"},
                "tick_count":self.vm_ticks,"retained_limit":1024,"frames":self.vm_frames,
                "allocation_growth_bytes":self.vm_total.allocation_growth_bytes,"allocation_growth_events":self.vm_total.allocation_growth_events,
                "incremental_gc_steps":self.vm_total.incremental_gc_steps,"incremental_gc_ms":self.vm_total.incremental_gc_ms,
                "incremental_gc_max_step_ms":self.vm_total.incremental_gc_max_step_ms,
                "full_gc_ms":null,"js_gc_ms":null,"rust_allocation_bytes":null,
                "unavailable_values_are_null":true,
                "measurement_overhead":"includes VM allocation and interrupt instrumentation; compare with sampling disabled",
                "boundary_metrics":{"api_calls":{"status":"not-collected","scope":"Rust binding wrapper calls, not gameplay function calls"},"table_conversion":{"status":"not-collected","scope":"Luau/Rust value conversion object and byte counts"},"rust_allocations":{"status":"not-collected","scope":"Rust allocator traffic outside Luau onallocate"}}},
            "functions":self.functions,"stacks":self.stacks.iter().map(|(stack,count)|serde_json::json!({"leaf_first":stack,"samples":count})).collect::<Vec<_>>(),
            "limits":{"functions":1024,"stacks":4096,"depth":32,"minimum_interval_ms":1},
            "semantics":"VM-safe-point sample counts, not exact function milliseconds or call counts. Native calls and GC are not asynchronously sampled. Short functions, inlining and safe-point placement can bias attribution; compare with sampling disabled."});
        #[cfg(feature = "phase-profile")]
        {
            report["core_phases"]=self.phases.report();
            for key in ["allocation_growth_bytes","allocation_growth_events","incremental_gc_steps","incremental_gc_ms","incremental_gc_max_step_ms","tick_count"] {
                report["vm"][key]=serde_json::Value::Null;
            }
            report["vm"]["capabilities"]["allocation_growth"]=false.into();
            report["vm"]["capabilities"]["incremental_gc_wall_time"]=false.into();
            report["vm"]["availability"]["allocation_growth"]="not-collected".into();
            report["vm"]["availability"]["incremental_gc_wall_time"]="not-collected".into();
            report["vm"]["not_collected_reason"]="phase-profile deliberately installs no function, allocation or GC callbacks".into();
            report["vm"]["measurement_overhead"]="VM probes disabled in phase-profile; coarse Core spans are reported separately".into();
            report["semantics"]="Phase-only diagnostic with production bytecode optimization 2. Function sampling and VM allocation/GC probes are unavailable; coarse Core phase times include collection overhead.".into();
        }
        #[cfg(not(feature = "phase-profile"))]
        { report["core_phases"]=serde_json::Value::Null; }
        report
    }
}
pub(super) fn state(lua: &Lua) -> Rc<RefCell<Profile>> {
    if let Some(p) = lua.app_data_ref::<Rc<RefCell<Profile>>>() {
        return Rc::clone(&p);
    }
    let p = Rc::new(RefCell::new(Profile::default()));
    lua.set_app_data(Rc::clone(&p));
    p
}
pub(super) fn start(lua: &Lua, frame: u64, sampling: bool) {
    lua.remove_interrupt();
    let shared = state(lua);
    let id = shared.borrow().id + 1;
    *shared.borrow_mut() = Profile {
        id,
        active: true,
        first_frame: frame,
        last_frame: frame,
        sampling,
        ..Profile::default()
    };
    if !sampling {
        return;
    }
    lua.set_interrupt(move |lua| {
        sample(lua, &mut shared.borrow_mut());
        Ok(mlua::VmState::Continue)
    });
}

/// One VM safe point: every 64th checks the clock, and at most one a
/// millisecond records the stack.
fn sample(lua: &Lua, p: &mut Profile) {
    if p.sampling_suspended {
        return;
    }
    p.hooks += 1;
    // Clock checks themselves have a cost, especially through WASM.
    if !p.hooks.is_multiple_of(64) {
        return;
    }
    let now = Instant::now();
    if p.last_sample
        .is_some_and(|last| now.duration_since(last) < Duration::from_millis(1))
    {
        return;
    }
    p.last_sample = Some(now);
    let Some(stack) = sampled_stack(lua, p) else {
        return;
    };
    if stack.is_empty() {
        return;
    }
    if !p.stacks.contains_key(&stack) && p.stacks.len() >= 4096 {
        p.dropped += 1;
        return;
    }
    p.samples += 1;
    p.functions.get_mut(&stack[0]).unwrap().self_samples += 1;
    for key in stack.iter().collect::<std::collections::BTreeSet<_>>() {
        p.functions.get_mut(key).unwrap().inclusive_samples += 1;
    }
    *p.stacks.entry(stack).or_default() += 1;
}

/// The running stack, leaf first and at most 32 deep, with every function on
/// it registered. None (and a dropped sample) when a new function would pass
/// the function limit.
fn sampled_stack(lua: &Lua, p: &mut Profile) -> Option<Vec<String>> {
    let mut stack = Vec::new();
    for level in 0..32 {
        let Some((source, line, name)) = lua.inspect_stack(level, |d| {
            let s = d.source();
            (
                s.source
                    .as_deref()
                    .unwrap_or("[native]")
                    .chars()
                    .take(256)
                    .collect::<String>(),
                s.line_defined,
                d.names()
                    .name
                    .as_deref()
                    .unwrap_or("<anonymous>")
                    .chars()
                    .take(128)
                    .collect::<String>(),
            )
        }) else {
            break;
        };
        let key = format!("{source}:{}:{name}", line.unwrap_or(0));
        if !p.functions.contains_key(&key) && p.functions.len() >= 1024 {
            p.dropped += 1;
            return None;
        }
        p.functions.entry(key.clone()).or_insert(FunctionSamples {
            source,
            line,
            name,
            ..FunctionSamples::default()
        });
        stack.push(key);
    }
    if stack.len() == 32 {
        p.truncated += 1;
    }
    Some(stack)
}

#[cfg(all(test, not(feature = "phase-profile")))]
mod tests {
    use super::*;
    fn runtime() -> EngineRuntime {
        EngineRuntime::load_source(
            "profile",
            "cost.luau",
            r#"
local function hot() local sum=0;for i=1,300000 do sum+=math.sqrt(i) end;return sum end
return {start=function()end,update=function(api) api.observation.set('sum',hot()) end}
"#,
            None,
        )
        .unwrap()
    }
    #[test]
    fn sampling_finds_function_preserves_digest_and_freezes_window() {
        let mut baseline = runtime();
        let mut sampled = runtime();
        let before = sampled.observe();
        sampled
            .preview_request(PreviewRequest::ProfileStart { sampling: true })
            .unwrap();
        assert_eq!(
            observation_digest(&before).unwrap(),
            observation_digest(&sampled.observe()).unwrap()
        );
        assert!(
            sampled
                .preview_request(PreviewRequest::ProfileStart { sampling: true })
                .is_err()
        );
        for _ in 0..3 {
            baseline.tick().unwrap();
            sampled.tick().unwrap();
        }
        assert_eq!(
            observation_digest(&baseline.observe()).unwrap(),
            observation_digest(&sampled.observe()).unwrap()
        );
        let report = sampled
            .preview_request(PreviewRequest::ProfileStop {})
            .unwrap();
        assert_eq!(report["performance"]["frames"], 3);
        assert_eq!(report["window"]["first_frame"], 0);
        assert_eq!(report["window"]["last_frame"], 3);
        assert_eq!(report["window"]["vm"]["tick_count"], 3);
        assert_eq!(report["window"]["vm"]["frames"][2]["frame"], 3);
        assert!(report["window"]["samples"].as_u64().unwrap() > 0);
        let functions=report["window"]["functions"].as_object().unwrap();
        if cfg!(feature="sampling-profile") {
            // Opt2 may inline this small local function. Its source/caller is
            // attributable; a separate escaping-call regression checks names.
            assert!(functions.values().any(|v|v["source"].as_str().is_some_and(|s|s.contains("cost.luau"))&&v["inclusive_samples"].as_u64().unwrap()>0),"{functions:?}");
        } else {
            assert!(functions.values().any(|v|v["name"]=="hot"&&v["inclusive_samples"].as_u64().unwrap()>0),"{functions:?}");
        }
        assert!(report.get("observation").is_none());
        sampled.tick().unwrap();
        let stopped = sampled.preview_request(PreviewRequest::Profile {}).unwrap();
        assert_eq!(stopped["performance"]["frames"], 3);
        assert_eq!(stopped["window"], report["window"]);
        sampled
            .preview_request(PreviewRequest::ProfileStart { sampling: false })
            .unwrap();
        sampled.tick().unwrap();
        let next = sampled
            .preview_request(PreviewRequest::ProfileStop {})
            .unwrap();
        assert_eq!(next["window"]["id"], 2);
        assert_eq!(next["window"]["samples"], 0);
        assert_eq!(next["window"]["vm"]["tick_count"], 1);
        assert_eq!(next["performance"]["frames"], 1);
    }
    #[test]
    fn stopped_window_freezes_heap_and_serialization_counters() {
        let mut r = EngineRuntime::load_source(
            "heap-window", "heap.luau",
            "local held={} return {start=function()end,update=function() held[#held+1]=table.create(1000,1) end}",
            None,
        ).unwrap();
        r.measure_serialization(true);
        r.preview_request(PreviewRequest::ProfileStart { sampling: false })
            .unwrap();
        r.tick().unwrap();
        let stopped = r.preview_request(PreviewRequest::ProfileStop {}).unwrap();
        assert!(
            stopped["window"]["vm"]["allocation_growth_bytes"]
                .as_u64()
                .unwrap()
                > 16000
        );
        for _ in 0..3 {
            r.tick().unwrap();
        }
        let later = r.preview_request(PreviewRequest::Profile {}).unwrap();
        assert_eq!(later["window"]["vm"], stopped["window"]["vm"]);
        for key in [
            "frames",
            "phases",
            "observation_bytes",
            "luau_positive_heap_delta_bytes_per_frame",
        ] {
            assert_eq!(
                later["performance"][key], stopped["performance"][key],
                "{key}"
            );
        }
    }
    #[test]
    fn errors_end_sampling_and_typo_is_rejected() {
        let mut r = EngineRuntime::load_source(
            "error",
            "bad.luau",
            "return {start=function()end,update=function()error('boom')end}",
            None,
        )
        .unwrap();
        r.preview_request(PreviewRequest::ProfileStart { sampling: true })
            .unwrap();
        assert!(r.tick().is_err());
        assert_eq!(
            r.preview_request(PreviewRequest::Profile {}).unwrap()["window"]["active"],
            false
        );
        assert!(
            serde_json::from_str::<PreviewRequest>(r#"{"method":"profile_start","samplng":true}"#)
                .is_err()
        );
    }
}
