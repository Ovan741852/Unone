//! The developer panel's requests, run between ticks on the event loop
//! against the same runtime the window shows. Lua callbacks are not
//! transactional, so a failed state-changing request asks for inspection.
use serde_json::{Value, json};
use unone_engine::{EngineRuntime, InputFrame, PreviewRequest, WorldSnapshot};

use super::failure;

#[derive(Default)]
pub struct State {
    dropped_steps: u64,
    paused: bool,
    pending_input: Option<InputFrame>,
    clear_input: bool,
    render_ms: Option<f64>,
    journal: Vec<Value>,
    sequence: u64,
}
/// Every method, as `describe` lists them and a wrong one is answered with.
const METHODS: [&str; 22] = [
    "status", "jobs", "profile.start", "profile.stop", "memory.sample", "memory.report", "memory.reset", "screenshot", "describe",
    "snapshot", "observations", "hierarchy", "console", "network", "profile", "memory", "tools.list", "tools.invoke", "pause", "step",
    "input", "journal",
];

/// The fields each method accepts; None for an unknown method.
fn allowed_fields(method: &str) -> Option<&'static [&'static str]> {
    Some(match method {
        "profile.start" => &["method", "sampling"],
        "tools.invoke" => &["method", "id", "revision", "value"],
        "pause" => &["method", "paused"],
        "step" => &["method", "count"],
        "input" => &["method", "frame"],
        "bloom" => &["method", "enabled"],
        "memory.sample" => &["method", "label", "collect", "warmup"],
        "memory.report" | "memory.reset" => &["method"],
        "profile.stop" | "status" | "describe" | "snapshot" | "observations" | "hierarchy" | "console" | "network" | "jobs" | "profile"
        | "memory" | "tools.list" | "journal" => &["method"],
        _ => return None,
    })
}

/// Methods that change game or profiler state; each is journaled.
fn is_mutating(method: &str) -> bool {
    matches!(method, "profile.start" | "profile.stop" | "pause" | "step" | "input" | "tools.invoke" | "memory.sample" | "memory.reset")
}

impl State {
    /// Whether the panel holds the game; ticks then come only from `step`.
    pub fn paused(&self) -> bool {
        self.paused
    }

    /// What a profile tells about the window: how long its last draw took and the steps it gave up so far.
    pub fn drew(&mut self, render: std::time::Duration, dropped_steps: u64) {
        self.render_ms = Some(render.as_secs_f64() * 1000.0);
        self.dropped_steps = dropped_steps;
    }

    pub fn tick(&mut self, runtime: &mut EngineRuntime) -> Result<WorldSnapshot, Box<unone_engine::Diagnostic>> {
        if let Some(frame) = self.pending_input.take() {
            self.clear_input = true;
            runtime.tick_with_input(&frame)
        } else if self.clear_input {
            self.clear_input = false;
            runtime.tick_with_input(&InputFrame::default())
        } else {
            runtime.tick()
        }
    }
    /// One panel request: checked against its method's fields, run, wrapped
    /// as an EngineResult, and journaled when it changes state or fails.
    pub fn request(&mut self, runtime: &mut EngineRuntime, request: Value) -> Value {
        let method = request["method"].as_str().unwrap_or("");
        let Some(allowed) = allowed_fields(method) else {
            let explanation = format!("{} is not a method. Send {{method:'...'}} with one of: {}", request["method"], METHODS.join(", "));
            return failure("DEVELOPER_REQUEST_INVALID", &explanation);
        };
        let unknown: Vec<_> =
            request.as_object().into_iter().flat_map(|v| v.keys()).filter(|k| !allowed.contains(&k.as_str())).map(String::as_str).collect();
        if !unknown.is_empty() {
            let takes = if allowed.len() > 1 { allowed[1..].join(", ") } else { "no fields".into() };
            return failure("DEVELOPER_REQUEST_INVALID", &format!("{method} does not take {}; it takes {takes}", unknown.join(", ")));
        }
        let mutating = is_mutating(method);
        let result = match self.run(runtime, method, &request) {
            Ok(value) => {
                json!({"ok":true,"value":value,"diagnostics":[],"effects":if mutating {vec![json!({"kind":"developer_operation","method":method})]}else{vec![]}})
            }
            Err(error) => {
                let code = if method == "bloom" { "CAPABILITY_UNAVAILABLE" } else { "DEVELOPER_REQUEST_FAILED" };
                let mut result = failure(code, &error.to_string());
                if mutating {
                    result["effects"] =
                        json!([{"kind":"inspect_state_before_retry","reason":"A started operation may have partially changed game state"}]);
                }
                result
            }
        };
        if mutating || result["ok"] == false {
            self.record(runtime, &request, &result);
        }
        result
    }

    /// Journal a request with its outcome, keeping the last 200.
    fn record(&mut self, runtime: &EngineRuntime, request: &Value, result: &Value) {
        self.sequence += 1;
        self.journal.push(json!({"sequence":self.sequence,"frame":runtime.observe().frame,"request":request,"ok":result["ok"],"diagnostics":result["diagnostics"]}));
        if self.journal.len() > 200 {
            self.journal.remove(0);
        }
    }

    fn run(&mut self, runtime: &mut EngineRuntime, method: &str, request: &Value) -> anyhow::Result<Value> {
        Ok(match method {
            "describe" => describe(),
            // The companion answers only while the game runs: one that stops on an error exits and prints it.
            "status" => {
                json!({"state":if self.paused {"paused"} else {"running"},"frame":runtime.current_frame(),"cause":null,"images":{"loading":[],"failed":[]}})
            }
            "jobs" => {
                json!({"runtime":runtime.jobs().report(),"host":{"backend":"native"},"note":"Timing does not affect next-tick delivery; source paths and job IDs join runtime traces."})
            }
            "snapshot" => snapshot(runtime)?,
            "observations" => json!({
                "frame": runtime.current_frame(),
                "observations": runtime.semantic_observations(),
                "host": "native",
                "paused": self.paused
            }),
            "tools.list" => runtime.preview_request(PreviewRequest::Tools {}).map_err(|e| anyhow::anyhow!(e.explanation))?["tools"].clone(),
            "hierarchy" => {
                let s = runtime.observe();
                json!({"entities":s.entities,"ui":s.ui,"note":"Flat runtime entity roots"})
            }
            "console" => json!({"game":snapshot(runtime)?["logs"],"browser":[],"retention":200}),
            "network" => {
                json!({"resources":[],"note":"Browser ResourceTiming is not available in the native host."})
            }
            "profile" | "profile.start" | "profile.stop" => self.profile(runtime, method, request)?,
            "memory" => memory(runtime)?,
            "memory.sample" | "memory.report" | "memory.reset" => {
                let mut value = request.clone();
                value["method"] = json!(method.replace('.', "_"));
                runtime.preview_request(serde_json::from_value(value)?).map_err(|e| anyhow::anyhow!(e.explanation))?
            }
            "journal" => json!({"events":self.journal}),
            "pause" => self.pause(request)?,
            "input" => self.queue_input(request)?,
            "step" => self.step(runtime, request)?,
            "tools.invoke" => {
                let mut value = request.clone();
                value["method"] = json!("invoke");
                let data = runtime.preview_request(serde_json::from_value(value)?).map_err(|e| anyhow::anyhow!(e.explanation))?;
                json!({"frame":runtime.current_frame(),"tools":data["tools"],"next":"The tool ran. What it asks the game to do shows after the next tick: step, then look."})
            }
            "bloom" => {
                anyhow::bail!(
                    "The CLI primitive preview renderer does not support Bloom. Relaunching cannot enable it. Use the separate native player with player.presentation.json for configured Bloom."
                )
            }
            _ => unreachable!(),
        })
    }

    fn profile(&self, runtime: &mut EngineRuntime, method: &str, request: &Value) -> anyhow::Result<Value> {
        let command = match method {
            "profile.start" => PreviewRequest::ProfileStart {
                sampling: match request.get("sampling") {
                    None => false,
                    Some(v) => v.as_bool().ok_or_else(|| anyhow::anyhow!("sampling must be boolean"))?,
                },
            },
            "profile.stop" => PreviewRequest::ProfileStop {},
            _ => PreviewRequest::Profile {},
        };
        let data = runtime.preview_request(command).map_err(|e| anyhow::anyhow!("{}: {}", e.code, e.explanation))?;
        Ok(
            json!({"host":"native","frame":data["counts_frame"],"runtime":data["performance"],"window":data["window"],"build":data["build"],"jobs":data["jobs"],"host_window":null,"publication":null,"renderer":{"render_ms":self.render_ms,"dropped_steps":self.dropped_steps},"paused":self.paused}),
        )
    }

    fn pause(&mut self, request: &Value) -> anyhow::Result<Value> {
        self.paused = request["paused"].as_bool().ok_or_else(|| anyhow::anyhow!("paused must be boolean"))?;
        self.pending_input = None;
        self.clear_input = true;
        Ok(json!({"paused":self.paused}))
    }

    fn queue_input(&mut self, request: &Value) -> anyhow::Result<Value> {
        let input: InputFrame = serde_json::from_value(request["frame"].clone())?;
        input.validate().map_err(|e| anyhow::anyhow!(e.explanation))?;
        self.pending_input = Some(input);
        Ok(json!({"queued":true}))
    }

    /// Paused only: tick `count` (1..120, default 1) frames now.
    fn step(&mut self, runtime: &mut EngineRuntime, request: &Value) -> anyhow::Result<Value> {
        anyhow::ensure!(self.paused, "PAUSE_REQUIRED: pause before stepping");
        let count = if request.get("count").is_some() {
            request["count"].as_u64().ok_or_else(|| anyhow::anyhow!("count must be an integer"))?
        } else {
            1
        };
        anyhow::ensure!((1..=120).contains(&count), "count must be 1..120");
        for _ in 0..count {
            self.tick(runtime).map_err(|e| anyhow::anyhow!(e.explanation))?;
        }
        Ok(runtime.preview_request(PreviewRequest::Snapshot {}).map_err(|e| anyhow::anyhow!(e.explanation))?["observation"].clone())
    }
}

fn describe() -> Value {
    json!({"version":1,"host":"native","renderer":"cli-primitive-preview","start_with":"status","methods":METHODS,"presentation":{"bloom":"unsupported by this CLI primitive renderer; use the separate native player for configured Bloom"},"unavailable":["instances.transport","bloom","bloom.toggle","js_heap","wasm_linear_memory","browser_network"],"semantics":"Same native runtime, between-tick commands. Lua callbacks are not transactional."})
}

fn snapshot(runtime: &mut EngineRuntime) -> anyhow::Result<Value> {
    runtime.preview_request(PreviewRequest::Snapshot {}).map_err(|e| anyhow::anyhow!("{}: {}", e.code, e.explanation))
}

fn memory(runtime: &mut EngineRuntime) -> anyhow::Result<Value> {
    Ok(json!({
        "host":"native",
        "luau_used_bytes":runtime.preview_request(PreviewRequest::Profile {}).map_err(|e|anyhow::anyhow!(e.explanation))?["performance"]["luau_memory_bytes"],
        "native_process_rss_bytes":native_process_rss_bytes(),
        "wasm_linear_bytes":unavailable_memory_value(),
        "js_heap":unavailable_memory_value(),
        "gpu_memory_bytes":unavailable_memory_value(),
        "note":"Native RSS is the process working set. GPU allocation bytes are unavailable because wgpu does not expose a portable live allocation counter."
    }))
}

fn native_process_rss_bytes() -> Value {
    crate::test_memory::resident_bytes(std::process::id()).map_or_else(|| json!("unavailable"), |bytes| json!(bytes))
}

fn unavailable_memory_value() -> Value {
    json!("unavailable")
}

#[cfg(test)]
mod tests {
    #[test]
    fn native_profile_windows_are_discoverable_and_do_not_tick() {
        let mut runtime =
            unone_engine::EngineRuntime::load_source("profile", "main.luau", "return {start=function()end,update=function()end}", None)
                .unwrap();
        let mut state = State::default();
        let description = state.request(&mut runtime, json!({"method":"describe"}));
        assert_eq!(description["value"]["renderer"], "cli-primitive-preview");
        assert!(!description["value"]["methods"].as_array().unwrap().contains(&json!("bloom")));
        assert!(description["value"]["unavailable"].as_array().unwrap().contains(&json!("bloom")));
        let bloom = state.request(&mut runtime, json!({"method":"bloom","enabled":true}));
        assert_eq!(bloom["ok"], false);
        assert_eq!(bloom["diagnostics"][0]["code"], "CAPABILITY_UNAVAILABLE");
        assert!(description["value"]["methods"].as_array().unwrap().iter().any(|m| m == "profile.start"));
        assert_eq!(state.request(&mut runtime, json!({"method":"profile.start","sampling":"yes"}))["ok"], false);
        assert_eq!(state.request(&mut runtime, json!({"method":"profile.start","sampling":false}))["ok"], true);
        assert_eq!(runtime.observe().frame, 0);
        runtime.tick().unwrap();
        let result = state.request(&mut runtime, json!({"method":"profile.stop"}));
        assert_eq!(result["ok"], true);
        assert_eq!(result["value"]["runtime"]["frames"], 1);
        assert_eq!(result["value"]["window"]["active"], false);
        assert!(result["value"].get("observation").is_none());
    }
    use super::*;
    #[test]
    fn native_panel_api_invokes_the_same_lua_registry_and_steps_exactly() {
        let source = include_str!("../../../../../tests/host-parity-project/main.luau");
        let project: Value = serde_json::from_str(include_str!("../../../../../tests/host-parity-project/project.unone.json")).unwrap();
        let scene: Value = serde_json::from_str(include_str!("../../../../../tests/host-parity-project/scene.json")).unwrap();
        let payload = json!({"config":project,"script":source,"scene":scene});
        let mut runtime = unone_engine::HostProject::parse(&serde_json::to_vec(&payload).unwrap()).unwrap().into_runtime(42).unwrap();
        let mut state = State::default();
        let tools = state.request(&mut runtime, json!({"method":"tools.list"}));
        let revision = tools["value"]["revision"].as_u64().unwrap();
        let result = state.request(&mut runtime, json!({"method":"tools.invoke","id":"fixture.bump","revision":revision}));
        assert_eq!(result["ok"], true);
        assert_eq!((&result["value"]["frame"], result["value"]["tools"]["revision"].is_u64()), (&json!(0), true));
        assert_eq!(runtime.observe().observations["debug_bump"], 1);
        assert_eq!(runtime.observe().frame, 0);
        assert_eq!(state.request(&mut runtime, json!({"method":"step"}))["ok"], false);
        assert_eq!(state.request(&mut runtime, json!({"method":"pause","paused":true}))["ok"], true);
        assert_eq!(state.request(&mut runtime, json!({"method":"input","frame":{"actions":{"Drive":true}}}))["ok"], true);
        assert_eq!(state.request(&mut runtime, json!({"method":"step","count":3}))["ok"], true);
        assert_eq!(runtime.observe().frame, 3);
        assert_eq!(runtime.observe().entities["car"].transform3d.as_ref().unwrap().position.z, 1.0);
        assert_eq!(state.request(&mut runtime, json!({"method":"memory"}))["value"]["wasm_linear_bytes"], "unavailable");
        let memory = state.request(&mut runtime, json!({"method":"memory"}));
        assert_eq!(memory["value"]["js_heap"], "unavailable");
        assert_eq!(memory["value"]["gpu_memory_bytes"], "unavailable");
        assert!(memory["value"].get("native_process_rss_bytes").is_some());
        if cfg!(any(windows, target_os = "linux")) {
            assert!(memory["value"]["native_process_rss_bytes"].as_u64().is_some_and(|bytes| bytes > 0), "{memory}");
        }
        let sample = state.request(&mut runtime, json!({"method":"memory.sample","label":"idle"}));
        assert_eq!(sample["ok"], true);
        assert_eq!(sample["value"]["samples"][0]["collected"], false);
        assert_eq!(state.request(&mut runtime, json!({"method":"memory.sample","label":"idle","collect":"yes"}))["ok"], false);
        assert_eq!(state.request(&mut runtime, json!({"method":"memory.reset"}))["value"]["samples"], json!([]));
        let typo = state.request(&mut runtime, json!({"method":"pause","paused":false,"typo":1}));
        assert_eq!(typo["diagnostics"][0]["explanation"], "pause does not take typo; it takes paused");
        let unknown = state.request(&mut runtime, json!({"method":"screnshot"}));
        assert!(unknown["diagnostics"][0]["explanation"].as_str().unwrap().contains("\"screnshot\" is not a method"), "{unknown}");
        assert!(unknown["diagnostics"][0]["explanation"].as_str().unwrap().contains("screenshot"), "{unknown}");
        let status = state.request(&mut runtime, json!({"method":"status"}));
        assert_eq!((&status["value"]["state"], &status["value"]["frame"]), (&json!("paused"), &json!(3)));
        // Every listed method is one the panel server answers; capture happens beside the window.
        assert!(METHODS.iter().all(|method| *method == "screenshot" || allowed_fields(method).is_some()));
    }
}
