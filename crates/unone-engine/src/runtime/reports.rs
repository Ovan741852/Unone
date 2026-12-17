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
    /// The distinct failures, the one most cases share first: one broken
    /// thing often fails hundreds of cases, which read as hundreds of
    /// problems one case at a time.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failures: Vec<TestFailure>,
    pub cases: Vec<TestCaseReport>,
}

/// One failure text and every case that reported it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct TestFailure {
    pub failure: String,
    pub count: usize,
    pub cases: Vec<String>,
}

impl TestSuiteReport {
    pub fn new(project: String, cases: Vec<TestCaseReport>) -> Self {
        let mut failures: Vec<TestFailure> = Vec::new();
        let mut places = std::collections::HashMap::new();
        for case in cases.iter().filter(|case| !case.passed) {
            for failure in &case.failures {
                let place = *places.entry(failure.as_str()).or_insert_with(|| {
                    failures.push(TestFailure { failure: failure.clone(), count: 0, cases: Vec::new() });
                    failures.len() - 1
                });
                // A case may report the same text twice; it is one case.
                if failures[place].cases.last() != Some(&case.name) {
                    failures[place].cases.push(case.name.clone());
                    failures[place].count += 1;
                }
            }
        }
        // Stable: failures as common as each other stay in the project's order.
        failures.sort_by_key(|failure| std::cmp::Reverse(failure.count));
        Self { project, passed: cases.iter().all(|case| case.passed), failures, cases }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct TraceEvent {
    pub frame: u64,
    pub event: String,
    pub details: serde_json::Value,
}
