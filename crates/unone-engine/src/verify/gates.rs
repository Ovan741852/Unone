//! The gates, in the default run order: types, assets, layout, tests and
//! performance. Each runs one existing operation and reports one step.
use super::*;
use crate::{layout::LayoutReport, project::UiPreviewSpec};

pub(super) fn types_step(project_root: &Path, required: bool) -> VerifyStep {
    let types = EngineRuntime::check_with_types(project_root);
    step(
        "types",
        "game check --types",
        resolve_status(types.ok, required),
        match types.value.as_ref() {
            Some(report) if types.ok => format!("entrypoints {:?}, strict_mode {}", report.entrypoints, report.strict_mode),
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

/// Run the project to a screen and check the layout it publishes.
pub(super) fn layout_step(project_root: &Path, preview: Option<&UiPreviewSpec>, root: &Path, required: bool) -> VerifyStep {
    let name = match preview {
        Some(preview) => format!("layout:{}", preview.name),
        None => "layout".to_string(),
    };
    let frames = preview.map(|preview| preview.frames).unwrap_or(1);
    let seed = preview.map(|preview| preview.seed).unwrap_or(42);
    let save_fixture = preview.and_then(|preview| preview.save_fixture.as_deref());
    let command = preview_command(preview, frames, seed);
    let command = command.as_str();
    let failed = |summary: &str, diagnostics: Vec<Diagnostic>| step(&name, command, resolve_status(false, required), summary, diagnostics);
    let sequence = match read_input_sequence(preview, root) {
        Ok(sequence) => sequence,
        Err(diagnostic) => return failed("the declared input sequence could not be read", vec![*diagnostic]),
    };
    let mut runtime = match EngineRuntime::load_ui_preview(project_root, seed, save_fixture) {
        Ok(runtime) => runtime,
        Err(diagnostic) => return failed("the project could not be loaded to draw its screen", vec![*diagnostic]),
    };
    let run = if sequence.is_empty() { runtime.run(frames, seed) } else { runtime.run_with_input_sequence(frames, seed, &sequence) };
    if !run.ok {
        return failed("the project could not reach this screen", run.diagnostics);
    }
    let Some(tree) = runtime.observe().presented_ui() else {
        return step(&name, command, StepStatus::NotApplicable, "the game publishes no UI tree", Vec::new());
    };
    let mut report = layout::inspect(&tree, layout::DEFAULT_LAYOUT_COLS, layout::DEFAULT_LAYOUT_ROWS);
    if let Err(diagnostic) = apply_preview_overlap_policy(preview, root, &mut report) {
        return failed("the declared art overlap policy could not be applied", vec![*diagnostic]);
    }
    step(&name, command, resolve_status(report.readable, required), findings_summary(&report), finding_diagnostics(&report))
}

/// The command that reruns this gate on its own.
fn preview_command(preview: Option<&UiPreviewSpec>, frames: u64, seed: u64) -> String {
    let policy_arg =
        preview.and_then(|preview| preview.overlap_policy.as_deref()).map(|path| format!(" --overlap-policy {path}")).unwrap_or_default();
    let fixture_arg =
        preview.and_then(|preview| preview.save_fixture.as_deref()).map(|path| format!(" --save-fixture {path:?}")).unwrap_or_default();
    match preview.and_then(|preview| preview.input_sequence.as_deref()) {
        Some(sequence) => {
            format!("game ui preview --strict --frames {frames} --seed {seed} --input-sequence {sequence}{policy_arg}{fixture_arg}")
        }
        None => format!("game ui preview --strict --frames {frames} --seed {seed}{policy_arg}{fixture_arg}"),
    }
}

/// The input sequence the preview declares; empty when it declares none.
fn read_input_sequence(preview: Option<&UiPreviewSpec>, root: &Path) -> Result<Vec<InputFrame>, Box<Diagnostic>> {
    let Some(path) = preview.and_then(|preview| preview.input_sequence.as_deref()) else {
        return Ok(Vec::new());
    };
    std::fs::read_to_string(root.join(path))
        .map_err(|error| error.to_string())
        .and_then(|text| serde_json::from_str::<Vec<InputFrame>>(&text).map_err(|error| error.to_string()))
        .map_err(|error| {
            Box::new(Diagnostic::error(
                "INPUT_SEQUENCE_INVALID",
                "Could not read the input sequence declared by ui_previews",
                format!("{path}: {error}"),
            ))
        })
}

/// Applies the art overlap policy the preview declares, if any.
fn apply_preview_overlap_policy(preview: Option<&UiPreviewSpec>, root: &Path, report: &mut LayoutReport) -> Result<(), Box<Diagnostic>> {
    let Some(path) = preview.and_then(|preview| preview.overlap_policy.as_deref()) else {
        return Ok(());
    };
    std::fs::read_to_string(root.join(path))
        .map_err(|error| error.to_string())
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).map_err(|error| error.to_string()))
        .and_then(|policy| layout::apply_overlap_policy(report, &policy))
        .map_err(|error| {
            Box::new(Diagnostic::error(
                "UI_OVERLAP_POLICY_INVALID",
                "Could not apply the layout overlap policy declared for this preview",
                format!("{path}: {error}"),
            ))
        })
}

/// One diagnostic per layout finding, each saying how to resolve it.
fn finding_diagnostics(report: &LayoutReport) -> Vec<Diagnostic> {
    report
        .findings
        .iter()
        .map(|finding| {
            let mut diagnostic = Diagnostic::error(finding.code.clone(), "UI layout has structural problems", finding.detail.clone());
            diagnostic.facts = serde_json::json!({"nodes": finding.nodes});
            diagnostic.suggested_actions.push(ActionSuggestion {
                action: "resolve_layout_finding".to_string(),
                description: finding.resolution.clone(),
                command: Some("game ui preview --strict".to_string()),
            });
            diagnostic
        })
        .collect()
}

/// How many findings, and the nodes of the screen.
///
/// Name the nodes, not just how many. Two declared screens that report the
/// same node list are almost certainly the same screen reached twice, which is
/// a gate that proves nothing — but "almost certainly" is a judgement, so this
/// reports the fact and leaves the call to the reader.
fn findings_summary(report: &LayoutReport) -> String {
    format!("{} findings; nodes: {}", report.findings.len(), report.nodes.iter().map(|node| node.id.clone()).collect::<Vec<_>>().join(", "))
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
            let shared = match report.failures.first() {
                Some(most) if most.count > 1 => {
                    format!("; {} of the {} that failed share one failure", most.count, report.cases.len() - passed)
                }
                _ => String::new(),
            };
            format!("{passed}/{} deterministic cases passed{shared}", report.cases.len())
        }
        None => "the test suite could not run".to_string(),
    };
    let mut diagnostics = tests.diagnostics;
    if let Some(report) = tests.value.as_ref()
        && !report.passed
    {
        let mut diagnostic = Diagnostic::error(
            "TEST_ASSERTIONS_FAILED",
            "A deterministic test assertion failed",
            "The test runner completed, but one or more cases did not load, did not run or did not see what they assert. facts.failures lists each distinct failure once with the cases that share it, the most common first: start there. Fix the assertion or the game behavior before activation.",
        );
        diagnostic.facts = serde_json::json!({ "failures": report.failures });
        diagnostics.push(diagnostic);
    }
    step("tests", "game test", resolve_status(tests.ok && suite_passed, required), summary, diagnostics)
}

fn tests_missing_diagnostic() -> Diagnostic {
    let mut diagnostic = Diagnostic {
        code: "TESTS_NOT_CONFIGURED".to_string(),
        severity: DiagnosticSeverity::Error,
        summary: "The project declares no test files".to_string(),
        explanation: "verify and project prepare need at least one deterministic test. Add a .test.json file and list it in test_files in project.unone.json. `game schema test` prints its format; `game project init --name <name>` in an empty directory writes two examples.".to_string(),
        facts: serde_json::json!({}),
        likely_causes: Vec::new(),
        suggested_actions: Vec::new(),
        source: None,
    };
    diagnostic.suggested_actions.push(ActionSuggestion {
        action: "add_test_files".to_string(),
        description: "Read the test file format, write one and list it in test_files in project.unone.json.".to_string(),
        command: Some("game schema test".to_string()),
    });
    diagnostic
}

/// The project's performance targets against a measured run (the run `game
/// perf` makes, driven by `performance.input_sequence` when declared). Not
/// applicable until the project declares targets: the engine does not guess
/// what fast enough is.
pub(super) fn performance_step(
    project_root: &Path,
    paths: &ProjectPaths,
    targets: Option<&PerformanceTargets>,
    required: bool,
) -> VerifyStep {
    let Some(targets) = targets else {
        return step(
            "performance",
            "game perf",
            StepStatus::NotApplicable,
            "no performance targets declared; declare performance in project.unone.json to have them checked",
            Vec::new(),
        );
    };
    let frames = targets.frames.map_or(DEFAULT_MEASURED_FRAMES, |frames| frames.get());
    let command = match &targets.input_sequence {
        Some(path) => format!("game perf --frames {frames} --input-sequence {path}"),
        None => format!("game perf --frames {frames}"),
    };
    let failed =
        |summary: &str, diagnostics: Vec<Diagnostic>| step("performance", &command, resolve_status(false, required), summary, diagnostics);
    let mut runtime = match EngineRuntime::load_with_seed(project_root, 42) {
        Ok(runtime) => runtime,
        Err(diagnostic) => return failed("the project could not load to be measured", vec![*diagnostic]),
    };
    runtime.measure_serialization(true);
    let run = match &targets.input_sequence {
        Some(path) => match read_measured_input_sequence(paths, path) {
            Ok(sequence) => runtime.run_with_input_sequence(frames, 42, &sequence),
            Err(diagnostic) => return failed("the measured input sequence could not be read", vec![*diagnostic]),
        },
        None => runtime.run(frames, 42),
    };
    let Some(report) = run.value.as_ref() else {
        return failed("the measured run did not complete", run.diagnostics);
    };
    let review = runtime.performance_review(&report.performance, PerformanceReview::Measure);
    let missed = crate::performance_targets_missed(&review);
    let performance = &report.performance;
    let ui = performance
        .presentation
        .as_ref()
        .and_then(|presentation| presentation.ui.nodes_unchanged_per_tick)
        .map_or(String::new(), |unchanged| format!(", {unchanged:.1} unchanged UI nodes a frame"));
    let summary = format!(
        "{}: p95 {:.3} ms over {} frames, heap {} bytes{ui} ({} build)",
        if missed { "a target was missed" } else { "within the declared targets" },
        performance.p95_frame_ms,
        performance.frames,
        performance.luau_memory_bytes,
        performance.profile
    );
    step("performance", &command, resolve_status(!missed, required), summary, review)
}

/// The input frames at `performance.input_sequence`, or why they cannot be read.
fn read_measured_input_sequence(paths: &ProjectPaths, path: &str) -> Result<Vec<InputFrame>, Box<Diagnostic>> {
    let file = paths.root.join(path);
    fs::read_to_string(&file)
        .map_err(|error| error.to_string())
        .and_then(|text| serde_json::from_str::<Vec<InputFrame>>(&text).map_err(|error| error.to_string()))
        .map_err(|error| {
            Box::new(Diagnostic::error(
                "INPUT_SEQUENCE_INVALID",
                "performance.input_sequence is not a readable JSON array of input frames",
                format!("{}: {error}", file.display()),
            ))
        })
}
