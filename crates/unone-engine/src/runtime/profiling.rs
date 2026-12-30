//! Development-only, bounded VM-safe-point sampling. Never exposes time to Lua.
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
    time::{Duration, Instant},
};

use mlua::Lua;
use serde::Serialize;

#[cfg(feature = "phase-profile")]
pub(super) mod phases;
pub(super) mod vm_metrics;

/// Distinct functions a window registers. A large game runs thousands; past
/// this, samples and allocation that need a new function are dropped.
const FUNCTIONS: usize = 16384;
const STACKS: usize = 4096;
const ALLOCATION_STACKS: usize = 8192;
const DEPTH: usize = 32;

#[derive(Default)]
pub(super) struct Profile {
    id: u64,
    active: bool,
    first_frame: u64,
    last_frame: u64,
    sampling: bool,
    sampling_suspended: bool,
    samples: u64,
    dropped: u64,
    truncated: u64,
    functions: BTreeMap<String, FunctionSamples>,
    stacks: BTreeMap<Vec<String>, u64>,
    /// Luau allocation growth credited to the stack that was running when it
    /// happened, leaf first; filled only while sampling.
    allocation_stacks: BTreeMap<Vec<String>, AllocationStack>,
    allocation: Allocation,
    /// The VM's callbacks, which name the update's allocation counters (0: none).
    #[cfg_attr(feature = "phase-profile", allow(dead_code))]
    callbacks: usize,
    last_sample: Option<Instant>,
    hooks: u64,
    vm_frames: std::collections::VecDeque<vm_metrics::Frame>,
    vm_total: vm_metrics::Frame,
    vm_ticks: u64,
    #[cfg(feature = "phase-profile")]
    phases: phases::Phases,
}
#[derive(Default, Serialize)]
pub(super) struct FunctionSamples {
    source: String,
    line: Option<usize>,
    name: String,
    self_samples: u64,
    inclusive_samples: u64,
    /// Luau allocation growth while this function was the running one.
    allocated_bytes: u64,
    allocations: u64,
    /// The same while it was anywhere on the stack: itself and what it called.
    inclusive_allocated_bytes: u64,
}
#[derive(Default, Clone, Copy)]
struct AllocationStack {
    bytes: u64,
    allocations: u64,
}
#[derive(Default)]
struct Allocation {
    bytes: u64,
    allocations: u64,
    /// Growth not credited because a new function would pass the function limit.
    dropped_bytes: u64,
    truncated_stacks: u64,
    /// Credited to functions, but not kept as a stack: the stack limit was reached.
    unlisted_stack_bytes: u64,
}
impl Profile {
    pub fn is_active(&self) -> bool {
        self.active
    }

    /// Whether `frame` counts: always before the first window, and inside the
    /// one that is open.
    pub fn includes(&mut self, frame: u64) -> bool {
        if self.active {
            self.last_frame = frame;
        }
        self.id == 0 || self.active
    }

    #[cfg(not(feature = "phase-profile"))]
    pub fn record_vm(&mut self, frame: vm_metrics::Frame) {
        self.vm_ticks += 1;
        self.vm_total.allocation_growth_bytes = self.vm_total.allocation_growth_bytes.saturating_add(frame.allocation_growth_bytes);
        self.vm_total.allocation_growth_events = self.vm_total.allocation_growth_events.saturating_add(frame.allocation_growth_events);
        self.vm_total.incremental_gc_steps += frame.incremental_gc_steps;
        self.vm_total.incremental_gc_ms += frame.incremental_gc_ms;
        self.vm_total.incremental_gc_max_step_ms = self.vm_total.incremental_gc_max_step_ms.max(frame.incremental_gc_max_step_ms);
        if self.vm_frames.len() == 1024 {
            self.vm_frames.pop_front();
        }
        self.vm_frames.push_back(frame);
    }
    pub fn report(&self) -> serde_json::Value {
        let mut report = serde_json::json!({"id":self.id,"active":self.active,"first_frame":self.first_frame,"last_frame":self.last_frame,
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
            "allocation_stacks":self.allocation_stacks_by_bytes(),
            "limits":{"functions":FUNCTIONS,"stacks":STACKS,"allocation_stacks":ALLOCATION_STACKS,"depth":DEPTH,"minimum_interval_ms":1},
            "semantics":"VM-safe-point sample counts, not exact function milliseconds or call counts. Native calls and GC are not asynchronously sampled. Short functions, inlining and safe-point placement can bias attribution; compare with sampling disabled."});
        #[cfg(feature = "phase-profile")]
        {
            report["core_phases"] = self.phases.report();
            for key in [
                "allocation_growth_bytes",
                "allocation_growth_events",
                "incremental_gc_steps",
                "incremental_gc_ms",
                "incremental_gc_max_step_ms",
                "tick_count",
            ] {
                report["vm"][key] = serde_json::Value::Null;
            }
            report["vm"]["capabilities"]["allocation_growth"] = false.into();
            report["vm"]["capabilities"]["incremental_gc_wall_time"] = false.into();
            report["vm"]["availability"]["allocation_growth"] = "not-collected".into();
            report["vm"]["availability"]["incremental_gc_wall_time"] = "not-collected".into();
            report["vm"]["not_collected_reason"] = "phase-profile deliberately installs no function, allocation or GC callbacks".into();
            report["vm"]["measurement_overhead"] = "VM probes disabled in phase-profile; coarse Core spans are reported separately".into();
            report["semantics"]="Phase-only diagnostic with production bytecode optimization 2. Function sampling and VM allocation/GC probes are unavailable; coarse Core phase times include collection overhead.".into();
        }
        #[cfg(not(feature = "phase-profile"))]
        {
            report["core_phases"] = serde_json::Value::Null;
        }
        report["vm"]["allocation_attribution"] = self.allocation_attribution();
        report
    }
    fn allocation_stacks_by_bytes(&self) -> Vec<serde_json::Value> {
        let mut stacks: Vec<_> = self.allocation_stacks.iter().collect();
        stacks.sort_by(|a, b| b.1.bytes.cmp(&a.1.bytes).then_with(|| a.0.cmp(b.0)));
        stacks.into_iter().map(|(stack, s)| serde_json::json!({"leaf_first":stack,"bytes":s.bytes,"allocations":s.allocations})).collect()
    }
    fn allocation_attribution(&self) -> serde_json::Value {
        if cfg!(feature = "phase-profile") || !self.sampling {
            return serde_json::json!({"status":"not-collected","reason":if cfg!(feature = "phase-profile") {
                "phase-profile installs no allocation callback"} else {"start the profile with sampling:true"}});
        }
        let a = &self.allocation;
        serde_json::json!({"status":"measured",
            "method":"each update's Luau allocation growth (as allocation_growth_bytes) is credited at the next VM safe point to the running stack: allocated_bytes and allocations to its leaf, inclusive_allocated_bytes to every function on it",
            "attributed_bytes":a.bytes,"attributed_allocations":a.allocations,
            "unattributed_bytes":self.vm_total.allocation_growth_bytes.saturating_sub(a.bytes),
            "unattributed_reason":"growth after an update's last safe point (its last native calls) or credited to no function (dropped_bytes)",
            "dropped_bytes":a.dropped_bytes,"truncated_stacks":a.truncated_stacks,"unlisted_stack_bytes":a.unlisted_stack_bytes})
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
    *shared.borrow_mut() = Profile { id, active: true, first_frame: frame, last_frame: frame, sampling, ..Profile::default() };
    if !sampling {
        return;
    }
    #[cfg(not(feature = "phase-profile"))]
    {
        shared.borrow_mut().callbacks = vm_metrics::callbacks_of(lua);
    }
    lua.set_interrupt(move |lua| {
        sample(lua, &mut shared.borrow_mut());
        Ok(mlua::VmState::Continue)
    });
}

/// Closes the window; what it measured stays readable.
pub(super) fn stop(lua: &Lua) {
    lua.remove_interrupt();
    state(lua).borrow_mut().active = false;
}

/// Leaves what runs until the guard drops out of the function samples, without
/// touching the VM interrupt slot that the profiler and GC hooks share.
#[cfg(feature = "dev-tools")]
pub(super) fn pause_sampling(lua: &Lua) -> SamplingPause {
    let profile = state(lua);
    let was_paused = std::mem::replace(&mut profile.borrow_mut().sampling_suspended, true);
    SamplingPause { profile, was_paused }
}

#[cfg(feature = "dev-tools")]
pub(super) struct SamplingPause {
    profile: Rc<RefCell<Profile>>,
    was_paused: bool,
}

#[cfg(feature = "dev-tools")]
impl Drop for SamplingPause {
    fn drop(&mut self) {
        self.profile.borrow_mut().sampling_suspended = self.was_paused;
    }
}

#[cfg(all(test, feature = "dev-tools", not(feature = "phase-profile")))]
pub(super) fn sampling_is_paused(lua: &Lua) -> bool {
    state(lua).borrow().sampling_suspended
}

/// One VM safe point: every 64th checks the clock, and at most one a
/// millisecond records the stack.
fn sample(lua: &Lua, p: &mut Profile) {
    if p.sampling_suspended {
        return;
    }
    #[cfg(not(feature = "phase-profile"))]
    attribute_allocation(lua, p);
    p.hooks += 1;
    // Clock checks themselves have a cost, especially through WASM.
    if !p.hooks.is_multiple_of(64) {
        return;
    }
    let now = Instant::now();
    if p.last_sample.is_some_and(|last| now.duration_since(last) < Duration::from_millis(1)) {
        return;
    }
    p.last_sample = Some(now);
    let Some((stack, truncated)) = running_stack(lua, p) else {
        p.dropped += 1;
        return;
    };
    p.truncated += u64::from(truncated);
    if stack.is_empty() {
        return;
    }
    if !p.stacks.contains_key(&stack) && p.stacks.len() >= STACKS {
        p.dropped += 1;
        return;
    }
    p.samples += 1;
    p.functions.get_mut(&stack[0]).unwrap().self_samples += 1;
    for key in stack.iter().collect::<BTreeSet<_>>() {
        p.functions.get_mut(key).unwrap().inclusive_samples += 1;
    }
    *p.stacks.entry(stack).or_default() += 1;
}

/// Credits the allocation growth since the last safe point to the running
/// stack: to its leaf as its own, to every function on it as inclusive. Growth
/// happens between safe points, so a function's own share includes what the
/// engine calls it made returned to it (their tables, strings and buffers).
#[cfg(not(feature = "phase-profile"))]
fn attribute_allocation(lua: &Lua, p: &mut Profile) {
    let (bytes, allocations) = vm_metrics::take_pending(p.callbacks);
    if bytes == 0 {
        return;
    }
    let walk = Instant::now();
    let running = running_stack(lua, p).filter(|(stack, _)| !stack.is_empty());
    // The time sampler's clock stands still while the stack is walked here, so
    // its samples are not drawn toward the functions that allocate.
    if let Some(last) = p.last_sample.as_mut() {
        *last += walk.elapsed();
    }
    let Some((stack, truncated)) = running else {
        p.allocation.dropped_bytes += bytes;
        return;
    };
    let a = &mut p.allocation;
    a.bytes += bytes;
    a.allocations += allocations;
    a.truncated_stacks += u64::from(truncated);
    let leaf = p.functions.get_mut(&stack[0]).unwrap();
    leaf.allocated_bytes += bytes;
    leaf.allocations += allocations;
    for key in stack.iter().collect::<BTreeSet<_>>() {
        p.functions.get_mut(key).unwrap().inclusive_allocated_bytes += bytes;
    }
    if !p.allocation_stacks.contains_key(&stack) && p.allocation_stacks.len() >= ALLOCATION_STACKS {
        p.allocation.unlisted_stack_bytes += bytes;
        return;
    }
    let entry = p.allocation_stacks.entry(stack).or_default();
    entry.bytes += bytes;
    entry.allocations += allocations;
}

/// The running stack, leaf first and at most 32 deep (true when cut there),
/// with every function on it registered. None when a new function would pass
/// the function limit.
fn running_stack(lua: &Lua, p: &mut Profile) -> Option<(Vec<String>, bool)> {
    let mut stack = Vec::new();
    for level in 0..DEPTH {
        let Some((source, line, name)) = lua.inspect_stack(level, |d| {
            let s = d.source();
            (
                s.source.as_deref().unwrap_or("[native]").chars().take(256).collect::<String>(),
                s.line_defined,
                d.names().name.as_deref().unwrap_or("<anonymous>").chars().take(128).collect::<String>(),
            )
        }) else {
            break;
        };
        let key = format!("{source}:{}:{name}", line.unwrap_or(0));
        if !p.functions.contains_key(&key) && p.functions.len() >= FUNCTIONS {
            return None;
        }
        p.functions.entry(key.clone()).or_insert(FunctionSamples { source, line, name, ..FunctionSamples::default() });
        stack.push(key);
    }
    let truncated = stack.len() == DEPTH;
    Some((stack, truncated))
}

#[cfg(all(test, not(feature = "phase-profile")))]
mod tests {
    use super::super::{EngineRuntime, PreviewRequest, observation_digest};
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
        sampled.preview_request(PreviewRequest::ProfileStart { sampling: true }).unwrap();
        assert_eq!(observation_digest(&before).unwrap(), observation_digest(&sampled.observe()).unwrap());
        assert!(sampled.preview_request(PreviewRequest::ProfileStart { sampling: true }).is_err());
        for _ in 0..3 {
            baseline.tick().unwrap();
            sampled.tick().unwrap();
        }
        assert_eq!(observation_digest(&baseline.observe()).unwrap(), observation_digest(&sampled.observe()).unwrap());
        let report = sampled.preview_request(PreviewRequest::ProfileStop {}).unwrap();
        assert_eq!(report["performance"]["frames"], 3);
        assert_eq!(report["window"]["first_frame"], 0);
        assert_eq!(report["window"]["last_frame"], 3);
        assert_eq!(report["window"]["vm"]["tick_count"], 3);
        assert_eq!(report["window"]["vm"]["frames"][2]["frame"], 3);
        assert!(report["window"]["samples"].as_u64().unwrap() > 0);
        let functions = report["window"]["functions"].as_object().unwrap();
        if cfg!(feature = "sampling-profile") {
            // Opt2 may inline this small local function. Its source/caller is
            // attributable; a separate escaping-call regression checks names.
            assert!(
                functions
                    .values()
                    .any(|v| v["source"].as_str().is_some_and(|s| s.contains("cost.luau")) && v["inclusive_samples"].as_u64().unwrap() > 0),
                "{functions:?}"
            );
        } else {
            assert!(functions.values().any(|v| v["name"] == "hot" && v["inclusive_samples"].as_u64().unwrap() > 0), "{functions:?}");
        }
        assert!(report.get("observation").is_none());
        sampled.tick().unwrap();
        let stopped = sampled.preview_request(PreviewRequest::Profile {}).unwrap();
        assert_eq!(stopped["performance"]["frames"], 3);
        assert_eq!(stopped["window"], report["window"]);
        sampled.preview_request(PreviewRequest::ProfileStart { sampling: false }).unwrap();
        sampled.tick().unwrap();
        let next = sampled.preview_request(PreviewRequest::ProfileStop {}).unwrap();
        assert_eq!(next["window"]["id"], 2);
        assert_eq!(next["window"]["samples"], 0);
        assert_eq!(next["window"]["vm"]["tick_count"], 1);
        assert_eq!(next["performance"]["frames"], 1);
    }
    #[test]
    fn stopped_window_freezes_heap_and_serialization_counters() {
        let mut r = EngineRuntime::load_source(
            "heap-window",
            "heap.luau",
            "local held={} return {start=function()end,update=function() held[#held+1]=table.create(1000,1) end}",
            None,
        )
        .unwrap();
        r.measure_serialization(true);
        r.preview_request(PreviewRequest::ProfileStart { sampling: false }).unwrap();
        r.tick().unwrap();
        let stopped = r.preview_request(PreviewRequest::ProfileStop {}).unwrap();
        assert!(stopped["window"]["vm"]["allocation_growth_bytes"].as_u64().unwrap() > 16000);
        for _ in 0..3 {
            r.tick().unwrap();
        }
        let later = r.preview_request(PreviewRequest::Profile {}).unwrap();
        assert_eq!(later["window"]["vm"], stopped["window"]["vm"]);
        for key in ["frames", "phases", "observation_bytes", "luau_positive_heap_delta_bytes_per_frame"] {
            assert_eq!(later["performance"][key], stopped["performance"][key], "{key}");
        }
    }
    #[test]
    fn allocation_is_credited_to_the_function_that_made_it() {
        let mut r = EngineRuntime::load_source(
            "allocation",
            "alloc.luau",
            r#"
local kept={}
local function churn() local made={};for i=1,200 do made[i]={i,i+1,i+2} end;return #made end
local function count() local sum=0;for i=1,20000 do sum+=i%7 end;return sum end
local function frame() return churn()+count() end
return {start=function()end,update=function(api)
 local ok,value=pcall(frame)
 assert(ok)
 kept[1]=value
 api.observation.set('value',value)
end}
"#,
            None,
        )
        .unwrap();
        r.preview_request(PreviewRequest::ProfileStart { sampling: true }).unwrap();
        for _ in 0..3 {
            r.tick().unwrap();
        }
        let window = r.preview_request(PreviewRequest::ProfileStop {}).unwrap()["window"].clone();
        let functions = window["functions"].as_object().unwrap();
        let named = |name: &str| functions.values().find(|f| f["name"] == name).unwrap_or_else(|| panic!("{name}: {functions:?}"));
        let (churn, count, frame) = (named("churn"), named("count"), named("frame"));
        // 200 three-slot tables a tick, each a table and its array part.
        assert!(churn["allocations"].as_u64().unwrap() >= 3 * 200 * 2, "{churn}");
        assert!(churn["allocated_bytes"].as_u64().unwrap() > 50 * count["allocated_bytes"].as_u64().unwrap().max(1), "{churn} {count}");
        assert!(frame["inclusive_allocated_bytes"].as_u64().unwrap() >= churn["allocated_bytes"].as_u64().unwrap());
        let attribution = &window["vm"]["allocation_attribution"];
        assert_eq!(attribution["status"], "measured");
        let total = window["vm"]["allocation_growth_bytes"].as_u64().unwrap();
        let credited = attribution["attributed_bytes"].as_u64().unwrap();
        assert_eq!(credited + attribution["unattributed_bytes"].as_u64().unwrap(), total);
        assert!(credited * 10 >= total * 9, "{attribution}");
        let top = &window["allocation_stacks"][0];
        assert_eq!(top["leaf_first"][0], churn_key(functions, "churn"));
        // Without sampling nothing is credited, and the report says so.
        r.preview_request(PreviewRequest::ProfileStart { sampling: false }).unwrap();
        r.tick().unwrap();
        let plain = r.preview_request(PreviewRequest::ProfileStop {}).unwrap()["window"].clone();
        assert_eq!(plain["vm"]["allocation_attribution"]["status"], "not-collected");
        assert_eq!(plain["allocation_stacks"].as_array().unwrap().len(), 0);
    }
    fn churn_key(functions: &serde_json::Map<String, serde_json::Value>, name: &str) -> String {
        functions.iter().find(|(_, f)| f["name"] == name).unwrap().0.clone()
    }
    #[test]
    fn errors_end_sampling_and_typo_is_rejected() {
        let mut r = EngineRuntime::load_source("error", "bad.luau", "return {start=function()end,update=function()error('boom')end}", None)
            .unwrap();
        r.preview_request(PreviewRequest::ProfileStart { sampling: true }).unwrap();
        assert!(r.tick().is_err());
        assert_eq!(r.preview_request(PreviewRequest::Profile {}).unwrap()["window"]["active"], false);
        assert!(serde_json::from_str::<PreviewRequest>(r#"{"method":"profile_start","samplng":true}"#).is_err());
    }
}
