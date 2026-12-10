//! One replay inside the worker: the request checked against its schemas,
//! the snapshot staged and fingerprinted, the adapter restored, then the
//! captured inputs ticked while matchers watch the adapter's evidence.
use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};
use std::{collections::BTreeSet, ops::ControlFlow, path::Path, time::Instant};
use unone_engine::{EngineRuntime, InputFrame, PreviewRequest};

use super::{MAX_TICKS, ReplayFault, Request, fault, hash, stage, status_report, version_mismatch};

/// A phase's outcome. `Continue(value)` goes on to the next phase.
/// `Break(report)` ends the replay with that finished report (incomplete,
/// incompatible or execution_failed). `Err` ends it too: the worker in
/// diagnostics_replay.rs reports a [`ReplayFault`] with its own status, an
/// I/O error as execution_failed and anything else as incompatible.
type Phase<T> = Result<ControlFlow<Value, T>>;

struct Offline;
impl jsonschema::Retrieve for Offline {
    fn retrieve(
        &self,
        uri: &jsonschema::Uri<String>,
    ) -> std::result::Result<Value, Box<dyn std::error::Error + Send + Sync>> {
        if uri.as_str() == "https://unone.dev/schema/input.schema.json" {
            Ok(serde_json::from_str(include_str!(
                "../../../../docs/input.schema.json"
            ))?)
        } else {
            Err(format!(
                "External schema resolution disabled: {uri}; bundle schema with local $defs"
            )
            .into())
        }
    }
}
fn validate(schema: &Value, instance: &Value) -> Result<()> {
    let validator = jsonschema::draft202012::options()
        .with_retriever(Offline)
        .build(schema)?;
    if let Some(e) = validator.iter_errors(instance).next() {
        bail!("Schema validation at {}: {}", e.instance_path(), e);
    }
    Ok(())
}
fn expected_schema() -> Value {
    let mut s: Value =
        serde_json::from_str(include_str!("../../../../docs/reproduction.schema.json")).unwrap();
    s["required"] = json!([]);
    s["properties"] = json!({});
    s.as_object_mut().unwrap().remove("allOf");
    s.as_object_mut().unwrap().remove("additionalProperties");
    s["oneOf"] =
        json!([{"$ref":"#/$defs/expectedDiagnostic"},{"$ref":"#/$defs/expectedInvariant"}]);
    s
}
pub(super) fn execute(project: &Path, r: &Request) -> Result<Value> {
    let checks = match checked_request(r)? {
        ControlFlow::Continue(checks) => checks,
        ControlFlow::Break(report) => return Ok(report),
    };
    let (frames, seed) = match start_inputs(r)? {
        ControlFlow::Continue(inputs) => inputs,
        ControlFlow::Break(report) => return Ok(report),
    };
    let mut staged = match stage_and_restore(project, r, seed)? {
        ControlFlow::Continue(staged) => staged,
        ControlFlow::Break(report) => return Ok(report),
    };
    staged
        .runtime
        .preview_request(PreviewRequest::ProfileStart { sampling: true })
        .map_err(|e| fault("execution_failed", e.explanation))?;
    let mut matchers = vec![Matcher::new(r.reproduction["expected"].clone())];
    let selected = if let Some(e) = &r.expected_override {
        matchers.push(Matcher::new(e.clone()));
        1
    } else {
        0
    };
    let regression_start = matchers.len();
    matchers.extend(checks.into_iter().map(Matcher::new));
    let ticks = run_ticks(&mut staged.runtime, r, &frames, &mut matchers)?;
    let status = replay_status(&ticks.stopped, &matchers[selected]);
    let regressions = &matchers[regression_start..];
    let regression_status = regression_status(regressions, ticks.stopped.is_some());
    let profile = staged
        .runtime
        .preview_request(PreviewRequest::ProfileStop {})
        .map_err(|e| fault("execution_failed", e.explanation))?;
    Ok(
        json!({"schemaVersion":1,"status":status,"reason":ticks.stopped.map(|(_,s)|s).unwrap_or_else(||if status=="incomplete"{"Input/maxTicks ended before matcher end condition".into()}else{"Selected matcher evaluated".into()}),
        "mode":r.mode,"source":staged.source,"target":staged.actual,"adapter":staged.identity,"ticksExecuted":ticks.executed,"backend":"headless_native","statusMatcher":if selected==0{"original"}else{"override"},
        "adapterInspectWallMs":ticks.inspect_wall_ms,"samplingScope":"Luau gameplay; replay adapter callbacks are excluded from function sampling. VM allocation/GC metrics cover update only.",
        "originalMatcher":matchers[0].report(),"overrideMatcher":if selected==1{Some(matchers[1].report())}else{None},
        "regressionStatus":regression_status,"regressionChecks":regressions.iter().map(Matcher::report).collect::<Vec<_>>(),
        "performance":profile,"memory":staged.runtime.memory_report(),"memoryOptions":r.memory.as_ref().map(|m|json!({"collect":m.collect,"sampleEveryTicks":m.sample_every_ticks,"warmupTicks":m.warmup_ticks,"label":m.label})),
        "limitations":["Headless Luau/Core replay only; does not replay browser/native rendering or external services.","Checkpoint, automatic capture, registry/trace storage and schema migrations are not implemented.","Full GC sampling changes collection scheduling; compare it separately from ordinary playback."]}),
    )
}

/// The request against the reproduction, expected and scenario schemas and
/// its limits; returns the regression checks, each as an invariant.
fn checked_request(r: &Request) -> Phase<Vec<Value>> {
    validate(
        &serde_json::from_str(include_str!("../../../../docs/reproduction.schema.json"))?,
        &r.reproduction,
    )?;
    if !["exact_version", "compatible_version"].contains(&r.mode.as_str()) {
        bail!("Unknown request mode");
    }
    if !(1..=MAX_TICKS).contains(&r.max_ticks) || r.regression_checks.len() > 64 {
        bail!("maxTicks must be 1..100000; at most 64 regression checks");
    }
    if r.reproduction["captureOrigin"]["kind"] != "start" {
        return Ok(ControlFlow::Break(status_report(
            "incomplete",
            "Checkpoint restoration is not implemented; capture from start with explicit inputs",
        )));
    }
    if let Some(e) = &r.expected_override {
        validate(&expected_schema(), e)?;
    }
    let mut checks = Vec::new();
    let mut ids = BTreeSet::new();
    for check in &r.regression_checks {
        let mut c = check.clone();
        if c.get("kind").is_some() {
            bail!("regressionChecks must omit kind; it is always invariant");
        }
        c["kind"] = json!("invariant");
        validate(&expected_schema(), &c)?;
        if !ids.insert(c["id"].as_str().unwrap().to_string()) {
            bail!("Duplicate regression id");
        }
        checks.push(c);
    }
    if let Some(m) = &r.memory
        && (m.sample_every_ticks == 0 || m.label.is_empty() || m.label.len() > 160) {
            bail!("Invalid memory sampling options");
        }
    if hash(r.scenario_schema.as_bytes()) != r.reproduction["scenarioSchema"]["hash"] {
        bail!("Scenario schema hash mismatch; hash exact UTF-8 schema text, preserving whitespace");
    }
    let scenario_schema: Value = serde_json::from_str(&r.scenario_schema)?;
    if scenario_schema["$id"] != r.reproduction["scenarioSchema"]["id"] {
        bail!("Scenario schema id mismatch");
    }
    if scenario_schema["x-unone-version"] != r.reproduction["scenarioSchema"]["version"] {
        bail!("Schema x-unone-version must match scenarioSchema.version");
    }
    validate(&scenario_schema, &r.reproduction["scenario"])?;
    Ok(ControlFlow::Continue(checks))
}

/// The captured inputs from tick 0, complete and valid, and the seed.
fn start_inputs(r: &Request) -> Phase<(Vec<InputFrame>, u64)> {
    let inputs = &r.reproduction["inputs"];
    let start_tick = inputs["startTick"].as_u64().unwrap();
    if start_tick != 0 {
        return Ok(ControlFlow::Break(status_report("incomplete", "Start capture must have startTick 0")));
    }
    let frames: Vec<InputFrame> = serde_json::from_value(inputs["frames"].clone())?;
    if frames.len() > MAX_TICKS as usize {
        return Err(fault("incomplete", "Input limit exceeded"));
    }
    for f in &frames {
        f.validate().map_err(|e| anyhow!(e.explanation))?;
    }
    if frames.is_empty()
        || inputs["completeThroughTick"].as_u64() != Some(frames.len() as u64 - 1)
        || inputs["complete"] != true
        || inputs["truncated"] != false
    {
        return Ok(ControlFlow::Break(status_report(
            "incomplete",
            "Input coverage is missing/inconsistent/truncated; no implicit empty-frame padding",
        )));
    }
    let seed = r.reproduction["seed"]
        .as_str()
        .context("Start replay requires an explicit decimal u64 seed")?
        .parse::<u64>()?;
    Ok(ControlFlow::Continue((frames, seed)))
}

/// The staged snapshot, loaded and with the adapter restored to the capture.
/// The directory is dropped last, after the runtime.
struct Staged {
    runtime: EngineRuntime,
    source: Value,
    actual: Value,
    identity: Value,
    _dir: tempfile::TempDir,
}

/// Stage the project, check its fingerprints against the request, load it
/// and restore the adapter.
fn stage_and_restore(project: &Path, r: &Request, seed: u64) -> Phase<Staged> {
    let (dir, actual) = stage(project).map_err(|e| {
        if e.is::<ReplayFault>() {
            e
        } else {
            fault("execution_failed", e)
        }
    })?;
    if r.target != actual {
        return Ok(ControlFlow::Break(version_mismatch(
            "Explicit target does not match actual staged game/engine/assets fingerprints; run replay fingerprint",
            &r.target,
            &actual,
        )));
    }
    let source = json!({"game":r.reproduction["game"],"engine":r.reproduction["engine"],"assets":{"manifestHash":r.reproduction["assets"]["manifestHash"]}});
    if r.mode == "exact_version" && source != actual {
        return Ok(ControlFlow::Break(version_mismatch(
            "Exact-version game/engine/assets fingerprints differ",
            &source,
            &actual,
        )));
    }
    let mut runtime = match EngineRuntime::load_with_seed_and_save(
        dir.path(),
        seed,
        r.reproduction.get("save").cloned(),
    ) {
        Ok(r) => r,
        Err(e) => return Ok(ControlFlow::Break(status_report("execution_failed", &e.explanation))),
    };
    let identity = match restore_adapter(&mut runtime, r, &source, &actual)? {
        ControlFlow::Continue(identity) => identity,
        ControlFlow::Break(report) => return Ok(ControlFlow::Break(report)),
    };
    Ok(ControlFlow::Continue(Staged { runtime, source, actual, identity, _dir: dir }))
}

/// The adapter's identity once it accepted the versions and restored the
/// scenario completely.
fn restore_adapter(runtime: &mut EngineRuntime, r: &Request, source: &Value, actual: &Value) -> Phase<Value> {
    let identity = runtime
        .replay_adapter_identity()
        .map_err(|e| anyhow!(e.explanation))?;
    if r.mode == "exact_version" && identity != r.reproduction["adapter"] {
        return Ok(ControlFlow::Break(status_report("incompatible", "Adapter identity/version differs")));
    }
    if r.mode == "compatible_version" {
        let compatibility=runtime.replay_adapter_call("compatible",json!({"source":source,"target":actual,"sourceAdapter":r.reproduction["adapter"],"targetAdapter":identity,"scenarioSchema":r.reproduction["scenarioSchema"]})).map_err(|e|fault("execution_failed",e.explanation))?;
        if compatibility != true {
            return Ok(ControlFlow::Break(status_report(
                "incompatible",
                "Adapter did not explicitly accept source/target compatibility",
            )));
        }
    }
    match runtime.replay_adapter_call("restore", r.reproduction.clone()) {
        Ok(v) if v == true => {}
        Ok(_) => {
            return Ok(ControlFlow::Break(status_report(
                "incomplete",
                "Adapter could not completely initialize this scenario",
            )));
        }
        Err(e) => return Ok(ControlFlow::Break(status_report("execution_failed", &e.explanation))),
    }
    Ok(ControlFlow::Continue(identity))
}

/// How the ticks ended: how many ran, the adapter's inspection time, and
/// why they stopped early, if they did.
struct Ticks {
    executed: u64,
    inspect_wall_ms: f64,
    stopped: Option<(&'static str, String)>,
}

/// Tick the captured inputs (at most maxTicks) and feed each tick's adapter
/// evidence to the matchers, until every matcher has ended.
fn run_ticks(runtime: &mut EngineRuntime, r: &Request, frames: &[InputFrame], matchers: &mut [Matcher]) -> Result<Ticks> {
    let mut ticks = 0;
    let mut inspect_wall_ms = 0.0;
    let mut stopped = None;
    for (i, input) in frames.iter().take(r.max_ticks as usize).enumerate() {
        if let Err(e) = runtime.tick_with_input(input) {
            stopped = Some(("execution_failed", e.explanation));
            break;
        }
        ticks += 1;
        let inspection_start = Instant::now();
        let mut evidence = match runtime.replay_adapter_call("inspect", json!({"tick":i})) {
            Ok(v) => v,
            Err(e) => {
                stopped = Some(("execution_failed", e.explanation));
                break;
            }
        };
        inspect_wall_ms += inspection_start.elapsed().as_secs_f64() * 1000.0;
        if let Some(reason) = evidence_problem(&mut evidence)? {
            stopped = Some(("incomplete", reason.into()));
            break;
        }
        for m in matchers.iter_mut() {
            m.update(i as u64, &evidence);
        }
        if let Some(m) = &r.memory
            && ticks % m.sample_every_ticks == 0 {
                runtime
                    .memory_sample(&m.label, m.collect, ticks <= m.warmup_ticks)
                    .map_err(|e| fault("execution_failed", e.explanation))?;
            }
        if matchers.iter().all(|m| m.ended) {
            break;
        }
    }
    Ok(Ticks { executed: ticks, inspect_wall_ms, stopped })
}

/// Normalize one tick's adapter evidence; the reason it cannot be used, if any.
fn evidence_problem(evidence: &mut Value) -> Result<Option<&'static str>> {
    // Portable Luau's empty table maps to {}; accept it only as an empty
    // diagnostics list, never interpret missing/malformed channels as absence.
    if evidence["diagnostics"]
        .as_object()
        .is_some_and(|m| m.is_empty())
    {
        evidence["diagnostics"] = json!([]);
    }
    let evidence_valid = evidence.as_object().is_some_and(|m| m.len() == 2)
        && evidence["invariants"].is_object()
        && evidence["diagnostics"].as_array().is_some_and(|ds| {
            ds.iter().all(|d| {
                d.as_object().is_some_and(|m| m.len() == 2)
                    && ["code", "flag"]
                        .iter()
                        .all(|k| d[*k].as_str().is_some_and(|s| !s.is_empty()))
            })
        });
    if !evidence_valid {
        return Ok(Some("Adapter must return invariants object and diagnostics array of {code,flag}; missing evidence cannot prove absence"));
    }
    if serde_json::to_vec(&evidence)?.len() > 65536 {
        return Ok(Some("Adapter evidence exceeded 64 KiB per tick"));
    }
    Ok(None)
}

fn replay_status(stopped: &Option<(&'static str, String)>, selected: &Matcher) -> &'static str {
    if let Some((s, _)) = stopped {
        s
    } else if !selected.evaluated {
        "incomplete"
    } else if selected.matched {
        "reproduced"
    } else {
        "not_reproduced"
    }
}

fn regression_status(regressions: &[Matcher], stopped: bool) -> &'static str {
    if regressions.is_empty() {
        "not_evaluated"
    } else if regressions.iter().any(|m| m.evaluated && !m.matched) {
        "failed"
    } else if stopped || regressions.iter().any(|m| !m.evaluated) {
        "incomplete"
    } else {
        "passed"
    }
}

struct Matcher {
    expected: Value,
    evaluated: bool,
    ended: bool,
    matched: bool,
    seen: bool,
    actual: Value,
}
impl Matcher {
    fn new(expected: Value) -> Self {
        Self {
            expected,
            evaluated: false,
            ended: false,
            matched: false,
            seen: false,
            actual: Value::Null,
        }
    }
    fn update(&mut self, tick: u64, evidence: &Value) {
        if self.ended {
            return;
        }
        let diagnostics = evidence["diagnostics"].as_array();
        if self.expected["kind"] == "diagnostic" {
            self.seen |= diagnostics.is_some_and(|ds| {
                ds.iter().any(|d| {
                    d["code"] == self.expected["code"] && d["flag"] == self.expected["flag"]
                })
            });
        }
        let end = &self.expected["endCondition"];
        let ended = if end["kind"] == "after_tick" {
            end["tick"].as_u64() == Some(tick)
        } else {
            diagnostics.is_some_and(|ds| ds.iter().any(|d| d["flag"] == end["flag"]))
        };
        if !ended {
            return;
        }
        self.ended = true;
        if self.expected["kind"] == "diagnostic" {
            self.evaluated = true;
            self.matched = self.seen;
            self.actual = json!(self.seen);
        } else if let Some(v) = self.expected["id"]
            .as_str()
            .and_then(|id| evidence["invariants"].get(id))
        {
            self.evaluated = true;
            self.matched = v == &self.expected["expectedValue"];
            self.actual = v.clone();
        }
    }
    fn report(&self) -> Value {
        json!({"expected":self.expected,"evaluated":self.evaluated,"matched":if self.evaluated {Some(self.matched)}else{None},"actual":self.actual,"status":if !self.evaluated{"skipped"}else if self.matched{"pass"}else{"fail"}})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_invariant_is_not_a_pass_and_diagnostics_wait_for_end() {
        let mut m = Matcher::new(
            json!({"kind":"invariant","id":"x","expectedValue":null,"endCondition":{"kind":"after_tick","tick":0}}),
        );
        m.update(0, &json!({}));
        assert!(!m.evaluated);
        let mut m = Matcher::new(
            json!({"kind":"diagnostic","code":"oops","flag":"test","endCondition":{"kind":"after_tick","tick":2}}),
        );
        m.update(0, &json!({"diagnostics":[{"code":"oops","flag":"test"}]}));
        assert!(!m.evaluated);
        m.update(2, &json!({}));
        assert!(m.evaluated && m.matched);
    }
}
