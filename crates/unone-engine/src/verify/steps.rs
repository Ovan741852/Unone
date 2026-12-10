//! The types, assets, tests and performance gates.
use super::*;

pub(super) fn types_step(project_root: &Path, required: bool) -> VerifyStep {
    let types = EngineRuntime::check_with_types(project_root);
    step(
        "types",
        "game check --types",
        resolve_status(types.ok, required),
        match types.value.as_ref() {
            Some(report) if types.ok => format!(
                "entrypoints {:?}, strict_mode {}",
                report.entrypoints, report.strict_mode
            ),
            _ => "the entry script did not pass the Luau contract or type check".to_string(),
        },
        types.diagnostics,
    )
}

pub(super) fn assets_step(project_root: &Path, required: bool) -> VerifyStep {
    let assets = asset::inspect_strict(project_root);
    step(
        "assets",
        "game asset inspect --strict",
        resolve_status(assets.ok, required),
        match assets.value.as_ref() {
            Some(report) => format!(
                "{} declared, {} scene references, ready_for_packaging {}",
                report.assets.len(),
                report.references.len(),
                report.ready_for_packaging
            ),
            None => "asset declarations could not be inspected".to_string(),
        },
        assets.diagnostics,
    )
}

pub(super) fn tests_step(project_root: &Path, paths: &ProjectPaths, required: bool) -> VerifyStep {
    if paths.test_files.is_empty() {
        return step(
            "tests",
            "game test",
            resolve_status(false, required),
            "the project declares no test files",
            vec![tests_missing_diagnostic()],
        );
    }
    let tests = EngineRuntime::run_tests(project_root);
    let suite_passed = tests.value.as_ref().is_some_and(|report| report.passed);
    let summary = match tests.value.as_ref() {
        Some(report) => {
            let passed = report.cases.iter().filter(|case| case.passed).count();
            format!("{passed}/{} deterministic cases passed", report.cases.len())
        }
        None => "the test suite could not run".to_string(),
    };
    let mut diagnostics = tests.diagnostics;
    if let Some(report) = tests.value.as_ref()
        && !report.passed
    {
        let failed_cases = report
            .cases
            .iter()
            .filter(|case| !case.passed)
            .map(|case| {
                serde_json::json!({
                    "name": &case.name,
                    "failures": &case.failures,
                })
            })
            .collect::<Vec<_>>();
        let mut diagnostic = Diagnostic::error(
            "TEST_ASSERTIONS_FAILED",
            "A deterministic test assertion failed",
            "The test runner completed, but one or more declared assertions did not match the observed world. Fix the assertion or the game behavior before activation.",
        );
        diagnostic.facts = serde_json::json!({ "failed_cases": failed_cases });
        diagnostics.push(diagnostic);
    }
    step(
        "tests",
        "game test",
        resolve_status(tests.ok && suite_passed, required),
        summary,
        diagnostics,
    )
}

/// The project's performance targets against a measured run (the run `game
/// perf` makes, driven by `performance.input_sequence` when declared). Not
/// applicable until the project declares targets: the engine does not guess
/// what fast enough is.
pub(super) fn performance_step(project_root: &Path, paths: &ProjectPaths, targets: Option<&PerformanceTargets>, required: bool) -> VerifyStep {
    let Some(targets) = targets else {
        return step("performance", "game perf", StepStatus::NotApplicable,
            "no performance targets declared; declare performance in project.unone.json to have them checked", Vec::new());
    };
    let frames = targets.frames.map_or(DEFAULT_MEASURED_FRAMES, |frames| frames.get());
    let command = match &targets.input_sequence {
        Some(path) => format!("game perf --frames {frames} --input-sequence {path}"),
        None => format!("game perf --frames {frames}"),
    };
    let failed = |summary: &str, diagnostics: Vec<Diagnostic>| step("performance", &command, resolve_status(false, required), summary, diagnostics);
    let mut runtime = match EngineRuntime::load_with_seed(project_root, 42) {
        Ok(runtime) => runtime,
        Err(diagnostic) => return failed("the project could not load to be measured", vec![*diagnostic]),
    };
    runtime.measure_serialization(true);
    let run = match &targets.input_sequence {
        Some(path) => {
            let file = paths.root.join(path);
            let sequence = fs::read_to_string(&file).map_err(|error| error.to_string()).and_then(|text| {
                serde_json::from_str::<Vec<InputFrame>>(&text).map_err(|error| error.to_string())
            });
            match sequence {
                Ok(sequence) => runtime.run_with_input_sequence(frames, 42, &sequence),
                Err(error) => return failed("the measured input sequence could not be read", vec![Diagnostic::error(
                    "INPUT_SEQUENCE_INVALID",
                    "performance.input_sequence is not a readable JSON array of input frames",
                    format!("{}: {error}", file.display()),
                )]),
            }
        }
        None => runtime.run(frames, 42),
    };
    let Some(report) = run.value.as_ref() else {
        return failed("the measured run did not complete", run.diagnostics);
    };
    let review = runtime.performance_review(&report.performance, PerformanceReview::Measure);
    let missed = crate::performance_targets_missed(&review);
    let performance = &report.performance;
    let summary = format!(
        "{}: p95 {:.3} ms over {} frames, heap {} bytes ({} build)",
        if missed { "a target was missed" } else { "within the declared targets" },
        performance.p95_frame_ms, performance.frames, performance.luau_memory_bytes, performance.profile
    );
    step("performance", &command, resolve_status(!missed, required), summary, review)
}

fn tests_missing_diagnostic() -> Diagnostic {
    let mut diagnostic = Diagnostic {
        code: "TESTS_NOT_CONFIGURED".to_string(),
        severity: DiagnosticSeverity::Error,
        summary: "The project declares no test files".to_string(),
        explanation: "verify requires replayable deterministic tests; without tests there is no basis for a passing result.".to_string(),
        facts: serde_json::json!({}),
        likely_causes: Vec::new(),
        suggested_actions: Vec::new(),
        source: None,
    };
    diagnostic.suggested_actions.push(ActionSuggestion {
        action: "add_test_files".to_string(),
        description: "Add .test.json files to test_files in project.unone.json.".to_string(),
        command: Some("game project inspect --json".to_string()),
    });
    diagnostic
}
