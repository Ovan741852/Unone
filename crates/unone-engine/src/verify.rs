//! One command that runs every gate a game must pass.
//!
//! The handoff contract used to be a list of commands with instructions to run
//! them in order and judge each result. That is judgement an author can get
//! wrong: skip a step, misread a warning, stop at the first failure and never
//! learn about the rest. A gate that can be a tool should not be a document.
//!
//! This runs all of them, always, and returns one verdict plus what each step
//! found. It adds no checks of its own; every step is an existing operation.

use std::{fs, path::Path};

use serde::Serialize;

use crate::{
    DEFAULT_MEASURED_FRAMES, PerformanceReview, PerformanceTargets, asset,
    diagnostics::{ActionSuggestion, Diagnostic, DiagnosticSeverity, EngineResult},
    layout,
    project::{InputFrame, UiPreviewSpec},
    project_paths::ProjectPaths,
    runtime::EngineRuntime,
};

mod gates;
mod plan;

use gates::{assets_step, layout_step, performance_step, tests_step, types_step};
use plan::resolve_plan;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StepStatus {
    Passed,
    Failed,
    /// The gate found something, but the project declared it advisory. Reported
    /// in full; does not fail the run.
    Advisory,
    /// The project does not use this capability, so there is nothing to check.
    NotApplicable,
}

#[derive(Debug, Clone, Serialize)]
pub struct VerifyStep {
    pub name: String,
    pub status: StepStatus,
    pub summary: String,
    /// The command that reproduces this step on its own.
    pub command: String,
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Debug, Clone, Serialize)]
pub struct VerifyReport {
    pub project: String,
    pub steps: Vec<VerifyStep>,
    pub passed: usize,
    pub failed: usize,
    #[serde(skip_serializing_if = "usize_is_zero")]
    pub advisory: usize,
    pub not_applicable: usize,
    /// Where the step order came from: `default` or `project`.
    pub step_source: String,
}

fn usize_is_zero(value: &usize) -> bool {
    *value == 0
}

/// The gates this build runs, in order, when a project says nothing.
pub const DEFAULT_VERIFY_STEPS: [&str; 4] = ["types", "assets", "tests", "performance"];
/// Every gate a project can list in `verify.steps`. How its screens must look is the project's to decide, so `layout`
/// runs only where it is listed; `game ui check` runs the same checks on demand.
pub const VERIFY_STEPS: [&str; 5] = ["types", "assets", "layout", "tests", "performance"];

fn step(name: &str, command: &str, status: StepStatus, summary: impl Into<String>, diagnostics: Vec<Diagnostic>) -> VerifyStep {
    VerifyStep { name: name.to_string(), status, summary: summary.into(), command: command.to_string(), diagnostics }
}

/// Run every gate: types, assets, the deterministic tests and the performance targets, or the project's own list.
///
/// Every step runs even after one fails, because an author needs the whole
/// picture to plan, not just the first thing that broke. A hung game is the one
/// exception; see [`already_hung`].
pub fn verify(project_root: impl AsRef<Path>) -> EngineResult<VerifyReport> {
    let project_root = project_root.as_ref();
    let (config, paths) = match ProjectPaths::discover(project_root) {
        Ok(value) => value,
        Err(diagnostic) => return EngineResult::failure(*diagnostic),
    };
    let plan = match resolve_plan(config.verify.as_ref()) {
        Ok(plan) => plan,
        Err(diagnostic) => return EngineResult::failure(*diagnostic),
    };
    let step_source = if config.verify.is_some() { "project" } else { "default" };
    let mut steps = Vec::new();

    for (name, required) in &plan {
        match name.as_str() {
            "types" => steps.push(types_step(project_root, *required)),
            "assets" => steps.push(assets_step(project_root, *required)),
            "layout" => {
                let previews: Vec<_> = config.ui_previews.iter().collect();
                layout_steps(project_root, &previews, &paths.root, *required, &mut steps);
            }
            "tests" => steps.push(if already_hung(&steps) {
                not_run("tests", "game test", *required)
            } else {
                tests_step(project_root, &paths, *required)
            }),
            "performance" => steps.push(if already_hung(&steps) {
                not_run("performance", "game perf", *required)
            } else {
                performance_step(project_root, &paths, config.performance.as_ref(), *required)
            }),
            _ => unreachable!("resolve_plan rejects unknown ids"),
        }
    }

    finish(config.name, steps, step_source)
}

/// Check the layout of the screens in `ui_previews`, or of the opening screen when there are none. `only` names one.
pub fn check_layouts(project_root: impl AsRef<Path>, only: Option<&str>) -> EngineResult<VerifyReport> {
    let project_root = project_root.as_ref();
    let (config, paths) = match ProjectPaths::discover(project_root) {
        Ok(value) => value,
        Err(diagnostic) => return EngineResult::failure(*diagnostic),
    };
    let previews: Vec<_> = config.ui_previews.iter().filter(|preview| only.is_none_or(|name| preview.name == name)).collect();
    if let Some(name) = only
        && previews.is_empty()
    {
        let declared: Vec<_> = config.ui_previews.iter().map(|preview| preview.name.as_str()).collect();
        return EngineResult::failure(Diagnostic::error(
            "UI_PREVIEW_UNKNOWN",
            "No such screen in ui_previews",
            format!("project.unone.json declares no ui_previews entry named '{name}'. Declared: {}.", declared.join(", ")),
        ));
    }
    let mut steps = Vec::new();
    layout_steps(project_root, &previews, &paths.root, true, &mut steps);
    let same = same_screens(&steps);
    let mut result = finish(config.name, steps, if config.ui_previews.is_empty() { "default" } else { "project" });
    if let Some(report) = &result.value {
        let clean = report.steps.len() - report.failed;
        result.effects = vec![format!("ui check: {clean} of {} screens have no layout problem", report.steps.len())];
    }
    for diagnostic in &mut result.diagnostics {
        diagnostic.code = "UI_CHECK_FAILED".to_string();
        diagnostic.summary = "Some screens have layout problems".to_string();
    }
    // First, because it makes the findings below it about the wrong screen.
    result.diagnostics.splice(0..0, same);
    result
}

/// The layout step of each preview, or of the opening screen when there are none.
fn layout_steps(project_root: &Path, previews: &[&UiPreviewSpec], root: &Path, required: bool, steps: &mut Vec<VerifyStep>) {
    let screens = if previews.is_empty() { vec![None] } else { previews.iter().copied().map(Some).collect() };
    for preview in screens {
        steps.push(if already_hung(steps) {
            let name = preview.map_or("layout".to_string(), |preview| format!("layout:{}", preview.name));
            not_run(&name, "game ui preview --strict", required)
        } else {
            layout_step(project_root, preview, root, required)
        });
    }
}

/// Previews that ended on one and the same screen: usually a save fixture the game no longer accepts, or input that no
/// longer leads anywhere, and then what the check says is about another screen than its name.
fn same_screens(steps: &[VerifyStep]) -> Vec<Diagnostic> {
    let mut screens = std::collections::BTreeMap::<&str, Vec<&str>>::new();
    for step in steps {
        if let Some((_, nodes)) = step.summary.split_once("nodes: ") {
            screens.entry(nodes).or_default().push(step.name.trim_start_matches("layout:"));
        }
    }
    let mut same: Vec<_> = screens.into_values().filter(|names| names.len() > 1).collect();
    same.sort_by_key(|names| std::cmp::Reverse(names.len()));
    same.into_iter()
        .map(|names| {
            let mut warning = Diagnostic::warning(
                "UI_PREVIEWS_SAME_SCREEN",
                "Several previews ended on the same screen",
                format!(
                    "These {} previews show exactly the same nodes: {}. If they are meant to be different screens, what is reported for them is about the wrong one: the game may have refused their save_fixture (an old save version) or their input_sequence no longer leads there.",
                    names.len(),
                    names.join(", ")
                ),
            );
            warning.facts = serde_json::json!({ "previews": names });
            warning
        })
        .collect()
}

/// Count how the steps ended and build the verdict: ok unless a gate failed,
/// with one effect line saying what ran.
fn finish(project: String, steps: Vec<VerifyStep>, step_source: &str) -> EngineResult<VerifyReport> {
    let count = |status: StepStatus| steps.iter().filter(|step| step.status == status).count();
    let failed = count(StepStatus::Failed);
    let passed = count(StepStatus::Passed);
    let advisory = count(StepStatus::Advisory);
    let not_applicable = count(StepStatus::NotApplicable);
    let report = VerifyReport { project, steps, passed, failed, advisory, not_applicable, step_source: step_source.to_string() };
    let mut result = if failed == 0 { EngineResult::success(report) } else { failed_result(report) };
    if let Some(report) = result.value.as_ref() {
        let effect = effect_line(report);
        result.effects.push(effect);
    }
    result
}

/// The names of the steps that ended with `status`, in run order.
fn names_with(steps: &[VerifyStep], status: StepStatus) -> Vec<String> {
    steps.iter().filter(|step| step.status == status).map(|step| step.name.clone()).collect()
}

/// A report with failed gates: not ok, with one diagnostic naming them.
fn failed_result(report: VerifyReport) -> EngineResult<VerifyReport> {
    let causes = causes(&report.steps);
    let mut diagnostic = Diagnostic::error(
        "VERIFY_FAILED",
        "A verify gate failed",
        format!("{} steps failed; each step's command field can be rerun independently.{}", report.failed, distinct_problems(&causes)),
    );
    diagnostic.facts = serde_json::json!({
        "failed_steps": names_with(&report.steps, StepStatus::Failed),
        "causes": causes,
    });
    let mut result = EngineResult::success(report);
    result.ok = false;
    result.diagnostics.push(diagnostic);
    result
}

/// The first few `causes` in words, for a reader who sees only the text.
fn distinct_problems(causes: &[serde_json::Value]) -> String {
    const SHOWN: usize = 5;
    if causes.is_empty() {
        return String::new();
    }
    let problem = |cause: &serde_json::Value| {
        let text = cause["explanation"].as_str().unwrap_or_default().lines().next().unwrap_or_default();
        let short: String = text.chars().take(240).collect();
        let cut = if short.len() < text.len() { "..." } else { "" };
        let steps = cause["steps"].as_array().map_or(0, Vec::len);
        format!("\n- {} in {steps} {}: {short}{cut}", cause["code"].as_str().unwrap_or_default(), if steps == 1 { "step" } else { "steps" })
    };
    let more = match causes.len().saturating_sub(SHOWN) {
        0 => String::new(),
        more => format!("\n- and {more} more in facts.causes"),
    };
    format!(" The distinct problems, the one most steps share first:{}{more}", causes.iter().take(SHOWN).map(problem).collect::<String>())
}

/// The distinct problems of the failed steps, the one most steps share first.
/// Screens that show the same panel report the same finding each, so reading
/// step by step turns one problem into dozens.
fn causes(steps: &[VerifyStep]) -> Vec<serde_json::Value> {
    let mut causes: Vec<(&Diagnostic, Vec<&str>)> = Vec::new();
    for step in steps.iter().filter(|step| step.status == StepStatus::Failed) {
        for diagnostic in step.diagnostics.iter().filter(|diagnostic| crate::input_actions::is_error(diagnostic)) {
            match causes.iter_mut().find(|(seen, _)| seen.code == diagnostic.code && seen.explanation == diagnostic.explanation) {
                Some((_, steps)) if steps.last() == Some(&step.name.as_str()) => {}
                Some((_, steps)) => steps.push(&step.name),
                None => causes.push((diagnostic, vec![&step.name])),
            }
        }
    }
    causes.sort_by_key(|(_, steps)| std::cmp::Reverse(steps.len()));
    let cause = |(diagnostic, steps): (&Diagnostic, Vec<&str>)| serde_json::json!({"code": diagnostic.code, "explanation": diagnostic.explanation, "steps": steps});
    causes.into_iter().map(cause).collect()
}

/// How many gates ran in which order, and how they ended.
fn effect_line(report: &VerifyReport) -> String {
    // Name the advisory gates in the effect line rather than leaving them
    // in the step list: a run that is green only because something was
    // declared advisory should say so where a reader cannot miss it.
    let advisory = if report.advisory > 0 {
        format!(", {} advisory ({})", report.advisory, names_with(&report.steps, StepStatus::Advisory).join(", "))
    } else {
        String::new()
    };
    format!(
        "verify ran {} gates in the {} order: {} passed, {} failed{advisory}, {} not applicable",
        report.steps.len(),
        report.step_source,
        report.passed,
        report.failed,
        report.not_applicable
    )
}

/// The exception to running every gate: each gate that runs a hung game waits
/// out the whole time limit to report the same line, so a project with several
/// previews would keep the verdict from its author for minutes.
fn already_hung(steps: &[VerifyStep]) -> bool {
    steps.iter().flat_map(|step| &step.diagnostics).any(|diagnostic| diagnostic.code == crate::runtime::script_watchdog::CODE)
}

fn not_run(name: &str, command: &str, required: bool) -> VerifyStep {
    step(name, command, resolve_status(false, required), "not run: the script hit its time limit in an earlier gate", Vec::new())
}

/// A failing gate the project declared advisory is reported, not fatal.
fn resolve_status(ok: bool, required: bool) -> StepStatus {
    match (ok, required) {
        (true, _) => StepStatus::Passed,
        (false, true) => StepStatus::Failed,
        (false, false) => StepStatus::Advisory,
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::tempdir;

    use super::{StepStatus, check_layouts, verify};

    fn write_project(dir: &std::path::Path, script: &str, test_files: &str) {
        fs::create_dir_all(dir.join("scripts")).unwrap();
        fs::create_dir_all(dir.join("tests")).unwrap();
        fs::write(
            dir.join("project.unone.json"),
            format!(r#"{{"name": "VerifyFixture", "entry_script": "scripts/main.luau", "test_files": {test_files}}}"#),
        )
        .unwrap();
        fs::write(dir.join("scripts/main.luau"), script).unwrap();
    }

    const GOOD_SCRIPT: &str = r#"--!strict
local Game = {}
function Game.start(_api) end
function Game.update(api, _dt)
    api.observation.set("frame_ok", true)
end
return Game
"#;

    #[test]
    fn every_gate_runs_even_after_one_fails() {
        let dir = tempdir().unwrap();
        write_project(dir.path(), GOOD_SCRIPT, "[]");
        let result = verify(dir.path());
        let report = result.value.expect("verify always reports its steps");

        // Every gate, always, so an author sees the whole picture at once.
        let names: Vec<&str> = report.steps.iter().map(|step| step.name.as_str()).collect();
        assert_eq!(names, vec!["types", "assets", "tests", "performance"]);
        // Without declared targets there is nothing to hold the game to.
        assert_eq!(report.steps[3].status, StepStatus::NotApplicable);
        assert_eq!(report.step_source, "default");
        assert!(!result.ok, "a project without tests must not pass");
        assert_eq!(report.steps.iter().find(|step| step.name == "tests").unwrap().status, StepStatus::Failed);
        // Every step names the command that reproduces it alone.
        assert!(report.steps.iter().all(|step| !step.command.is_empty()));
    }

    /// One broken thing fails many cases and many screens; the verdict names it once.
    #[test]
    fn a_shared_failure_is_reported_once_with_everything_it_broke() {
        let dir = tempdir().unwrap();
        let files: Vec<String> = (1..=4).map(|n| format!("tests/{n}.test.json")).collect();
        write_project(dir.path(), GOOD_SCRIPT, &serde_json::to_string(&files).unwrap());
        for (n, key) in [(1, "other"), (2, "missing"), (3, "missing"), (4, "frame_ok")] {
            fs::write(
                dir.path().join(format!("tests/{n}.test.json")),
                format!(
                    r#"{{"name": "case {n}", "frames": 1, "seed": 42, "assertions": [{{"observation": {{"key": "{key}", "equals": true}}}}]}}"#
                ),
            )
            .unwrap();
        }
        let result = verify(dir.path());
        let report = result.value.as_ref().unwrap();
        let tests = report.steps.iter().find(|step| step.name == "tests").unwrap();
        assert_eq!(tests.summary, "1/4 deterministic cases passed; 2 of the 3 that failed share one failure");
        let failures = &tests.diagnostics.iter().find(|d| d.code == "TEST_ASSERTIONS_FAILED").unwrap().facts["failures"];
        assert_eq!((failures[0]["count"].as_u64(), failures[0]["cases"].clone()), (Some(2), serde_json::json!(["case 2", "case 3"])));
        assert!(failures[0]["failure"].as_str().unwrap().contains("missing"));
        assert_eq!(failures[1]["cases"], serde_json::json!(["case 1"]));
        let text = &result.diagnostics[0].explanation;
        assert!(text.contains("most steps share first:") && text.contains("\n- TEST_ASSERTIONS_FAILED in 1 step: "), "{text}");
        let cause = &result.diagnostics[0].facts["causes"];
        assert!(
            cause.as_array().unwrap().iter().any(|c| c["code"] == "TEST_ASSERTIONS_FAILED" && c["steps"] == serde_json::json!(["tests"]))
        );

        let overlap = |detail: &str| crate::Diagnostic::error("UI_NODES_OVERLAP", "UI layout has structural problems", detail);
        let screen = |name: &str, diagnostics| super::step(name, "game ui preview --strict", StepStatus::Failed, "", diagnostics);
        let causes = super::causes(&[
            screen("layout:bag", vec![overlap("a and b"), overlap("only here"), overlap("a and b")]),
            screen("layout:shop", vec![overlap("a and b")]),
        ]);
        assert_eq!(causes.len(), 2);
        assert_eq!(
            (causes[0]["explanation"].as_str(), &causes[0]["steps"]),
            (Some("a and b"), &serde_json::json!(["layout:bag", "layout:shop"]))
        );
    }

    /// The point of the whole feature: a project decides its own order and
    /// which gates may fail, and the engine still refuses to lose one quietly.
    #[test]
    fn a_project_owns_its_gate_order_and_which_gates_are_advisory() {
        let dir = tempdir().unwrap();
        fs::create_dir_all(dir.path().join("scripts")).unwrap();
        fs::write(dir.path().join("scripts/main.luau"), GOOD_SCRIPT).unwrap();
        let write_config = |verify: &str| {
            fs::write(
                dir.path().join("project.unone.json"),
                format!(r#"{{"name": "VerifyPlan", "entry_script": "scripts/main.luau", "verify": {verify}}}"#),
            )
            .unwrap();
        };

        // Reordered, and the missing tests declared advisory.
        write_config(r#"{"steps": ["assets", {"step": "tests", "required": false}]}"#);
        let result = verify(dir.path());
        let report = result.value.as_ref().expect("verify reports its steps");
        let names: Vec<&str> = report.steps.iter().map(|step| step.name.as_str()).collect();
        assert_eq!(names, vec!["assets", "tests"]);
        assert_eq!(report.step_source, "project");
        assert_eq!(report.advisory, 1);
        assert!(result.ok, "an advisory gate must not fail the run: {:?}", result.diagnostics);
        assert!(
            result.effects.iter().any(|effect| effect.contains("advisory (tests)")),
            "the run must say which gate was let through: {:?}",
            result.effects
        );
        // Advisory means reported, not hidden.
        assert!(!report.steps[1].diagnostics.is_empty());

        // The same gate, required, fails the run.
        write_config(r#"{"steps": ["tests"]}"#);
        assert!(!verify(dir.path()).ok);

        for (declared, code) in [
            (r#"{"steps": []}"#, "VERIFY_STEPS_EMPTY"),
            (r#"{"steps": ["typechecks"]}"#, "VERIFY_STEP_UNKNOWN"),
            (r#"{"steps": ["tests", "tests"]}"#, "VERIFY_STEP_DUPLICATED"),
            (r#"{"steps": [{"step": "tests", "command": "npm test"}]}"#, "VERIFY_STEP_NOT_IMPLEMENTED"),
        ] {
            write_config(declared);
            let result = verify(dir.path());
            assert!(!result.ok, "{declared} must be refused");
            assert_eq!(result.diagnostics[0].code, code, "{declared}");
        }
    }

    /// Screens are the project's to judge: checked when asked, or when the project lists the gate.
    #[test]
    fn layouts_are_checked_on_demand_or_when_the_project_lists_the_gate() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        // Two buttons that overlap once the player has pressed "open".
        let script = r#"
local opened = false
local function draw(api: EngineApi)
    local function button(id: string, x: number): any
        return {kind="button",id=id,rect={x=x,y=10,width=20,height=10},text=id,action=id}
    end
    api.ui.setRoot({kind="screen",id="main",node="root",children=if opened then {button("a",10),button("b",29)} else {button("a",10)}})
end
return {start=function(api: EngineApi) draw(api) end,
    update=function(api: EngineApi, dt: number) if api.input.wasPressed("open") then opened=true;draw(api) end end}
"#;
        write_project(root, script, "[]");
        fs::write(root.join("tests/open.json"), r#"[{"actions":{"open":true}},{}]"#).unwrap();
        let declare = |previews: &str, verify: &str| {
            fs::write(
                root.join("project.unone.json"),
                format!(r#"{{"name":"Screens","entry_script":"scripts/main.luau","ui_previews":{previews}{verify}}}"#),
            )
            .unwrap();
        };
        let opening = r#"{"name":"opening"}"#;
        let opened = r#"{"name":"opened","frames":2,"input_sequence":"tests/open.json"}"#;
        declare(&format!("[{opening},{opened}]"), "");
        assert!(verify(root).value.unwrap().steps.iter().all(|step| !step.name.starts_with("layout")));
        let result = check_layouts(root, None);
        let report = result.value.unwrap();
        let ended: Vec<_> = report.steps.iter().map(|step| (step.name.as_str(), step.status)).collect();
        assert_eq!(ended, [("layout:opening", StepStatus::Passed), ("layout:opened", StepStatus::Failed)], "{:?}", report.steps);
        assert_eq!(report.steps[1].diagnostics[0].code, "UI_NODES_OVERLAP");
        assert_eq!(result.diagnostics[0].code, "UI_CHECK_FAILED");
        assert_eq!(result.effects, ["ui check: 1 of 2 screens have no layout problem"]);
        assert!(check_layouts(root, Some("opening")).ok);
        assert_eq!(check_layouts(root, Some("shop")).diagnostics[0].code, "UI_PREVIEW_UNKNOWN");

        declare(&format!(r#"[{opening},{{"name":"shop"}}]"#), "");
        let same = check_layouts(root, None);
        assert!(same.ok, "two names for one screen is a hint, not a failure");
        assert_eq!(same.diagnostics[0].code, "UI_PREVIEWS_SAME_SCREEN");
        assert_eq!(same.diagnostics[0].facts["previews"], serde_json::json!(["opening", "shop"]));

        declare(&format!("[{opened}]"), r#","verify":{"steps":["layout"]}"#);
        assert!(!verify(root).ok, "a project can make it a gate");
        declare("[]", "");
        assert_eq!(check_layouts(root, None).value.unwrap().steps[0].name, "layout", "the opening screen");
    }

    /// The types step needs the official analyzer, which a bare `cargo test`
    /// environment may not have. That is an environment fact, not a game fact,
    /// so this asserts the game-owned gates and states which case it saw.
    #[test]
    fn the_gates_a_project_owns_pass_when_the_project_is_sound() {
        let dir = tempdir().unwrap();
        write_project(dir.path(), GOOD_SCRIPT, r#"["tests/smoke.test.json"]"#);
        fs::write(
            dir.path().join("tests/smoke.test.json"),
            r#"{"name": "publishes an observation", "frames": 1, "seed": 42,
                "assertions": [{"observation": {"key": "frame_ok", "equals": true}}]}"#,
        )
        .unwrap();
        let report = verify(dir.path()).value.expect("verify reports its steps");
        let status =
            |name: &str| report.steps.iter().find(|step| step.name == name).unwrap_or_else(|| panic!("missing step {name}")).status;
        assert_eq!(status("assets"), StepStatus::Passed);
        assert_eq!(status("tests"), StepStatus::Passed);

        let types = report.steps.iter().find(|step| step.name == "types").unwrap();
        if types.status == StepStatus::Failed {
            assert!(
                types.diagnostics.iter().any(|diagnostic| diagnostic.code == "LUAU_ANALYZER_NOT_FOUND"),
                "types failed for a reason other than a missing analyzer: {:?}",
                types.diagnostics
            );
        }
    }

    /// Declared targets are a gate: a missed one fails it and says which, a met
    /// one passes. (Heap targets, because a debug test build compares no timings.)
    #[test]
    fn declared_performance_targets_are_a_gate() {
        let dir = tempdir().unwrap();
        fs::create_dir_all(dir.path().join("scripts")).unwrap();
        fs::write(dir.path().join("scripts/main.luau"), GOOD_SCRIPT).unwrap();
        let gate = |performance: &str| {
            fs::write(
                dir.path().join("project.unone.json"),
                format!(r#"{{"name": "PerfGate", "entry_script": "scripts/main.luau", "verify": {{"steps": ["performance"]}}, "performance": {performance}}}"#),
            )
            .unwrap();
            let result = verify(dir.path());
            let step = result.value.as_ref().expect("verify reports its steps").steps[0].clone();
            (result.ok, step)
        };

        let (ok, step) = gate(r#"{"luau_heap_bytes": 1, "frames": 60}"#);
        assert_eq!(step.status, StepStatus::Failed, "{:?}", step.diagnostics);
        assert!(step.diagnostics.iter().any(|diagnostic| diagnostic.code == "PERF_HEAP_OVER_TARGET"), "{:?}", step.diagnostics);
        assert_eq!(step.command, "game perf --frames 60");
        assert!(!ok);

        let (ok, step) = gate(r#"{"luau_heap_bytes": 1000000000, "frames": 60}"#);
        assert_eq!(step.status, StepStatus::Passed, "{:?}", step.diagnostics);
        assert!(ok);
    }

    #[test]
    fn failed_test_assertions_fail_the_required_verify_gate() {
        let dir = tempdir().unwrap();
        write_project(dir.path(), GOOD_SCRIPT, r#"["tests/fail.test.json"]"#);
        fs::write(
            dir.path().join("tests/fail.test.json"),
            r#"{"name":"fails intentionally","frames":1,"assertions":[{"observation":{"key":"frame_ok","equals":false}}]}"#,
        )
        .unwrap();

        let result = verify(dir.path());
        let report = result.value.expect("verify reports its steps");
        let tests = report.steps.iter().find(|step| step.name == "tests").expect("tests step");
        assert!(!result.ok, "a failed assertion must block activation");
        assert_eq!(tests.status, StepStatus::Failed);
        assert!(tests.summary.contains("0/1 deterministic cases passed"));
        assert!(tests.diagnostics.iter().any(|diagnostic| diagnostic.code == "TEST_ASSERTIONS_FAILED"));
    }
}
