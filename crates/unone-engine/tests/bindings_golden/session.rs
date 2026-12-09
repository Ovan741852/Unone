//! Runtimes that run the driver, one tick per call, restored after each.
use super::*;

/// What the driver rendered for one call or member read.
pub(super) struct DriverResult {
    pub(super) ok: bool,
    pub(super) ret: String,
    pub(super) err: String,
    pub(super) errtype: String,
    pub(super) log: Vec<String>,
}

impl DriverResult {
    pub(super) fn read(value: &serde_json::Value) -> Self {
        let text = |key: &str| value[key].as_str().unwrap_or_default().to_string();
        let log = text("log");
        DriverResult {
            ok: value["ok"].as_bool().expect("driver outcome has ok"),
            ret: text("ret"),
            err: text("err"),
            errtype: text("errtype"),
            log: if log.is_empty() { Vec::new() } else { log.split('\n').map(str::to_string).collect() },
        }
    }
}

/// What one request did.
pub(super) struct Outcome {
    /// None when no tick could report it.
    pub(super) result: Option<DriverResult>,
    pub(super) digest: Option<String>,
    /// The save payload, when the call left one.
    pub(super) save: Option<String>,
    /// Trace events (api.log) the call recorded.
    pub(super) trace: Vec<String>,
    pub(super) tick_error: Option<String>,
    pub(super) rollback_blocked: bool,
}

pub(super) fn systems(context: Context) -> BTreeMap<String, bool> {
    search_systems("")
        .into_iter()
        .filter(|system| system.optional)
        .map(|system| (system.id, context != Context::Off && system.compiled))
        .collect()
}

/// The plan module the driver requires: its context and requests.
pub(super) fn plan_source(context: Context, inventory: bool, requests: &[Request]) -> String {
    let mut source = format!("return {{\n\tcontext = {},\n\tinventory = {inventory},\n\trequests = {{\n", lua_string(context.label()));
    for request in requests {
        source.push_str(&format!("\t\t{},\n", request.lua()));
    }
    source.push_str("\t},\n}\n");
    source
}

pub(super) fn load(context: Context, inventory: bool, requests: &[Request]) -> EngineRuntime {
    EngineRuntime::load_source_project(SourceProject {
        config: ProjectConfig {
            name: "bindings-golden".into(),
            entry_script: "main.luau".into(),
            systems: systems(context),
            ..ProjectConfig::default()
        },
        source: DRIVER.into(),
        script_modules: BTreeMap::from([("plan.luau".to_string(), plan_source(context, inventory, requests))]),
        seed: 42,
        ..SourceProject::default()
    })
    .unwrap_or_else(|diagnostic| panic!("golden driver failed to load: {}: {}", diagnostic.code, diagnostic.explanation))
}

/// What the walk in `Game.start` found.
pub(super) struct Inventory {
    pub(super) functions: Vec<String>,
    pub(super) namespaces: Vec<serde_json::Value>,
    pub(super) cases: Vec<String>,
}

pub(super) fn list(value: &serde_json::Value) -> Vec<serde_json::Value> {
    // An empty Luau table may cross as {}.
    value.as_array().cloned().unwrap_or_default()
}

pub(super) fn inventory(context: Context) -> Inventory {
    let runtime = load(context, true, &[]);
    let found = runtime.semantic_observations().remove("golden_inventory").expect("the driver publishes its inventory");
    let strings = |key: &str| list(&found[key]).iter().map(|value| value.as_str().unwrap().to_string()).collect();
    Inventory { functions: strings("functions"), namespaces: list(&found["namespaces"]), cases: strings("cases") }
}

/// One context's runtime running a planned list of requests, each from the
/// same checkpoint.
pub(super) struct Session {
    pub(super) context: Context,
    pub(super) runtime: EngineRuntime,
    pub(super) checkpoint: Checkpoint,
    pub(super) baseline: String,
    /// The requests the driver runs after its leading no-op, and the next one.
    pub(super) plan: Vec<Request>,
    pub(super) next: usize,
    pub(super) trace_seen: usize,
}

impl Session {
    pub(super) fn open(context: Context, requests: &[Request]) -> Session {
        let mut plan = vec![Request::Noop];
        plan.extend_from_slice(requests);
        let runtime = load(context, false, &plan);
        let checkpoint = runtime.checkpoint().unwrap_or_else(|diagnostic| panic!("checkpoint after start: {}", diagnostic.explanation));
        let mut session = Session { context, runtime, checkpoint, baseline: String::new(), plan, next: 0, trace_seen: 0 };
        let noop = session.exchange(&Request::Noop);
        assert!(noop.save.is_none() && noop.trace.is_empty() && noop.result.is_some_and(|result| result.ok), "a no-op tick does nothing");
        session.baseline = noop.digest.expect("a no-op tick succeeds");
        session
    }

    /// Run `requests` from the checkpoint, one at a time.
    pub(super) fn run(context: Context, requests: &[Request]) -> (String, Vec<Outcome>) {
        let mut session = Session::open(context, requests);
        let baseline = session.baseline.clone();
        let outcomes = requests.iter().map(|request| session.exchange(request)).collect();
        (baseline, outcomes)
    }

    /// Trace events recorded since the last look; the trace is host history
    /// that a restore keeps.
    pub(super) fn new_trace(&mut self) -> Vec<String> {
        let report = self.runtime.run(0, 42).value.expect("a zero-frame run reports");
        let events: Vec<String> = report.trace[self.trace_seen.min(report.trace.len())..]
            .iter()
            .map(|event| format!("{}@{} {}", event.event, event.frame, event.details))
            .collect();
        self.trace_seen = report.trace.len();
        events
    }

    /// Run the next planned request (which must be `request`) and read back
    /// what it did.
    pub(super) fn exchange(&mut self, request: &Request) -> Outcome {
        assert_eq!(self.plan.get(self.next), Some(request), "requests run in plan order");
        self.next += 1;
        let tick = self.runtime.tick();
        let mut outcome = Outcome { result: None, digest: None, save: None, trace: Vec::new(), tick_error: None, rollback_blocked: false };
        match &tick {
            Ok(snapshot) => outcome.digest = Some(observation_digest(snapshot).unwrap()),
            Err(diagnostic) => outcome.tick_error = Some(format!("{}: {}", diagnostic.code, diagnostic.explanation)),
        }
        outcome.save = self.runtime.save_payload().map(|payload| serde_json::to_string(&payload).unwrap());
        outcome.trace = self.new_trace();
        let mut fresh = tick.is_err();
        if !fresh && self.runtime.restore(&self.checkpoint).is_err() {
            outcome.rollback_blocked = true;
            fresh = true;
        }
        // The report tick publishes what the driver rendered (and records no
        // trace: the driver only sets an observation).
        if self.runtime.tick().is_ok() {
            outcome.result = self.runtime.semantic_observations().get("golden").map(DriverResult::read);
        }
        if fresh || self.runtime.restore(&self.checkpoint).is_err() {
            self.reopen();
        }
        outcome
    }

    /// A fresh runtime for the rest of the plan.
    pub(super) fn reopen(&mut self) {
        let rest = self.plan[self.next..].to_vec();
        let mut fresh = Session::open(self.context, &rest);
        assert_eq!(fresh.baseline, self.baseline, "a fresh {:?} runtime must start where the last one did", self.context);
        // The fresh plan holds only the rest; keep counting in this one's.
        fresh.plan = self.plan.clone();
        fresh.next = self.next;
        *self = fresh;
    }
}
