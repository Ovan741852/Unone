//! `game check`: the entry script's contract, embedded data and input action
//! names, and the Luau type gate (luau-analyze).

use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
    rc::Rc,
};

use mlua::{Table, Value};

use super::{
    CheckReport, EngineRuntime, TypeCheckReport, script_diagnostic,
    script_load::install_require,
    script_modules::{self, ScriptModules},
    script_watchdog,
};
use crate::{
    diagnostics::{ActionSuggestion, Diagnostic, EngineResult, SourceLocation},
    project::ProjectConfig,
    project_paths::ProjectPaths,
    systems::SystemSettings,
};

impl EngineRuntime {
    pub fn check(project_root: impl AsRef<Path>) -> EngineResult<CheckReport> {
        check(project_root.as_ref())
    }

    pub fn check_with_types(project_root: impl AsRef<Path>) -> EngineResult<CheckReport> {
        check_with_types(project_root.as_ref())
    }
}

fn check(project_root: &Path) -> EngineResult<CheckReport> {
    let (config, paths) = match ProjectPaths::discover(project_root) {
        Ok(value) => value,
        Err(diagnostic) => return EngineResult::failure(*diagnostic),
    };
    let (source, entrypoints) = match entry_contract(&config, &paths) {
        Ok(value) => value,
        Err(diagnostic) => return EngineResult::failure(*diagnostic),
    };
    let strict_mode = source.lines().next().map(|line| line.trim() == "--!strict").unwrap_or(false);
    let mut result = EngineResult::success(CheckReport {
        project: config.name.clone(),
        script: paths.entry_script.display().to_string(),
        strict_mode,
        entrypoints,
        type_check: None,
    });
    scan_project_scripts(&config, &paths, &source, &mut result);
    if !strict_mode {
        result.diagnostics.push(Diagnostic::warning(
            "STRICT_MODE_NOT_ENABLED",
            "Entry script does not enable strict mode",
            "Only Luau syntax and the Engine entrypoint contract are checked currently; add --!strict so type analysis can report problems earlier.",
        ));
    }
    result
}

fn check_with_types(project_root: &Path) -> EngineResult<CheckReport> {
    let mut result = check(project_root);
    if !result.ok {
        return result;
    }
    let (config, paths) = match ProjectPaths::discover(project_root) {
        Ok(value) => value,
        Err(diagnostic) => return EngineResult::failure(*diagnostic),
    };
    match typed_script(&config, &paths).and_then(|script| run_luau_analyzer_with(&analyzer_path(), &script)) {
        Ok(report) => {
            if let Some(check) = result.value.as_mut() {
                check.type_check = Some(report);
            }
        }
        Err(diagnostic) => {
            result.ok = false;
            result.diagnostics.push(*diagnostic);
        }
    }
    result
}

/// Reads the entry script and evaluates it in a fresh VM with the project's
/// modules, after checking the declared systems and runtime packages. Returns
/// the source and the Game entrypoints it defines.
fn entry_contract(config: &ProjectConfig, paths: &ProjectPaths) -> Result<(String, Vec<String>), Box<Diagnostic>> {
    let settings = SystemSettings::from_config(config)?;
    crate::runtime_packages::validate_runtime_packages(&config.runtime_packages, &settings)?;
    let source = fs::read_to_string(&paths.entry_script).map_err(|err| {
        Box::new(Diagnostic::error(
            "SCRIPT_READ_FAILED",
            "Unable to read entry script",
            format!("{}: {}", paths.entry_script.display(), err),
        ))
    })?;
    let lua = crate::lua::vm::new_vm()?;
    let modules = ScriptModules::Source(Rc::new(script_modules::read_from_disk(&paths.entry_script)?));
    install_require(&lua, config, paths, modules)?;
    let watch = script_watchdog::watch(&lua, script_watchdog::TOP_LEVEL, script_watchdog::limit(config));
    let evaluated = lua.load(&source).set_name(paths.entry_script.to_string_lossy()).set_mode(mlua::ChunkMode::Text).eval::<Value>();
    drop(watch);
    let value = evaluated.map_err(|err| Box::new(script_diagnostic(paths, err.to_string())))?;
    let Value::Table(table) = value else {
        return Err(Box::new(Diagnostic::error(
            "SCRIPT_ENTRY_INVALID",
            "Entry script must return a Game table",
            "The entry script must return a table containing start and update functions.",
        )));
    };
    let entrypoints = entrypoint_names(&table, paths)?;
    Ok((source, entrypoints))
}

/// `start` and `update`, each of which must be a function.
fn entrypoint_names(table: &Table, paths: &ProjectPaths) -> Result<Vec<String>, Box<Diagnostic>> {
    let mut entrypoints = Vec::new();
    for name in ["start", "update"] {
        match table.get::<Value>(name) {
            Ok(Value::Function(_)) => entrypoints.push(name.to_string()),
            Ok(_) => {
                return Err(Box::new(Diagnostic::error(
                    "SCRIPT_ENTRYPOINT_INVALID",
                    format!("Game.{name} is not a function"),
                    format!("The engine requires Game.{name}(api{}) to run the project.", if name == "update" { ", dt" } else { "" }),
                )));
            }
            Err(err) => return Err(Box::new(script_diagnostic(paths, err.to_string()))),
        }
    }
    Ok(entrypoints)
}

/// Data embedded in script source, and the input action names scripts use,
/// across every project script.
fn scan_project_scripts(config: &ProjectConfig, paths: &ProjectPaths, source: &str, result: &mut EngineResult<CheckReport>) {
    let mut actions = crate::input_actions::ScriptActions::default();
    for (path, text) in project_scripts(paths, source) {
        let shown = path.strip_prefix(&paths.root).unwrap_or(&path);
        if let Some(diagnostic) = crate::script_data::embedded_data_diagnostic(shown, &text) {
            result.ok = false;
            result.diagnostics.push(diagnostic);
        }
        actions.scan(shown, &text);
    }
    if let Some(diagnostic) = actions.diagnostic(config) {
        result.ok &= !crate::input_actions::is_error(&diagnostic);
        result.diagnostics.push(diagnostic);
    }
}

/// The entry script and every other Luau file beside it or below it, so data
/// moved into another module is still found. Asset and build folders are skipped.
pub(super) fn project_scripts(paths: &ProjectPaths, entry_source: &str) -> Vec<(PathBuf, String)> {
    const SKIP: [&str; 5] = ["assets", "bundles", "dist", "target", "node_modules"];
    let mut scripts = vec![(paths.entry_script.clone(), entry_source.to_string())];
    let mut pending: Vec<PathBuf> = paths.entry_script.parent().map(Path::to_path_buf).into_iter().collect();
    while let Some(dir) = pending.pop() {
        let Ok(entries) = fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if path.is_dir() {
                if !name.starts_with('.') && !SKIP.contains(&name.as_str()) {
                    pending.push(path);
                }
            } else if path.extension().is_some_and(|ext| ext == "luau")
                && path != paths.entry_script
                && let Ok(text) = fs::read_to_string(&path)
            {
                scripts.push((path, text));
            }
        }
    }
    scripts
}

// The type gate: the official luau-analyze over the entry script.

/// Strip Windows' extended-length prefix before handing a path to another tool.
///
/// `fs::canonicalize` returns `\\\\?\\D:\\...` on Windows, and luau-analyze cannot
/// open that form. Measured against the same file carrying a deliberate type
/// error, the plain path exits 1 and reports the TypeError while the prefixed
/// path exits 0 and says nothing. Since exit 0 means "nothing found", the whole
/// type gate silently passed for every project.
fn analyzer_argument(path: &Path) -> String {
    let text = path.display().to_string();
    if let Some(rest) = text.strip_prefix("\\\\?\\UNC\\") {
        return format!("\\\\{rest}");
    }
    text.strip_prefix("\\\\?\\").map(str::to_string).unwrap_or(text)
}

/// The script to check: the entry script, or the typed text it was generated from.
fn typed_script(config: &ProjectConfig, paths: &ProjectPaths) -> Result<PathBuf, Box<Diagnostic>> {
    let Some(declared) = &config.types_script else { return Ok(paths.entry_script.clone()) };
    let path = crate::project_paths::resolve_project_path(&paths.root, declared)?;
    if path.is_file() {
        return Ok(path);
    }
    Err(Box::new(Diagnostic::error(
        "TYPES_SCRIPT_NOT_FOUND",
        "The script to check types in does not exist",
        format!(
            "types_script in project.unone.json names {declared}, which is not there. The tool that writes the entry script writes it too: run that tool, then check again."
        ),
    )))
}

/// The analyzer call itself, with the tool and script named explicitly so a test
/// can prove the gate still rejects a bad script.
fn run_luau_analyzer_with(analyzer: &Path, entry_script: &Path) -> Result<TypeCheckReport, Box<Diagnostic>> {
    let script_argument = analyzer_argument(entry_script);
    let output = Command::new(analyzer)
        .arg("--formatter=gnu")
        .arg(&script_argument)
        .output()
        .map_err(|err| {
            let mut diagnostic = Diagnostic::error(
                "LUAU_ANALYZER_NOT_FOUND",
                "Luau static analyzer not found",
                "Type checks (`game check --types`, `game verify`, `game project prepare`) need luau-analyze, and this SDK does not carry it in bin/. Download version 0.734 for this platform from https://github.com/luau-lang/luau/releases/tag/0.734 and set UNONE_LUAU_ANALYZER to its luau-analyze executable.",
            );
            diagnostic.facts = serde_json::json!({
                "requested_tool": analyzer.display().to_string(),
                "error": err.to_string(),
                "override_environment": "UNONE_LUAU_ANALYZER",
            });
            diagnostic.suggested_actions = vec![
                ActionSuggestion {
                    action: "install_luau_analyzer".to_string(),
                    description: "In an engine checkout (not an SDK): fetch the pinned official analyzer into .toolcache. It verifies the download against a recorded hash.".to_string(),
                    command: Some(
                        "powershell -File scripts/install-luau-analyze.ps1".to_string(),
                    ),
                },
                ActionSuggestion {
                    action: "use_existing_luau_analyzer".to_string(),
                    description: "Or point the engine at an analyzer you already have.".to_string(),
                    command: Some(
                        "$env:UNONE_LUAU_ANALYZER = 'D:/tools/luau-analyze.exe'".to_string(),
                    ),
                },
            ];
            Box::new(diagnostic)
        })?;
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    let combined = [stdout, stderr].into_iter().filter(|text| !text.is_empty()).collect::<Vec<_>>().join("\n");
    let tool = analyzer.display().to_string();
    let files = vec![script_argument.clone()];
    classify_analyzer_result(output.status.success(), output.status.code(), combined, tool, files)
}

/// Decide what a finished analyzer run means.
///
/// The exit code alone cannot say this. `--formatter=gnu` exists so that a real
/// type error is reported as text, so a run that failed while saying nothing did
/// not find a type error — it did not get far enough to look. Reporting that as
/// a type error sends the author to rewrite a script that is fine, which is what
/// an analyzer killed by an antivirus scan or a file lock looks like from here.
fn classify_analyzer_result(
    success: bool,
    exit_code: Option<i32>,
    output: String,
    tool: String,
    files: Vec<String>,
) -> Result<TypeCheckReport, Box<Diagnostic>> {
    if success {
        return Ok(TypeCheckReport { tool, files, passed: true, output });
    }
    if output.is_empty() {
        return Err(analyzer_said_nothing(tool, exit_code, files));
    }
    Err(type_check_failed(output, tool, exit_code, files))
}

/// A failing analyzer that printed nothing never got as far as checking types.
fn analyzer_said_nothing(tool: String, exit_code: Option<i32>, files: Vec<String>) -> Box<Diagnostic> {
    let mut diagnostic = Diagnostic::error(
        "LUAU_ANALYZER_FAILED",
        "Luau static analyzer did not complete",
        "The analyzer exited with a failure but reported nothing, so it never got as far as              checking types. This is a tool or environment problem, not a problem with the game              script; the script has not been type checked either way.",
    );
    diagnostic.facts = serde_json::json!({
        "tool": tool,
        "exit_code": exit_code,
        "files": files,
        "output": "",
    });
    diagnostic.likely_causes = vec![
        "an antivirus or endpoint agent stopped the analyzer process".to_string(),
        "the analyzer executable or the script was locked by another process".to_string(),
        "the analyzer crashed before producing output".to_string(),
    ];
    diagnostic.suggested_actions = vec![ActionSuggestion {
        action: "retry_type_check".to_string(),
        description: "Run the type check again. If it keeps failing with no output, check                           antivirus and file locks on the analyzer and the entry script."
            .to_string(),
        command: Some("game check --types --json".to_string()),
    }];
    Box::new(diagnostic)
}

/// The analyzer gives up on a script that takes more work than its fixed limit, and says so as a type error.
fn analyzer_gave_up(tool: String, files: Vec<String>, output: String) -> Box<Diagnostic> {
    let mut diagnostic = Diagnostic::error(
        "LUAU_ANALYZER_LIMIT",
        "The script is larger than the Luau analyzer works through",
        "luau-analyze stops at a fixed amount of work per script and reports \"Code is too complex to typecheck\". Nothing was found wrong, and the types have not been checked.",
    );
    diagnostic.facts = serde_json::json!({"tool": tool, "files": files, "output": output});
    diagnostic.suggested_actions = vec![
        ActionSuggestion {
            action: "split_script".to_string(),
            description: "Move parts of the script into modules loaded with require: the limit is per script.".to_string(),
            command: None,
        },
        ActionSuggestion {
            action: "raise_analyzer_limit".to_string(),
            description: "Or build luau-analyze from source with a larger LuauSolverConstraintLimit (Analysis/src/ConstraintSolver.cpp; the command line cannot set it), and name it in UNONE_LUAU_ANALYZER or pack it into the SDK with `game sdk pack --analyzer`.".to_string(),
            command: None,
        },
    ];
    Box::new(diagnostic)
}

/// What luau-analyze reported, led by its first real error.
fn type_check_failed(output: String, tool: String, exit_code: Option<i32>, files: Vec<String>) -> Box<Diagnostic> {
    // What to read first: the first real error, not a lint line printed before it.
    let issues: Vec<AnalyzerIssue> = output.lines().filter_map(parse_analyzer_issue).collect();
    if issues.iter().any(|issue| issue.message.contains("too complex to typecheck")) {
        return analyzer_gave_up(tool, files, output);
    }
    let first = issues.iter().find(|issue| issue.kind.ends_with("Error")).or(issues.first());
    let mut diagnostic = Diagnostic::error(
        "LUAU_TYPECHECK_FAILED",
        match first {
            Some(issue) => format!("{}: {}", issue.kind, issue.message),
            None => "Luau static analyzer found type or lint issues".to_string(),
        },
        match first {
            Some(issue) => format!(
                "luau-analyze reported {} issue(s); this one is at {}:{}:{}. Scripts must pass it before hot reload or running tests.",
                issues.len(), issue.file, issue.line, issue.column
            ),
            None => "The scripts pass the runtime contract but not official luau-analyze; fix the typecheck output before hot reload or running tests.".to_string(),
        },
    );
    diagnostic.source = first.map(|issue| SourceLocation { file: issue.file.clone(), line: Some(issue.line), column: Some(issue.column) });
    diagnostic.facts = serde_json::json!({
        "tool": tool,
        "exit_code": exit_code,
        "files": files,
        "issues": issues.iter().take(20).map(|issue| serde_json::json!({
            "file": issue.file, "line": issue.line, "column": issue.column,
            "kind": issue.kind, "message": issue.message,
        })).collect::<Vec<_>>(),
        "output": output,
    });
    if let Some(member) = first.and_then(|issue| missing_api_member(&issue.message)) {
        diagnostic.suggested_actions.push(ActionSuggestion {
            action: "search_api".to_string(),
            description: format!("{member} is not part of that API; find the one that does this and use its exact name."),
            command: Some(format!("game api search \"{}\"", crate::suggest::words(member).join(" "))),
        });
    }
    diagnostic.suggested_actions.push(ActionSuggestion {
        action: "fix_typecheck".to_string(),
        description: "Fix the issues listed in facts.issues, then run the check again.".to_string(),
        command: Some("game check --types --json".to_string()),
    });
    Box::new(diagnostic)
}

/// One `file:line.col-line.col: Kind: message` line of `--formatter=gnu` output.
#[derive(Debug, PartialEq)]
struct AnalyzerIssue {
    file: String,
    line: u32,
    column: u32,
    kind: String,
    message: String,
}

fn parse_analyzer_issue(text: &str) -> Option<AnalyzerIssue> {
    // A Windows path has a colon of its own, so find the one before the position.
    for (colon, _) in text.match_indices(':') {
        let (span, detail) = text[colon + 1..].split_once(": ")?;
        let start = span.split_once('-').map_or(span, |(start, _)| start);
        let Some((line, column)) = start.split_once('.') else { continue };
        let (Ok(line), Ok(column)) = (line.parse(), column.parse()) else { continue };
        let (kind, message) = detail.split_once(": ")?;
        return Some(AnalyzerIssue { file: text[..colon].to_string(), line, column, kind: kind.to_string(), message: message.to_string() });
    }
    None
}

/// `isActionJustPressed` from "Key 'isActionJustPressed' not found in table 'InputApi'".
fn missing_api_member(message: &str) -> Option<&str> {
    let (member, table) = message.strip_prefix("Key '")?.split_once("' not found in table '")?;
    table.strip_suffix('\'')?.ends_with("Api").then_some(member)
}

fn analyzer_path() -> PathBuf {
    if let Ok(path) = env::var("UNONE_LUAU_ANALYZER") {
        return PathBuf::from(path);
    }
    let tool_name = if cfg!(windows) { "luau-analyze.exe" } else { "luau-analyze" };
    if let Ok(executable) = env::current_exe()
        && let Some(bin_dir) = executable.parent()
    {
        let packaged_tool = bin_dir.join(tool_name);
        if packaged_tool.is_file() {
            return packaged_tool;
        }
    }
    // Walk up from the working directory, not just look in it: an author
    // running the CLI from a subdirectory of the engine repository should get
    // the same analyzer as one standing at the root, rather than a silent
    // "analyzer not found" that depends on where they happened to be.
    if let Ok(cwd) = env::current_dir() {
        for root in cwd.ancestors() {
            let candidate = root.join(".toolcache/luau-0.734").join(tool_name);
            if candidate.is_file() {
                return candidate;
            }
        }
    }
    PathBuf::from("luau-analyze")
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::tempdir;

    #[test]
    fn a_generated_entry_script_is_checked_in_the_typed_text_it_names() {
        let dir = tempdir().unwrap();
        fs::create_dir(dir.path().join("scripts")).unwrap();
        fs::write(dir.path().join("scripts/main.luau"), "return {}").unwrap();
        let read = |config: &str| {
            fs::write(dir.path().join("project.unone.json"), config).unwrap();
            let (config, paths) = crate::project_paths::ProjectPaths::discover(dir.path()).unwrap();
            super::typed_script(&config, &paths).map(|path| path.strip_prefix(&paths.root).unwrap().to_string_lossy().replace('\\', "/"))
        };
        assert_eq!(read(r#"{"name":"t"}"#).unwrap(), "scripts/main.luau");
        let declared = r#"{"name":"t","types_script":"types/main.luau"}"#;
        assert_eq!(read(declared).unwrap_err().code, "TYPES_SCRIPT_NOT_FOUND", "a missing file must not pass for a checked one");
        fs::create_dir(dir.path().join("types")).unwrap();
        fs::write(dir.path().join("types/main.luau"), "return {}").unwrap();
        assert_eq!(read(declared).unwrap(), "types/main.luau");
        let config: crate::ProjectConfig = serde_json::from_str(declared).unwrap();
        assert!(serde_json::to_value(&config).unwrap().get("types_script").is_none(), "an export carries no authoring setting");
    }

    #[test]
    fn an_analyzer_that_gave_up_is_not_called_a_type_error() {
        let output = "main.luau:1.1-1.9: TypeError: Code is too complex to typecheck! Consider simplifying the code around this area";
        let error =
            super::classify_analyzer_result(false, Some(1), output.into(), "luau-analyze".into(), vec!["main.luau".into()]).unwrap_err();
        assert_eq!(error.code, "LUAU_ANALYZER_LIMIT");
    }

    /// The type gate silently passed for every project because the engine handed
    /// luau-analyze a canonicalized `\\\\?\\` path it cannot open, and a tool that
    /// opens nothing exits 0 with nothing to say. Nothing caught it, because no
    /// test ever proved the gate could still fail.
    #[test]
    fn the_type_gate_still_rejects_a_script_with_a_type_error() {
        let analyzer = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.toolcache/luau-0.734/luau-analyze.exe");
        if !analyzer.is_file() {
            eprintln!("skipped: no analyzer at {}", analyzer.display());
            return;
        }
        let dir = tempdir().unwrap();
        let bad = dir.path().join("bad.luau");
        fs::write(&bad, "--!strict\nlocal x: number = \"text\"\nreturn x\n").unwrap();
        // Canonicalize on purpose: this is the shape the engine really passes.
        let canonical = fs::canonicalize(&bad).unwrap();
        let error = super::run_luau_analyzer_with(&analyzer, &canonical).expect_err("a script with a type error must not pass the gate");
        assert_eq!(error.code, "LUAU_TYPECHECK_FAILED", "{error:?}");
        assert!(
            error.facts["output"].as_str().is_some_and(|output| output.contains("TypeError")),
            "the failure must carry the analyzer own message: {:?}",
            error.facts
        );

        let good = dir.path().join("good.luau");
        fs::write(&good, "--!strict\nlocal x: number = 1\nreturn x\n").unwrap();
        let report = super::run_luau_analyzer_with(&analyzer, &fs::canonicalize(&good).unwrap()).unwrap();
        assert!(report.passed);
    }

    #[test]
    fn the_analyzer_argument_drops_the_extended_length_prefix() {
        let prefixed = "\\\\?\\D:\\game\\main.luau";
        assert_eq!(super::analyzer_argument(std::path::Path::new(prefixed)), "D:\\game\\main.luau");

        let unc = "\\\\?\\UNC\\server\\share\\main.luau";
        assert_eq!(super::analyzer_argument(std::path::Path::new(unc)), "\\\\server\\share\\main.luau");

        assert_eq!(super::analyzer_argument(std::path::Path::new("scripts/main.luau")), "scripts/main.luau");
    }

    /// Measured against the real analyzer: a good script exits 0 with no output,
    /// a genuine type error exits 1 carrying the TypeError text. So a failing
    /// exit with nothing to say is the tool dying, never a type error, and the
    /// author must not be told to fix a script that was never checked.
    #[test]
    fn a_type_error_is_stated_in_the_summary_with_its_location() {
        let output = "C:/game/scripts/main.luau:3.1-3.5: LocalUnused: Variable 'x' is never used\n\
            C:/game/scripts/helper.luau:1018.8-1018.36: TypeError: Key 'isActionJustPressed' not found in table 'InputApi'\n\
            a line that is not an issue"
            .to_string();
        let error = super::classify_analyzer_result(false, Some(1), output, "tool".to_string(), Vec::new())
            .expect_err("a reported type error fails");
        assert_eq!(error.code, "LUAU_TYPECHECK_FAILED");
        assert_eq!(
            error.summary, "TypeError: Key 'isActionJustPressed' not found in table 'InputApi'",
            "the error, not the lint before it"
        );
        assert!(error.explanation.contains("2 issue(s)"), "{}", error.explanation);
        let source = error.source.as_ref().expect("the issue's location");
        assert_eq!((source.file.as_str(), source.line, source.column), ("C:/game/scripts/helper.luau", Some(1018), Some(8)));
        assert_eq!(error.facts["issues"].as_array().unwrap().len(), 2);
        assert_eq!(error.suggested_actions[0].command.as_deref(), Some(r#"game api search "is action just pressed""#));

        let other = super::classify_analyzer_result(
            false,
            Some(1),
            "main.luau:2.19-2.32: TypeError: Expected 'number', but got 'string'".to_string(),
            "tool".to_string(),
            Vec::new(),
        )
        .expect_err("a reported type error fails");
        assert_eq!(other.summary, "TypeError: Expected 'number', but got 'string'");
        assert_eq!(other.suggested_actions[0].action, "fix_typecheck", "only a missing API member points at the API search");

        let unparsed = super::classify_analyzer_result(false, Some(1), "something unexpected".to_string(), "tool".to_string(), Vec::new())
            .expect_err("output means it failed");
        assert_eq!(unparsed.summary, "Luau static analyzer found type or lint issues");
        assert!(unparsed.source.is_none());
    }

    #[test]
    fn an_analyzer_that_fails_silently_is_not_reported_as_a_type_error() {
        let tool = "luau-analyze".to_string();
        let files = vec!["scripts/main.luau".to_string()];

        let passed =
            super::classify_analyzer_result(true, Some(0), String::new(), tool.clone(), files.clone()).expect("a successful run passes");
        assert!(passed.passed);

        let type_error = super::classify_analyzer_result(
            false,
            Some(1),
            "main.luau:2.19-2.32: TypeError: Expected 'number', but got 'string'".to_string(),
            tool.clone(),
            files.clone(),
        )
        .expect_err("a reported type error still fails");
        assert_eq!(type_error.code, "LUAU_TYPECHECK_FAILED");

        let tool_failure =
            super::classify_analyzer_result(false, Some(1), String::new(), tool, files).expect_err("a silent failure still fails the gate");
        assert_eq!(tool_failure.code, "LUAU_ANALYZER_FAILED", "a silent analyzer failure must not be blamed on the script");
        assert!(!tool_failure.suggested_actions.is_empty(), "a tool failure must say what to do next");
        assert!(!tool_failure.likely_causes.is_empty(), "a tool failure must name what tends to cause it");
    }
}
