//! What a runtime reports to hosts: check, run and test results, and the
//! trace events a script records.

use serde::Serialize;

use crate::{performance::PerformanceReport, world::WorldSnapshot};

#[derive(Debug, Clone, Serialize)]
pub struct CheckReport {
    pub project: String,
    pub script: String,
    pub strict_mode: bool,
    pub entrypoints: Vec<String>,
    pub type_check: Option<TypeCheckReport>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TypeCheckReport {
    pub tool: String,
    pub files: Vec<String>,
    pub passed: bool,
    pub output: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct RunReport {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jobs: Option<serde_json::Value>,
    pub project: String,
    pub seed: u64,
    pub status: String,
    pub frames: u64,
    pub observation_digest: String,
    pub world: WorldSnapshot,
    pub save_payload: Option<serde_json::Value>,
    pub trace: Vec<TraceEvent>,
    /// Where the time went. Wall clock, so it is not part of the digest.
    pub performance: PerformanceReport,
}

#[derive(Debug, Clone, Serialize, serde::Deserialize)]
pub struct TestCaseReport {
    pub name: String,
    /// The test file, relative to the project root.
    #[serde(default)]
    pub path: String,
    pub passed: bool,
    pub frames: u64,
    pub observation_digest: Option<String>,
    pub save_payload: Option<serde_json::Value>,
    pub failures: Vec<String>,
    /// Wall-clock milliseconds the case took, loading included; not part of any digest.
    #[serde(default)]
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, Serialize, serde::Deserialize)]
pub struct TestSuiteReport {
    pub project: String,
    pub passed: bool,
    pub cases: Vec<TestCaseReport>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TraceEvent {
    pub frame: u64,
    pub event: String,
    pub details: serde_json::Value,
}
