//! Project preparation orchestration for Web and Windows launchers.
//!
//! This is a CLI/tooling contract, not an engine or gameplay primitive.  The
//! project owns its Luau and assets; Core only verifies them, selects a trusted
//! runtime, and returns a launch descriptor for a host to execute without a
//! shell.

use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
};
use unone_engine::{Diagnostic, EngineResult};

use crate::{sdk, sync};

mod diagnostics;
use diagnostics::{preflight_diagnostic, prepare_diagnostic, retarget_to_preflight};

pub(crate) const SCHEMA: &str = "unone.project-prepare.v1";
pub(crate) const PREFLIGHT_SCHEMA: &str = "unone.project-prepare-preflight.v1";

#[derive(Clone, Copy)]
struct RuntimeRequest<'a> {
    sdk_root: Option<&'a Path>,
    target: &'a str,
    id: Option<&'a str>,
    development: bool,
}

impl<'a> RuntimeRequest<'a> {
    fn args(self) -> Vec<&'a str> {
        let mut args = vec!["--target", self.target];
        if let Some(id) = self.id {
            args.extend(["--runtime-id", id]);
        }
        if self.development {
            args.push("--development");
        }
        args
    }
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct ProjectPrepareReport {
    pub schema: String,
    pub status: String,
    pub target: String,
    pub project: String,
    pub output: String,
    pub sync: Option<sync::ProjectSyncReport>,
    pub export: Option<Value>,
    pub runtime: Option<Value>,
    pub launch: Option<Value>,
}

impl ProjectPrepareReport {
    fn new(target: &str, project: &Path, output: &Path) -> Self {
        Self {
            schema: SCHEMA.to_string(),
            status: "starting".to_string(),
            target: target.to_string(),
            project: project.display().to_string(),
            output: output.display().to_string(),
            sync: None,
            export: None,
            runtime: None,
            launch: None,
        }
    }
}

/// Target/runtime/presentation discovery for a host that needs to show
/// availability before asking for a new output generation. It creates no
/// output; like every project reader it first refreshes out-of-date declared
/// imports.
pub(crate) fn project_preflight(
    project: &Path,
    sdk_root: Option<&Path>,
    target: &str,
    runtime_id: Option<&str>,
    development: bool,
) -> EngineResult<Value> {
    let request = RuntimeRequest { sdk_root, target, id: runtime_id, development };
    let mut value = json!({
        "schema": PREFLIGHT_SCHEMA,
        "status": "starting",
        "target": target,
        "project": project,
        "output": null,
        "runtime": null,
    });
    if let Some(unsupported) = unsupported_target(target, "Choose one of those targets.") {
        value["status"] = json!("unsupported");
        let diagnostic = retarget_to_preflight(unsupported, project, request);
        return EngineResult { ok: false, value: Some(value), diagnostics: vec![diagnostic], effects: Vec::new() };
    }
    match sdk::preflight(project, sdk_root, target, runtime_id, development) {
        Ok(selection) => {
            value["status"] = json!("compatible");
            value["runtime"] = selection.report();
            EngineResult::success(value)
        }
        Err(error) => {
            value["status"] = json!("incompatible");
            let diagnostic = preflight_diagnostic(
                "preflight",
                &error,
                project,
                request,
                "Fix the reported target, SDK/runtime, project system, or presentation issue; no output was created.",
            );
            EngineResult { ok: false, value: Some(value), diagnostics: vec![diagnostic], effects: Vec::new() }
        }
    }
}

/// Run read-only compatibility checks, then sync and export in their required
/// order.  A newly selected output is never treated as a cache: every export
/// writes a complete generation and launch verification hashes its executable.
pub(crate) fn project_prepare(
    project: &Path,
    sdk_root: Option<&Path>,
    target: &str,
    output: &Path,
    runtime_id: Option<&str>,
    development: bool,
    measure: bool,
) -> EngineResult<ProjectPrepareReport> {
    let request = RuntimeRequest { sdk_root, target, id: runtime_id, development };
    let output = match absolute_path(output) {
        Ok(path) => path,
        Err(error) => {
            return failed(
                ProjectPrepareReport::new(target, project, output),
                prepare_diagnostic(
                    "output",
                    &error,
                    project,
                    output,
                    request,
                    "Choose an output path whose parent directory can be resolved, then retry.",
                ),
            );
        }
    };
    let mut report = ProjectPrepareReport::new(target, project, &output);

    if let Some((status, diagnostic)) = rejected_request(target, &output) {
        report.status = status.to_string();
        return failed(report, diagnostic);
    }

    let selection = match sdk::preflight(project, sdk_root, target, runtime_id, development) {
        Ok(selection) => selection,
        Err(error) => {
            report.status = "preflight_failed".to_string();
            return failed(
                report,
                prepare_diagnostic(
                    "preflight",
                    &error,
                    project,
                    &output,
                    request,
                    "Inspect the reported target, SDK/runtime variant, project systems, and presentation settings; then retry.",
                ),
            );
        }
    };
    report.runtime = Some(selection.report());

    prepare_generation(report, project, &output, &selection, request, measure)
}

/// A target prepare does not support, or an output that already exists:
/// the status the report takes, and why.
fn rejected_request(target: &str, output: &Path) -> Option<(&'static str, Diagnostic)> {
    let choose = "Choose --target web or --target windows; Android packaging and iOS remain separate workflows.";
    if let Some(unsupported) = unsupported_target(target, choose) {
        return Some(("preflight_failed", unsupported));
    }
    if path_exists_including_link(output) {
        return Some((
            "output_rejected",
            Diagnostic::error(
                "PROJECT_PREPARE_OUTPUT_EXISTS",
                "Preparation output already exists",
                format!(
                    "{} is an existing file, directory, or link. Preparation only writes a new output generation; choose a new directory so an existing generation cannot be overwritten.",
                    output.display()
                ),
            ),
        ));
    }
    None
}

/// PROJECT_PREPARE_TARGET_UNSUPPORTED unless prepare and preflight support
/// `target`; `choose` ends the explanation.
fn unsupported_target(target: &str, choose: &str) -> Option<Diagnostic> {
    (!matches!(target, "web" | "windows")).then(|| {
        Diagnostic::error(
            "PROJECT_PREPARE_TARGET_UNSUPPORTED",
            "Project prepare target is unsupported",
            format!("project prepare supports only web and windows, not {target}. {choose}"),
        )
    })
}

/// Adds the export and what it warns of to the report.
fn note_export(result: &mut EngineResult<ProjectPrepareReport>, exported: &serde_json::Value) {
    result.diagnostics.extend(crate::font_subset::diagnostics(exported));
    result.diagnostics.extend(crate::export::scene_warnings(exported));
    result.diagnostics.extend(crate::export::scene_advice(exported));
    result.diagnostics.extend(crate::export::image_plan_warning(exported));
    result.diagnostics.extend(crate::export::safe_area_warning(exported));
    if let Some(report) = result.value.as_mut() {
        report.export = Some(exported.clone());
        // The exporter includes its own selection evidence. Keep the preflight
        // descriptor unless a future exporter adds richer verified fields.
        if let Some(selection_report) = exported.get("sdk_selection") {
            report.runtime = Some(selection_report.clone());
        }
    }
}

/// Sync the project, export a complete generation into the new output, then
/// verify what a host may launch from it.
fn prepare_generation(
    mut report: ProjectPrepareReport,
    project: &Path,
    output: &Path,
    selection: &sdk::SdkSelection,
    request: RuntimeRequest<'_>,
    measure: bool,
) -> EngineResult<ProjectPrepareReport> {
    let synchronized = sync::sync_project(project);
    report.sync = synchronized.value;
    let mut result = EngineResult::success(report);
    result.diagnostics.extend(synchronized.diagnostics);
    result.effects.extend(synchronized.effects);
    if !synchronized.ok {
        return sync_failed(result);
    }

    let exported = match sdk::export(
        project,
        output,
        request.sdk_root,
        request.target,
        request.id,
        request.development,
        crate::export::WebOptions { measure, single_files: false },
    ) {
        Ok(value) => value,
        Err(error) => {
            let diagnostic = prepare_diagnostic(
                "export",
                &error,
                project,
                output,
                request,
                "Fix the reported export input or runtime issue and retry with a new output directory.",
            );
            return stopped(result, "export_failed", diagnostic);
        }
    };
    note_export(&mut result, &exported);

    let launch = match launch_descriptor(selection, output, &exported, request.development) {
        Ok(launch) => launch,
        Err(error) => {
            let diagnostic = prepare_diagnostic(
                "launch",
                &error,
                project,
                output,
                request,
                "Keep the generated output for inspection, or remove it and retry after repairing the verified runtime/export manifest.",
            );
            return stopped(result, "launch_failed", diagnostic);
        }
    };
    mark_ready(&mut result, launch, output, request.target);
    result
}

/// The prepared output is ready: the report takes the launch and its root.
fn mark_ready(result: &mut EngineResult<ProjectPrepareReport>, launch: Value, output: &Path, target: &str) {
    let launch_root = launch.get("root").or_else(|| launch.get("cwd")).and_then(Value::as_str).map(str::to_string);
    if let Some(report) = result.value.as_mut() {
        report.status = "ready".to_string();
        if let Some(root) = launch_root {
            // `canonicalize` may use the Windows extended-path prefix. Keep
            // the top-level output and launch fields byte-for-byte consistent
            // for hosts that compare the authorized generation identity.
            report.output = root;
        }
        report.launch = Some(launch);
    }
    result.effects.push(format!("project prepared for {} in {}", target, output.display()));
}

/// Stop at a failed stage, the report taking that status.
fn stopped(mut result: EngineResult<ProjectPrepareReport>, status: &str, diagnostic: Diagnostic) -> EngineResult<ProjectPrepareReport> {
    if let Some(report) = result.value.as_mut() {
        report.status = status.to_string();
    }
    result.ok = false;
    result.diagnostics.push(diagnostic);
    result
}

fn launch_descriptor(selection: &sdk::SdkSelection, output: &Path, exported: &Value, development: bool) -> Result<Value> {
    ensure!(
        exported.get("sdk_selection") == Some(&selection.report()),
        coded!("PREPARE_SELECTION_CHANGED", "export did not retain the verified runtime selection")
    );
    let output = output.canonicalize().with_context(|| coded!("PREPARE_OUTPUT_MISSING", "exporter did not create its output directory"))?;
    match selection.host.id {
        "web" => {
            ensure!(
                exported["variant"] == if development { "development" } else { "production" },
                coded!("PREPARE_EXPORT_MANIFEST_INVALID", "web export variant does not match the selected runtime")
            );
            ensure!(output.join("index.html").is_file(), coded!("PREPARE_EXPORT_MANIFEST_INVALID", "web export is missing index.html"));
            Ok(json!({
                "kind": "static",
                "root": output,
                "entry": "index.html",
            }))
        }
        "windows" => {
            ensure!(!development, coded!("NATIVE_DEVELOPMENT_VARIANT_UNAVAILABLE"));
            native_launch(selection, &output)
        }
        other => bail!(coded!("PREPARE_TARGET_UNSUPPORTED", "{other}")),
    }
}

/// The verified runtime executable a host launches for a Windows export,
/// once export.json and the exported copy both match it.
fn native_launch(selection: &sdk::SdkSelection, output: &Path) -> Result<Value> {
    let export_manifest = read_export_manifest(output)?;
    ensure!(
        export_manifest["target"] == "windows"
            && export_manifest["profile"] == "release"
            && export_manifest["dev_tools"] == false
            && export_manifest["preview_tools"] == false,
        coded!("PREPARE_EXPORT_MANIFEST_INVALID", "Windows export manifest is not a release native package")
    );
    let verified = sdk::verified_windows_executable(selection)?;
    sdk::ensure_windows_runtime_executable_path(&verified.path)?;
    check_exported_executable(output, &export_manifest, &verified.relative, &verified.sha256)?;
    let root = output.display().to_string();
    let executable = verified.path.display().to_string();
    Ok(json!({
        "kind": "native",
        "executable": executable,
        "executable_source": "sdk-runtime",
        "args": ["--root", root],
        "cwd": root,
    }))
}

/// export.json lists the verified executable with its hash, and the exported
/// copy has those bytes and stays inside the output.
fn check_exported_executable(output: &Path, export_manifest: &Value, relative: &Path, expected_hash: &str) -> Result<()> {
    let relative_text = relative.to_string_lossy().replace('\\', "/");
    let entry = export_manifest["files"]
        .as_array()
        .and_then(|files| files.iter().find(|file| file["path"].as_str() == Some(relative_text.as_str())))
        .with_context(|| coded!("PREPARE_EXPORT_MANIFEST_INVALID", "verified executable is absent from export.json"))?;
    ensure!(
        entry["sha256"].as_str().is_some_and(|hash| hash.eq_ignore_ascii_case(expected_hash)),
        coded!("PREPARE_EXPORT_MANIFEST_INVALID", "export.json executable hash does not match runtime.json")
    );
    let exported_executable = output.join(relative);
    let bytes =
        fs::read(&exported_executable).with_context(|| coded!("PREPARE_EXECUTABLE_MISSING", "{}", exported_executable.display()))?;
    ensure!(
        digest(&bytes).eq_ignore_ascii_case(expected_hash),
        coded!("PREPARE_EXECUTABLE_HASH_MISMATCH", "exported executable is not the verified runtime")
    );
    let exported_executable =
        exported_executable.canonicalize().with_context(|| coded!("PREPARE_EXECUTABLE_MISSING", "executable cannot be resolved"))?;
    ensure!(exported_executable.starts_with(output), coded!("PREPARE_EXECUTABLE_PATH_INVALID", "executable escapes the output directory"));
    Ok(())
}

fn read_export_manifest(output: &Path) -> Result<Value> {
    serde_json::from_slice(
        &fs::read(output.join("export.json"))
            .with_context(|| coded!("PREPARE_EXPORT_MANIFEST_MISSING", "exporter did not write export.json"))?,
    )
    .with_context(|| coded!("PREPARE_EXPORT_MANIFEST_INVALID", "export.json is not valid JSON"))
}

fn absolute_path(path: &Path) -> Result<PathBuf> {
    if path.is_absolute() { Ok(path.to_path_buf()) } else { Ok(std::env::current_dir()?.join(path)) }
}

fn path_exists_including_link(path: &Path) -> bool {
    path.exists() || fs::symlink_metadata(path).is_ok()
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn failed(report: ProjectPrepareReport, diagnostic: Diagnostic) -> EngineResult<ProjectPrepareReport> {
    EngineResult { ok: false, value: Some(report), diagnostics: vec![diagnostic], effects: Vec::new() }
}

fn sync_failed(mut result: EngineResult<ProjectPrepareReport>) -> EngineResult<ProjectPrepareReport> {
    result.ok = false;
    if let Some(report) = result.value.as_mut() {
        report.status = "sync_failed".to_string();
    }
    result
}

#[cfg(test)]
mod tests {
    use super::diagnostics::diagnostic_command;
    use super::*;
    use std::io::Write;
    use tempfile::tempdir;

    fn write_file(path: &Path, bytes: &[u8]) {
        let mut file = fs::File::create(path).unwrap();
        file.write_all(bytes).unwrap();
    }

    #[test]
    fn existing_output_is_rejected_before_sdk_or_sync_work() {
        let project = tempdir().unwrap();
        let output = project.path().join("existing");
        fs::create_dir(&output).unwrap();
        let result = project_prepare(project.path(), None, "web", &output, None, false, false);
        assert!(!result.ok);
        assert_eq!(result.value.unwrap().status, "output_rejected");
        assert_eq!(result.diagnostics[0].code, "PROJECT_PREPARE_OUTPUT_EXISTS");
    }

    #[test]
    fn unsupported_target_is_rejected_before_any_sdk_or_sync_work() {
        let project = tempdir().unwrap();
        let result = project_prepare(project.path(), None, "android-x86_64", &project.path().join("output"), None, false, false);
        assert!(!result.ok);
        assert_eq!(result.value.unwrap().status, "preflight_failed");
        assert_eq!(result.diagnostics[0].code, "PROJECT_PREPARE_TARGET_UNSUPPORTED");
    }

    #[test]
    fn prepare_and_preflight_reject_an_unsupported_target_in_their_own_words() {
        let project = tempdir().unwrap();
        let prepared = project_prepare(project.path(), None, "ios", &project.path().join("output"), None, false, false);
        let checked = project_preflight(project.path(), None, "ios", None, false);
        assert_eq!(checked.value.unwrap()["status"], "unsupported");
        for (result, explanation) in [
            (
                &prepared.diagnostics[0],
                "project prepare supports only web and windows, not ios. Choose --target web or --target windows; Android packaging and iOS remain separate workflows.",
            ),
            (&checked.diagnostics[0], "project prepare supports only web and windows, not ios. Choose one of those targets."),
        ] {
            assert_eq!(result.code, "PROJECT_PREPARE_TARGET_UNSUPPORTED");
            assert_eq!(result.summary, "Project prepare target is unsupported");
            assert_eq!(result.explanation, explanation);
        }
        assert_eq!(checked.diagnostics[0].suggested_actions.last().unwrap().action, "retry_project_preflight");
    }

    #[test]
    fn sync_failure_is_never_ready_and_does_not_create_output() {
        let project = tempdir().unwrap();
        let output = project.path().join("new-generation");
        let report = ProjectPrepareReport::new("web", project.path(), &output);
        let result = sync_failed(EngineResult::success(report));
        let report = result.value.unwrap();

        assert!(!result.ok);
        assert_eq!(report.status, "sync_failed");
        assert!(report.launch.is_none());
        assert!(report.export.is_none());
        assert!(!output.exists());
    }

    #[test]
    fn preflight_is_read_only_and_recovery_has_a_concrete_target() {
        let project = tempdir().unwrap();
        let missing_sdk = project.path().join("missing-sdk");
        let before = fs::read_dir(project.path()).unwrap().count();
        let result = project_preflight(project.path(), Some(&missing_sdk), "windows", Some("windows-test"), true);
        let after = fs::read_dir(project.path()).unwrap().count();

        assert!(!result.ok);
        assert_eq!(result.value.unwrap()["status"], "incompatible");
        assert_eq!(before, after);
        let action = &result.diagnostics[0].suggested_actions[0];
        assert_eq!(action.action, "retry_project_preflight");
        let command = action.command.as_deref().unwrap();
        assert!(command.contains("--target windows"));
        assert!(command.contains("--sdk ") && command.contains(missing_sdk.to_str().unwrap()));
        assert!(command.contains("--runtime-id windows-test --development"));
        assert!(!command.contains("--output"));
        assert_eq!(result.diagnostics[0].facts["requested_sdk_root"], json!(missing_sdk));
    }

    #[test]
    fn non_selection_failures_preserve_the_explicit_sdk_in_both_retry_modes() {
        let project = tempdir().unwrap();
        let explicit_sdk = project.path().join("sdk-A");
        let output = project.path().join("new-output");
        let request = RuntimeRequest { sdk_root: Some(&explicit_sdk), target: "web", id: Some("web-dev"), development: true };
        for cause in ["SDK_HASH_MISMATCH: untrusted file", "FONT_SOURCE_MISSING: fonts/title.ttf"] {
            let error = anyhow::anyhow!(cause);
            let prepare =
                prepare_diagnostic("preflight", &error, project.path(), &output, request, "Repair the selected SDK or project input.");
            let preflight = preflight_diagnostic("preflight", &error, project.path(), request, "Repair the selected SDK or project input.");
            for diagnostic in [&prepare, &preflight] {
                assert_eq!(diagnostic.facts["requested_sdk_root"], json!(explicit_sdk));
                assert!(diagnostic.facts.get("runtime_selection").is_none());
                let command = diagnostic.suggested_actions.last().unwrap().command.as_deref().unwrap();
                assert!(command.contains("--sdk ") && command.contains(explicit_sdk.to_str().unwrap()), "{command}");
                assert!(command.contains("--target web --runtime-id web-dev --development"));
            }
            assert!(prepare.suggested_actions.last().unwrap().command.as_deref().unwrap().contains("--output"));
            assert!(!preflight.suggested_actions.last().unwrap().command.as_deref().unwrap().contains("--output"));
        }
        assert!(!output.exists());
        assert_eq!(fs::read_dir(project.path()).unwrap().count(), 0);
    }

    #[test]
    fn capability_failure_retains_structured_gaps_and_discovery_in_both_recovery_modes() {
        let project = tempdir().unwrap();
        let output = project.path().join("never-created");
        let mismatch = sdk::RuntimeUnavailable {
            sdk_root: project.path().join("trusted-sdk"),
            target: "web".into(),
            variant: "development".into(),
            requested_runtime_id: Some("web-dev".into()),
            required_systems: vec!["ui".into(), "save".into()],
            required_packages: std::collections::BTreeMap::from([("@unone/ui".into(), "0.1.0".into())]),
            available_runtimes: vec![sdk::RuntimeGap {
                id: "web-prod".into(),
                target: "web".into(),
                variant: "production".into(),
                compiled_systems: vec!["ui".into()],
                matches_target: true,
                runtime_packages: std::collections::BTreeMap::new(),
                matches_variant: false,
                matches_requested_id: false,
                missing_systems: vec!["save".into()],
                missing_packages: std::collections::BTreeMap::from([(
                    "@unone/ui".into(),
                    sdk::PackageVersionGap { expected: "0.1.0".into(), found: None },
                )]),
            }],
        };
        let error = anyhow::Error::new(mismatch).context("Compatibility selection failed");
        let explicit_sdk = project.path().join("sdk-alias");
        let request = RuntimeRequest { sdk_root: Some(&explicit_sdk), target: "web", id: Some("web-dev"), development: true };
        let before = fs::read_dir(project.path()).unwrap().count();
        let prepare = prepare_diagnostic("preflight", &error, project.path(), &output, request, "Review compatibility before retrying.");
        assert_eq!(prepare.code, "SDK_RUNTIME_UNAVAILABLE");
        let gaps = &prepare.facts["runtime_selection"];
        assert_eq!(gaps["required_systems"], json!(["ui", "save"]));
        assert_eq!(gaps["required_packages"], json!({"@unone/ui":"0.1.0"}));
        assert_eq!(gaps["available_runtimes"][0]["missing_packages"]["@unone/ui"], json!({"expected":"0.1.0","found":null}));
        assert_eq!(gaps["available_runtimes"][0]["missing_systems"], json!(["save"]));
        assert_eq!(gaps["available_runtimes"][0]["matches_variant"], false);
        let prepare_retry = prepare.suggested_actions.iter().find(|action| action.action == "retry_project_prepare").unwrap();
        let command = prepare_retry.command.as_deref().unwrap();
        assert!(command.contains("--sdk ") && command.contains(project.path().join("trusted-sdk").to_str().unwrap()));
        assert!(!command.contains("sdk-alias"));
        assert!(command.contains("--target web --runtime-id web-dev --development"));
        assert!(command.contains("--output ") && command.contains(output.to_str().unwrap()));
        assert!(!command.contains("<web|windows>"));

        let preflight = preflight_diagnostic("preflight", &error, project.path(), request, "Review compatibility before retrying.");
        assert_eq!(preflight.facts["runtime_selection"], *gaps);
        let actions = &preflight.suggested_actions;
        assert_eq!(
            actions.iter().map(|action| action.action.as_str()).collect::<Vec<_>>(),
            ["inspect_sdk_runtimes", "inspect_project_systems", "retry_project_preflight"]
        );
        let inspect = actions[0].command.as_deref().unwrap();
        assert!(inspect.contains("--sdk") && inspect.ends_with("sdk inspect --json"));
        assert!(actions[1].description.contains("only systems the game does not use"));
        let retry = actions[2].command.as_deref().unwrap();
        assert!(retry.contains("--sdk ") && retry.contains(project.path().join("trusted-sdk").to_str().unwrap()));
        assert_eq!(preflight.facts["requested_sdk_root"], json!(explicit_sdk));
        assert!(retry.contains("--target web --runtime-id web-dev --development"));
        for action in actions {
            let command = action.command.as_deref().unwrap();
            assert!(!command.contains("--output") && !command.contains("<not-created>") && !command.contains("systems set"));
        }
        assert_eq!(before, fs::read_dir(project.path()).unwrap().count());
        assert!(!output.exists());
    }

    #[test]
    fn portable_recovery_commands_resolve_the_cli_and_quote_shell_literals() {
        let command = diagnostic_command(&["--sdk", "SDK space/O'Brien $literal`tick; (data)", "--runtime-id", "runtime 'quoted' $id"]);
        let executable = std::env::current_exe().unwrap().to_string_lossy().into_owned();
        if cfg!(windows) {
            assert!(command.starts_with(&format!("& '{}' ", executable.replace('\'', "''"))));
            assert!(command.contains("--sdk 'SDK space/O''Brien $literal`tick; (data)'"));
            assert!(command.contains("--runtime-id 'runtime ''quoted'' $id'"));
        } else {
            assert!(command.starts_with(&format!("'{}' ", executable.replace('\'', "'\\''"))));
            assert!(command.contains("--sdk 'SDK space/O'\\''Brien $literal`tick; (data)'"));
            assert!(command.contains("--runtime-id 'runtime '\\''quoted'\\'' $id'"));
        }
        assert!(!command.starts_with("game "));
    }

    #[test]
    fn runtime_executable_must_be_a_single_hash_verified_exe() {
        let sdk = tempdir().unwrap();
        let runtime = sdk.path().join("runtime");
        fs::create_dir_all(&runtime).unwrap();
        let player = runtime.join("unone-native-player.exe");
        write_file(&player, b"player");
        let hash = digest(b"player");
        let selection = sdk::SdkSelection {
            sdk_root: sdk.path().to_path_buf(),
            templates_root: sdk.path().to_path_buf(),
            runtime_root: runtime.canonicalize().unwrap(),
            runtime_manifest: json!({
                "target": "windows",
                "executable": "unone-native-player.exe",
                "files": [{"path":"unone-native-player.exe", "sha256":hash}]
            }),
            host: crate::hosts::lookup("windows").unwrap(),
            runtime_id: "windows-production-test".to_string(),
            variant: "production".to_string(),
            engine_version: "0.1.0".to_string(),
        };
        let verified = sdk::verified_windows_executable(&selection).unwrap();
        assert_eq!(verified.relative, PathBuf::from("unone-native-player.exe"));
        assert_eq!(verified.path, player.canonicalize().unwrap());
        assert_eq!(verified.sha256, hash);
    }

    #[test]
    fn native_launch_uses_verified_sdk_runtime_and_checks_export_copy() {
        let sdk = tempdir().unwrap();
        let runtime = sdk.path().join("runtime");
        let output = sdk.path().join("output");
        fs::create_dir_all(&runtime).unwrap();
        fs::create_dir_all(&output).unwrap();
        let bytes = b"player";
        let player = runtime.join("unone-native-player.exe");
        write_file(&player, bytes);
        write_file(&output.join("unone-native-player.exe"), bytes);
        let hash = digest(bytes);
        let selection = sdk::SdkSelection {
            sdk_root: sdk.path().to_path_buf(),
            templates_root: sdk.path().to_path_buf(),
            runtime_root: runtime.canonicalize().unwrap(),
            runtime_manifest: json!({
                "target": "windows",
                "executable": "unone-native-player.exe",
                "files": [{"path":"unone-native-player.exe", "sha256":hash}]
            }),
            host: crate::hosts::lookup("windows").unwrap(),
            runtime_id: "windows-production-test".to_string(),
            variant: "production".to_string(),
            engine_version: "0.1.0".to_string(),
        };
        let output = output.canonicalize().unwrap();
        write_file(
            &output.join("export.json"),
            serde_json::to_vec(&json!({
                "target": "windows",
                "profile": "release",
                "dev_tools": false,
                "preview_tools": false,
                "files": [{"path":"unone-native-player.exe", "bytes":bytes.len(), "sha256":hash}]
            }))
            .unwrap()
            .as_slice(),
        );
        let exported = json!({"sdk_selection": selection.report()});
        let launch = launch_descriptor(&selection, &output, &exported, false).unwrap();
        assert_eq!(launch["kind"], "native");
        assert_eq!(launch["executable_source"], "sdk-runtime");
        assert_eq!(
            launch["executable"],
            selection.runtime_root.join("unone-native-player.exe").canonicalize().unwrap().display().to_string()
        );
        assert_eq!(launch["args"][0], "--root");
        assert_eq!(launch["args"][1], output.display().to_string());
        assert_eq!(launch["cwd"], output.display().to_string());
    }

    #[test]
    fn sdk_runtime_path_limit_has_actionable_error() {
        let path = PathBuf::from(format!("C:/{}", "runtime/".repeat(80)));
        let result = sdk::ensure_windows_runtime_executable_path(&path);
        let error = result.unwrap_err().to_string();
        assert!(error.contains("SDK_RUNTIME_EXECUTABLE_PATH_TOO_LONG"));
        assert!(error.contains("install the trusted SDK in a shallow directory"));
    }

    #[test]
    fn sdk_runtime_path_limit_counts_utf16_code_units() {
        let path = PathBuf::from(format!("C:/{}", "😀".repeat(130)));
        let error = sdk::ensure_windows_runtime_executable_path(&path).unwrap_err().to_string();
        assert!(error.contains("SDK_RUNTIME_EXECUTABLE_PATH_TOO_LONG"));
    }
}
