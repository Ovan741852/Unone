//! Opt-in VM retention evidence, not a retaining-path or cross-host leak detector.
use super::EngineRuntime;
use crate::diagnostics::Diagnostic;
use mlua::Lua;
use serde_json::{Value as Json, json};
use std::{
    collections::{BTreeMap, VecDeque},
    time::Instant,
};

const LIMIT: usize = 128;
#[derive(Default)]
pub(super) struct History {
    samples: VecDeque<Json>,
    sequence: u64,
    dropped: u64,
    sampled_peak: usize,
}
impl History {
    fn add(&mut self, before: usize, after: usize, mut sample: Json) {
        self.sequence += 1;
        self.sampled_peak = self.sampled_peak.max(before).max(after);
        sample["sequence"] = self.sequence.into();
        self.samples.push_back(sample);
        if self.samples.len() > LIMIT {
            self.samples.pop_front();
            self.dropped += 1;
        }
    }
}

/// Forgets every sample.
pub(super) fn reset(lua: &Lua) {
    lua.set_app_data(History::default());
}

/// Reads the VM's heap at `tick`, after a full collection when `collect`.
fn sample(lua: &Lua, tick: u64, label: &str, collect: bool, warmup: bool) -> Result<(), Box<Diagnostic>> {
    if label.is_empty() || label.len() > 160 {
        return Err(Box::new(Diagnostic::error(
            "MEMORY_LABEL_INVALID",
            "Use a 1..160 byte phase label",
            "Compare the same workload phase, for example idle_after_round; set warmup=true during asset/cache warmup.",
        )));
    }
    let started = Instant::now();
    let before = lua.used_memory();
    let gc_ms = if collect {
        let start = Instant::now();
        lua.gc_collect()
            .map_err(|e| Box::new(Diagnostic::error("MEMORY_GC_FAILED", "Explicit Luau full collection failed", e.to_string())))?;
        Some(start.elapsed().as_secs_f64() * 1000.0)
    } else {
        None
    };
    let after = lua.used_memory();
    if lua.app_data_ref::<History>().is_none() {
        reset(lua);
    }
    let sample = json!({"tick":tick,"label":label,"warmup":warmup,"collected":collect,
        "lua_used_before_bytes":before,"lua_used_after_bytes":after,
        "reclaimed_bytes":if collect {Some(before.saturating_sub(after))} else {None},
        "full_gc_wall_ms":gc_ms,"measurement_wall_ms":started.elapsed().as_secs_f64()*1000.0});
    lua.app_data_mut::<History>().unwrap().add(before, after, sample);
    Ok(())
}

impl EngineRuntime {
    pub fn memory_sample(&mut self, label: &str, collect: bool, warmup: bool) -> Result<Json, Box<Diagnostic>> {
        sample(self.script.lua(), self.cells.frame(), label, collect, warmup)?;
        Ok(self.memory_report())
    }

    pub fn memory_report(&self) -> Json {
        match self.script.lua().app_data_ref::<History>() {
            Some(history) => report(&history),
            None => report(&History::default()),
        }
    }
}

// Least-squares retained bytes per tick across samples: noise in a long run
// breaks strict monotonic growth, while a slow drift still shows here. None when
// every sample was taken at the same tick.
fn slope(ticks: &[f64], retained: &[u64]) -> Option<f64> {
    let n = ticks.len() as f64;
    let (mean_tick, mean_bytes) = (ticks.iter().sum::<f64>() / n, retained.iter().map(|&b| b as f64).sum::<f64>() / n);
    let spread: f64 = ticks.iter().map(|t| (t - mean_tick).powi(2)).sum();
    (spread > 0.).then(|| ticks.iter().zip(retained).map(|(t, &b)| (t - mean_tick) * (b as f64 - mean_bytes)).sum::<f64>() / spread)
}
fn report(h: &History) -> Json {
    let mut groups: BTreeMap<String, Vec<&Json>> = BTreeMap::new();
    for s in &h.samples {
        if s["collected"] == true && s["warmup"] == false {
            groups.entry(s["label"].as_str().unwrap().into()).or_default().push(s);
        }
    }
    let trends: Vec<Json> = groups.into_iter().map(|(label, samples)| {
        let retained: Vec<u64> = samples.iter().map(|s| s["lua_used_after_bytes"].as_u64().unwrap()).collect();
        let (first, last) = (retained[0], retained[retained.len() - 1]);
        let rising = retained.len() >= 3 && retained.windows(2).all(|w| w[1] > w[0]);
        let ticks: Vec<f64> = samples.iter().map(|s| s["tick"].as_f64().unwrap_or(0.)).collect();
        json!({"label":label,"samples":samples.len(),"retained_delta_bytes":last as i128-first as i128,
            "retained_min_bytes":retained.iter().min(),"retained_max_bytes":retained.iter().max(),
            "retained_slope_bytes_per_1000_ticks":slope(&ticks, &retained).map(|s| (s * 1000.).round() as i64),
            "assessment":if rising {"growing_retained_heap_investigate"} else if samples.len()<3 {"insufficient_samples"} else {"no_monotonic_growth_in_window"},
            "leak_proven":false})
    }).collect();
    json!({"schema_version":1,"scope":"main Luau VM only; excludes worker VMs, Rust, JS, WASM allocator and GPU",
        "sample_limit":LIMIT,"dropped_samples":h.dropped,"sampled_peak_bytes":if h.sequence>0 {Some(h.sampled_peak)} else {None},
        "samples":h.samples,"trends":trends,
        "unavailable":{"retaining_paths":null,"allocation_callsites":null,"rust_heap_bytes":null,"js_heap_bytes":null,"wasm_allocator_bytes":null,"gpu_bytes":null},
        "limitations":["Explicit full GC changes collection scheduling and weak references; run on a diagnostic session, not an unmodified timing baseline.",
            "Sampled peak is not a continuous high-water mark. Full GC wall time includes instrumentation; it is not CPU time.",
            "Use identical phase labels only for comparable seed/input/workloads; warmup samples are excluded. Cache growth is not proof of a leak.",
            "History is VM-local and reset by hot reload; export reports with project/build/asset fingerprints before comparing runs."]})
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::InputFrame;
    #[test]
    fn collecting_idle_vm_does_not_retain_history_in_lua() {
        let mut r = EngineRuntime::load_source("idle", "main.luau", "return {start=function()end,update=function()end}", None).unwrap();
        // Each full collection halves the stack loading left unused, so the
        // first few still shrink it; that is the VM settling, not history.
        for _ in 0..4 {
            r.memory_sample("idle", true, true).unwrap();
        }
        for _ in 0..16 {
            r.memory_sample("idle", true, false).unwrap();
        }
        let report = r.memory_report();
        let samples: Vec<&Json> = report["samples"].as_array().unwrap().iter().filter(|s| s["warmup"] == false).collect();
        assert_eq!(samples.len(), 16);
        assert!(samples.windows(2).all(|w| w[0]["lua_used_after_bytes"] == w[1]["lua_used_after_bytes"]));
        assert_eq!(report["trends"][0]["retained_delta_bytes"], 0);
        assert_eq!(report["trends"][0]["retained_min_bytes"], report["trends"][0]["retained_max_bytes"]);
        // Every sample was taken at tick 0: no slope to report.
        assert!(report["trends"][0]["retained_slope_bytes_per_1000_ticks"].is_null());
    }
    #[test]
    fn noisy_drift_shows_a_slope_without_strict_growth() {
        // Grows by one table every tick and releases one every third tick.
        let mut r = EngineRuntime::load_source("drift", "main.luau", "local held={} local n=0 return {start=function()end,update=function() n+=1 if n%3==0 then table.remove(held) else table.insert(held,table.create(2000,1)) end end}", None).unwrap();
        for _ in 0..8 {
            r.tick().unwrap();
            r.memory_sample("idle", true, false).unwrap();
        }
        let trend = &r.memory_report()["trends"][0];
        assert_eq!(trend["assessment"], "no_monotonic_growth_in_window");
        assert!(trend["retained_slope_bytes_per_1000_ticks"].as_i64().unwrap() > 0, "{trend}");
        assert!(trend["retained_max_bytes"].as_u64() > trend["retained_min_bytes"].as_u64());
    }
    #[test]
    fn retained_release_warmup_and_bounded_history() {
        let mut r = EngineRuntime::load_source("memory", "main.luau", "local held={} return {start=function()end,update=function(api) if api.input.isDown('release') then table.clear(held) else table.insert(held,table.create(20000,42)) end end}", None).unwrap();
        r.memory_sample("idle", true, true).unwrap();
        for _ in 0..3 {
            r.tick().unwrap();
            r.memory_sample("idle", true, false).unwrap();
        }
        assert_eq!(r.memory_report()["trends"][0]["assessment"], "growing_retained_heap_investigate");
        assert!(r.memory_report()["trends"][0]["retained_slope_bytes_per_1000_ticks"].as_i64().unwrap() > 0);
        let before = r.memory_report()["samples"][3]["lua_used_after_bytes"].as_u64().unwrap();
        r.tick_with_input(&InputFrame { actions: BTreeMap::from([("release".into(), true)]), pointer: None, ..InputFrame::default() })
            .unwrap();
        let result = r.memory_sample("released", true, false).unwrap();
        assert!(result["samples"][4]["lua_used_after_bytes"].as_u64().unwrap() < before);
        for _ in 0..130 {
            r.memory_sample("idle", false, false).unwrap();
        }
        let result = r.memory_report();
        assert_eq!(result["samples"].as_array().unwrap().len(), 128);
        assert_eq!(result["dropped_samples"], 7);
        assert!(result["samples"][127]["full_gc_wall_ms"].is_null());
        assert!(result["unavailable"]["rust_heap_bytes"].is_null());
    }
}
