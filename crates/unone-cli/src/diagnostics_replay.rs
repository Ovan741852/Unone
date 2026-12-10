//! Headless replay orchestration. Fresh process + immutable staged inputs; no gameplay rules.
//!
//! `replay scenario` checks the request and runs it in a worker process
//! (isolated.rs) under its deadline. The worker (`replay scenario-worker`)
//! stages a private snapshot of the project (snapshot.rs), then restores the
//! adapter and ticks the captured inputs (execute.rs).
mod execute;
mod isolated;
mod snapshot;

use anyhow::{Result, bail};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs, io::Read, path::Path, time::Duration};
use unone_engine::{Diagnostic, EngineResult};

use execute::execute;
use isolated::isolated;
use snapshot::stage;

const MAX_JSON: u64 = 8 * 1024 * 1024;
const MAX_TICKS: u64 = 100_000;
#[derive(Debug)]
struct ReplayFault {
    status: &'static str,
    detail: String,
}
impl std::fmt::Display for ReplayFault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.detail.fmt(f)
    }
}
impl std::error::Error for ReplayFault {}
fn fault(status: &'static str, detail: impl ToString) -> anyhow::Error {
    ReplayFault {
        status,
        detail: detail.to_string(),
    }
    .into()
}
fn outcome(value: Value) -> EngineResult<Value> {
    let complete = matches!(
        value["status"].as_str(),
        Some("reproduced" | "not_reproduced")
    ) && matches!(
        value["regressionStatus"].as_str(),
        Some("passed" | "not_evaluated")
    );
    let mut report = EngineResult::success(value);
    if !complete {
        report.ok = false;
        report.diagnostics.push(Diagnostic::error(
            "REPLAY_GATE_NOT_PASSED",
            "Replay or regression evaluation did not complete successfully",
            report.value.as_ref().unwrap()["reason"]
                .as_str()
                .unwrap_or("Inspect status and regressionStatus"),
        ));
    }
    report
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    reproduction: Value,
    target: Value,
    scenario_schema: String,
    mode: String,
    #[serde(default)]
    expected_override: Option<Value>,
    #[serde(default)]
    regression_checks: Vec<Value>,
    max_ticks: u64,
    timeout_ms: u64,
    #[serde(default)]
    memory: Option<MemoryOptions>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct MemoryOptions {
    sample_every_ticks: u64,
    warmup_ticks: u64,
    collect: bool,
    label: String,
}

fn failure(error: impl std::fmt::Display) -> EngineResult<Value> {
    EngineResult::failure(Diagnostic::error(
        "REPLAY_REQUEST_FAILED",
        "Cannot run diagnostic replay",
        error.to_string(),
    ))
}
/// A replay report that ends with `status` for `reason`, its regression
/// not evaluated.
fn status_report(status: &str, reason: &str) -> Value {
    json!({"schemaVersion":1,"status":status,"reason":reason,"regressionStatus":"not_evaluated",
        "mode":null,"source":null,"target":null,"adapter":null,"ticksExecuted":null,"backend":"headless_native",
        "statusMatcher":null,"originalMatcher":null,"overrideMatcher":null,"regressionChecks":[],
        "performance":null,"memory":null,"memoryOptions":null,"adapterInspectWallMs":null,"samplingScope":null,"limitations":[]})
}
fn version_mismatch(reason: &str, expected: &Value, actual: &Value) -> Value {
    let fields = [
        "/game/id",
        "/game/revision",
        "/game/scriptHash",
        "/engine/version",
        "/engine/coreRevision",
        "/assets/manifestHash",
    ];
    let differences: Vec<_> = fields
        .into_iter()
        .filter(|p| expected.pointer(p) != actual.pointer(p))
        .map(|p| json!({"path":p,"expected":expected.pointer(p),"actual":actual.pointer(p)}))
        .collect();
    let mut report = status_report("incompatible", reason);
    report["fingerprintDifferences"] = json!(differences);
    report["actualTarget"] = actual.clone();
    report
}
fn read_json(path: &Path) -> Result<Value> {
    Ok(serde_json::from_slice(&read_bytes(path)?)?)
}
fn read_bytes(path: &Path) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(MAX_JSON + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_JSON {
        bail!("JSON exceeds 8 MiB");
    }
    Ok(bytes)
}
fn hash(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}
fn file_hash(path: &Path) -> Result<String> {
    let mut f = fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = [0; 65536];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(format!("sha256:{:x}", h.finalize()))
}
pub fn fingerprint_result(project: &Path) -> EngineResult<Value> {
    match stage(project) {
        Ok((_, v)) => EngineResult::success(v),
        Err(e) => failure(e),
    }
}
pub fn describe() -> Value {
    json!({"schemaVersion":1,"guide":include_str!("../../../docs/diagnostics-replay.md"),
        "reproductionSchema":serde_json::from_str::<Value>(include_str!("../../../docs/reproduction.schema.json")).unwrap(),
        "resultSchema":serde_json::from_str::<Value>(include_str!("../../../docs/replay-result.schema.json")).unwrap(),
        "adapterExample":include_str!("../../../docs/fixtures/diagnostics/project/main.luau")})
}
pub fn run(project: &Path, path: &Path) -> EngineResult<Value> {
    match isolated(project, path) {
        Ok(v) => outcome(v),
        Err(e) => failure(e),
    }
}
pub fn worker(project: &Path, path: &Path, timeout_ms: u64) -> EngineResult<Value> {
    let (done, wait) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        if matches!(
            wait.recv_timeout(Duration::from_millis(timeout_ms.clamp(1, 60000))),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout)
        ) {
            std::process::exit(124);
        }
    });
    let output = (|| -> Result<Value> {
        let raw = read_json(path)?;
        let request: Request = serde_json::from_value(raw)?;
        execute(project, &request)
    })();
    // Validation errors are data, so even invalid captures get an explicit status.
    let report = outcome(output.unwrap_or_else(|e| {
        let status = e
            .downcast_ref::<ReplayFault>()
            .map(|e| e.status)
            .unwrap_or_else(|| {
                if e.chain().any(|cause| cause.is::<std::io::Error>()) {
                    "execution_failed"
                } else {
                    "incompatible"
                }
            });
        status_report(status, &e.to_string())
    }));
    let _ = done.send(());
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn canonical_vector() {
        let m = json!({"schemaVersion":1,"files":[{"path":"scripts/main.luau","sha256":"a".repeat(64)}],"entrypoints":["scripts/main.luau"]});
        assert_eq!(
            hash(&serde_json::to_vec(&m).unwrap()),
            "sha256:36e88d88ca2f8a23bee1a9e696bb48a03043ff111ce43a38f8a06d2586a1a560"
        );
    }
}
