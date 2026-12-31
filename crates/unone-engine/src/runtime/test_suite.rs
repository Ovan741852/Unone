//! `game test`: every test file is one deterministic case. A run may take only
//! some of them (by name or path, or one shard of them); a case that cannot load
//! or run fails on its own instead of ending the suite.
use std::{
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
    time::Instant,
};

use serde::{Deserialize, Serialize};

use super::{EngineRuntime, TestCaseReport, TestSuiteReport, require_replayable};
use crate::{
    diagnostics::{ActionSuggestion, Diagnostic, EngineResult},
    project::{InputFrame, ProjectConfig, TestSpec},
    project_paths::ProjectPaths,
    world::WorldSnapshot,
};

mod assertions;
use assertions::{evaluate_assertion, json_difference};

/// Which of the project's tests a run takes. The default takes them all.
#[derive(Debug, Clone, Default)]
pub struct TestSelection {
    /// Keep tests whose name or project-relative path contains any of these.
    pub filters: Vec<String>,
    /// Keep the tests at exactly these project-relative paths.
    pub files: Vec<String>,
    /// `(k, n)`, k counted from 1: of the tests kept, every n-th from the k-th.
    pub shard: Option<(usize, usize)>,
    /// Run each kept test rolled back this many ticks before every tick and
    /// compare it with the straight run (docs/rollback.md).
    pub rollback: Option<u32>,
}

impl TestSelection {
    fn narrows(&self) -> bool {
        !self.filters.is_empty() || !self.files.is_empty()
    }
}

/// A test a selection keeps, in the project's order.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SelectedTest {
    /// The test file, relative to the project root.
    pub path: String,
    pub name: String,
    pub frames: u64,
}

struct Case {
    path: String,
    spec: TestSpec,
}

impl EngineRuntime {
    pub fn run_tests(project_root: impl AsRef<Path>) -> EngineResult<TestSuiteReport> {
        run_tests(project_root.as_ref(), &TestSelection::default())
    }

    pub fn run_tests_with(project_root: impl AsRef<Path>, selection: &TestSelection) -> EngineResult<TestSuiteReport> {
        run_tests(project_root.as_ref(), selection)
    }

    /// The tests a selection keeps, checked as a run checks them, without running any.
    pub fn list_tests(project_root: impl AsRef<Path>, selection: &TestSelection) -> EngineResult<Vec<SelectedTest>> {
        list_tests(project_root.as_ref(), selection)
    }
}

fn list_tests(project_root: &Path, selection: &TestSelection) -> EngineResult<Vec<SelectedTest>> {
    match selected_cases(project_root, selection) {
        Ok((_, _, cases)) => EngineResult::success(
            cases.into_iter().map(|case| SelectedTest { path: case.path, name: case.spec.name, frames: case.spec.frames }).collect(),
        ),
        Err(diagnostic) => EngineResult::failure(*diagnostic),
    }
}

fn run_tests(project_root: &Path, selection: &TestSelection) -> EngineResult<TestSuiteReport> {
    let (config, root, cases) = match selected_cases(project_root, selection) {
        Ok(value) => value,
        Err(diagnostic) => return EngineResult::failure(*diagnostic),
    };
    let mut diagnostics = Vec::new();
    let cases: Vec<TestCaseReport> = cases
        .into_iter()
        .map(|case| match selection.rollback {
            Some(rollback) => run_rollback_case(&root, case, rollback, &mut diagnostics),
            None => run_case(&root, case, &mut diagnostics),
        })
        .collect();
    let mut result = EngineResult::success(TestSuiteReport::new(config.name, cases));
    result.diagnostics = test_suite_diagnostics(diagnostics);
    result
}

/// What a suite's cases reported, as the suite reports it wherever they ran: why
/// a case could not load or run (each once, though many cases fail alike), then
/// one warning of a kind: every undeclared shader look, and the input actions of
/// the case that saw the most.
pub fn test_suite_diagnostics(diagnostics: Vec<Diagnostic>) -> Vec<Diagnostic> {
    let (errors, warnings): (Vec<Diagnostic>, Vec<Diagnostic>) = diagnostics.into_iter().partition(crate::input_actions::is_error);
    let mut suite: Vec<Diagnostic> = Vec::new();
    for error in errors {
        if !suite.iter().any(|seen| seen.code == error.code && seen.explanation == error.explanation) {
            suite.push(error);
        }
    }
    let (looks, warnings) = warnings.into_iter().partition(super::shader_looks::is_warning);
    suite.extend(super::shader_looks::suite_warning(looks));
    suite.extend(crate::input_actions::suite_warning(warnings));
    suite
}

/// Every test file read and checked (a bad one fails the run before anything
/// runs), then those the selection keeps.
fn selected_cases(project_root: &Path, selection: &TestSelection) -> Result<(ProjectConfig, PathBuf, Vec<Case>), Box<Diagnostic>> {
    let (config, paths) = ProjectPaths::discover(project_root)?;
    if paths.test_files.is_empty() {
        return Err(Box::new(Diagnostic::error(
            "TESTS_NOT_CONFIGURED",
            "The project has no test files configured",
            "Add at least one .test.json file and list it in test_files in project.unone.json. `game schema test` prints its format; `game project init --name <name>` in an empty directory writes two examples.",
        )));
    }
    if let Some((k, n)) = selection.shard
        && (n == 0 || k == 0 || k > n)
    {
        return Err(Box::new(Diagnostic::error(
            "TEST_SHARD_INVALID",
            "Test shard is out of range",
            format!("shard {k}/{n}: give k/n with 1 <= k <= n, for example 2/4."),
        )));
    }
    let mut cases = Vec::new();
    for (index, file) in paths.test_files.iter().enumerate() {
        let path = config.test_files.get(index).cloned().unwrap_or_else(|| file.display().to_string()).replace('\\', "/");
        let spec = read_case(file)?;
        if spec.host_time.is_none() {
            require_replayable(&config)?;
        }
        cases.push(Case { path, spec });
    }
    let kept: Vec<Case> = cases
        .into_iter()
        .filter(|case| selection.files.is_empty() || selection.files.iter().any(|file| file.replace('\\', "/") == case.path))
        .filter(|case| {
            selection.filters.is_empty()
                || selection.filters.iter().any(|filter| case.spec.name.contains(filter.as_str()) || case.path.contains(filter.as_str()))
        })
        .collect();
    if kept.is_empty() && selection.narrows() {
        let mut diagnostic = Diagnostic::error(
            "TESTS_NONE_SELECTED",
            "No test matches the selection",
            format!(
                "No test name or path contains {:?}{}. A run of nothing would pass whatever the game does.",
                selection.filters,
                if selection.files.is_empty() { String::new() } else { format!(" or is one of {:?}", selection.files) }
            ),
        );
        diagnostic.suggested_actions = vec![ActionSuggestion {
            action: "list_tests".to_string(),
            description: "List every test's name and path.".to_string(),
            command: Some("game test --list".to_string()),
        }];
        return Err(Box::new(diagnostic));
    }
    let kept = match selection.shard {
        Some((k, n)) => kept.into_iter().enumerate().filter(|(index, _)| index % n == k - 1).map(|(_, case)| case).collect(),
        None => kept,
    };
    Ok((config, paths.root, kept))
}

fn read_case(file: &Path) -> Result<TestSpec, Box<Diagnostic>> {
    let text = fs::read_to_string(file).map_err(|err| {
        Box::new(Diagnostic::error(
            "TEST_READ_FAILED",
            "Unable to read test file",
            format!("{}: {err}. project.unone.json lists it in test_files: restore the file, or take it off the list.", file.display()),
        ))
    })?;
    let spec: TestSpec = serde_json::from_str(&text).map_err(|err| {
        Box::new(Diagnostic::error("TEST_INVALID", "Test file is not valid JSON", format!("{}: {}", file.display(), err)))
    })?;
    if spec.assertions.is_empty() {
        let mut diagnostic = Diagnostic::error(
            "TEST_NO_ASSERTIONS",
            "Test checks nothing",
            format!(
                "{} declares no assertions, so it would pass whatever the game does. A running game is not evidence; assert what this case should have produced.",
                file.display()
            ),
        );
        diagnostic.suggested_actions = vec![ActionSuggestion {
            action: "add_assertion".to_string(),
            description: "Add an entity, observation or UI entry to `assertions`, for example {\"observation\":{\"key\":\"score\",\"equals\":1}}; test.schema.json lists every form.".to_string(),
            command: Some("game schema test".to_string()),
        }];
        return Err(Box::new(diagnostic));
    }
    for (index, assertion) in spec.assertions.iter().enumerate() {
        if let Err(error) = assertion.validate() {
            return Err(Box::new(Diagnostic::error(
                "TEST_ASSERTION_INVALID",
                "Test assertion does not satisfy the single-target contract",
                format!("{} assertions[{index}]: {error}. Fix it according to test.schema.json in the package.", file.display()),
            )));
        }
    }
    Ok(spec)
}

/// One case: loaded fresh, run, its assertions checked. A load or run that fails
/// is this case's failure, and its diagnostic goes to the suite's.
fn run_case(root: &Path, case: Case, diagnostics: &mut Vec<Diagnostic>) -> TestCaseReport {
    let started = Instant::now();
    let Case { path, spec } = case;
    let mut report = TestCaseReport {
        name: spec.name.clone(),
        path,
        passed: false,
        frames: 0,
        observation_digest: None,
        save_payload: None,
        failures: Vec::new(),
        elapsed_ms: 0,
    };
    let host_time = spec.host_time.clone().map(|tape| crate::HostTimeConfig::Replay { tape });
    match EngineRuntime::load_with_seed_save_and_host_time(root, spec.seed, spec.load_save.clone(), host_time) {
        Err(diagnostic) => {
            report.failures.push(describe(&diagnostic));
            diagnostics.push(*diagnostic);
        }
        Ok(runtime) => run_loaded_case(runtime, &spec, &mut report, diagnostics),
    }
    report.passed = report.failures.is_empty();
    report.elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    report
}

/// Runs a loaded case and checks its assertions. Each diagnostic is a
/// failure of the case, the suite's, or both when it ended the run.
fn run_loaded_case(mut runtime: EngineRuntime, spec: &TestSpec, report: &mut TestCaseReport, diagnostics: &mut Vec<Diagnostic>) {
    for (action, is_down) in &spec.input {
        runtime.set_input(action.clone(), *is_down);
    }
    let run = if spec.input_sequence.is_empty() {
        runtime.run(spec.frames, spec.seed)
    } else {
        runtime.run_with_input_sequence(spec.frames, spec.seed, &spec.input_sequence)
    };
    let ran = run.value.is_some();
    for diagnostic in run.diagnostics {
        if crate::input_actions::is_error(&diagnostic) {
            report.failures.push(describe(&diagnostic));
            // A run that ended in it: why the case could not run.
            if !ran {
                diagnostics.push(diagnostic);
            }
        } else if ran {
            diagnostics.push(diagnostic);
        } else {
            report.failures.push(describe(&diagnostic));
        }
    }
    match run.value {
        None => {
            if report.failures.is_empty() {
                report.failures.push("TEST_RUN_FAILED: the test runtime produced no result.".to_string());
            }
        }
        Some(run) => {
            if let Err(error) = runtime.host_time().replay_complete() {
                report.failures.push(error);
            }
            for assertion in &spec.assertions {
                if let Err(failure) = evaluate_assertion(&run.world, assertion) {
                    report.failures.push(failure);
                }
            }
            report.frames = run.frames;
            report.observation_digest = Some(run.observation_digest);
            report.save_payload = run.save_payload;
        }
    }
}

/// One case run twice in step (docs/rollback.md): straight, and rolled back
/// before every tick (checkpoint, up to `rollback` ticks on wrong input, restore,
/// then the real tick). Both must observe the same world after every tick, and
/// the rolled-back run must still pass the case's assertions.
fn run_rollback_case(root: &Path, case: Case, rollback: u32, diagnostics: &mut Vec<Diagnostic>) -> TestCaseReport {
    let started = Instant::now();
    let Case { path, spec } = case;
    let mut report = TestCaseReport {
        name: spec.name.clone(),
        path,
        passed: false,
        frames: 0,
        observation_digest: None,
        save_payload: None,
        failures: Vec::new(),
        elapsed_ms: 0,
    };
    if let Err(diagnostic) = roll_back_case(root, &spec, rollback, &mut report) {
        report.failures.push(describe(&diagnostic));
        diagnostics.push(*diagnostic);
    }
    report.passed = report.failures.is_empty();
    report.elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    report
}

/// A divergence is the case's failure (the report says where); a runtime that
/// cannot load, run or checkpoint is the error.
fn roll_back_case(root: &Path, spec: &TestSpec, rollback: u32, report: &mut TestCaseReport) -> Result<(), Box<Diagnostic>> {
    let mut straight = load_case(root, spec)?;
    let mut rolled = load_case(root, spec)?;
    let unhooked = !rolled.has_state_hooks();
    let mut last = None;
    for frame in 0..spec.frames {
        let tick = frame + 1;
        let expected = step(&mut straight, spec, frame)?;
        let saved = rolled.observe();
        let checkpoint = rolled.checkpoint()?;
        let ahead = u64::from(rollback).min(spec.frames - frame);
        for predicted in 0..ahead {
            if let Err(diagnostic) = rolled.tick_with_input(&InputFrame::default()) {
                report.failures.push(format!(
                    "ROLLBACK_PREDICTED_TICK_FAILED: tick {} on predicted input (nothing held) failed: {}",
                    tick + predicted,
                    describe(&diagnostic)
                ));
                return Ok(());
            }
        }
        rolled.restore(&checkpoint)?;
        if let Some(difference) = digest_difference(&rolled.observe(), &saved)? {
            report.failures.push(format!(
                "ROLLBACK_RESTORE_INCOMPLETE: restoring the checkpoint taken before tick {tick} left a different world than it saved ({difference}). The checkpoint misses engine state; report it as an engine bug."
            ));
            return Ok(());
        }
        let actual = step(&mut rolled, spec, frame)?;
        if let Some(difference) = digest_difference(&actual, &expected)? {
            let plural = if ahead == 1 { "" } else { "s" };
            let hint = if unhooked {
                "The game defines no Game.saveState and Game.loadState, so its Luau variables kept what the predicted ticks left in them; return that state from Game.saveState(api) and take it back in Game.loadState(api, state)."
            } else {
                "Game.saveState missed Luau state the predicted ticks changed (module locals, caches, counters); everything update reads must come back through Game.loadState."
            };
            report.failures.push(format!(
                "ROLLBACK_DIVERGED: tick {tick}, run again after rolling back {ahead} predicted tick{plural}, differs from the straight run ({difference}). {hint} See docs/rollback.md."
            ));
            return Ok(());
        }
        last = Some(actual);
    }
    if let Err(error) = rolled.host_time().replay_complete() {
        report.failures.push(error);
    }
    let world = last.unwrap_or_else(|| rolled.observe());
    for assertion in &spec.assertions {
        if let Err(failure) = evaluate_assertion(&world, assertion) {
            report.failures.push(failure);
        }
    }
    report.frames = spec.frames;
    report.observation_digest = Some(digest(&world)?);
    report.save_payload = rolled.save_payload();
    Ok(())
}

fn load_case(root: &Path, spec: &TestSpec) -> Result<EngineRuntime, Box<Diagnostic>> {
    let host_time = spec.host_time.clone().map(|tape| crate::HostTimeConfig::Replay { tape });
    let mut runtime = EngineRuntime::load_with_seed_save_and_host_time(root, spec.seed, spec.load_save.clone(), host_time)?;
    for (action, is_down) in &spec.input {
        runtime.set_input(action.clone(), *is_down);
    }
    Ok(runtime)
}

/// One tick of the case, with its input as `game test` gives it.
fn step(runtime: &mut EngineRuntime, spec: &TestSpec, frame: u64) -> Result<WorldSnapshot, Box<Diagnostic>> {
    if spec.input_sequence.is_empty() {
        return runtime.tick();
    }
    match usize::try_from(frame).ok().and_then(|index| spec.input_sequence.get(index)) {
        Some(input) => runtime.tick_with_input(input),
        None => runtime.tick_with_input(&InputFrame::default()),
    }
}

fn digest(world: &WorldSnapshot) -> Result<String, Box<Diagnostic>> {
    super::observation_digest(world).map_err(|error| {
        Box::new(Diagnostic::error(
            "OBSERVATION_SERIALIZATION_FAILED",
            "Unable to serialize observation snapshot",
            format!("WorldSnapshot could not be serialized, so the observation digest cannot be computed: {error}"),
        ))
    })
}

/// Where two observations first differ, if their digests do.
fn digest_difference(actual: &WorldSnapshot, expected: &WorldSnapshot) -> Result<Option<String>, Box<Diagnostic>> {
    if digest(actual)? == digest(expected)? {
        return Ok(None);
    }
    let value = |world: &WorldSnapshot| serde_json::to_value(world).unwrap_or(serde_json::Value::Null);
    Ok(Some(
        json_difference(&value(actual), &value(expected), false, &mut "world".to_string())
            .unwrap_or_else(|| "the digests differ only in how numbers are written".to_string()),
    ))
}

/// A diagnostic as one failure line: code, explanation and where.
fn describe(diagnostic: &Diagnostic) -> String {
    let mut text = format!("{}: {}", diagnostic.code, diagnostic.explanation);
    if let Some(source) = &diagnostic.source {
        let _ = write!(text, " ({}", source.file);
        if let Some(line) = source.line {
            let _ = write!(text, ":{line}");
        }
        text.push(')');
    }
    text
}
