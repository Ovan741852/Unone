//! The layout gate: run the project to a declared screen and check the UI
//! tree it publishes.
use super::*;
use crate::{layout::LayoutReport, project::UiPreviewSpec};

/// Run the project to a screen and check the layout it publishes.
pub(super) fn layout_step(
    project_root: &Path,
    preview: Option<&UiPreviewSpec>,
    root: &Path,
    required: bool,
) -> VerifyStep {
    let name = match preview {
        Some(preview) => format!("layout:{}", preview.name),
        None => "layout".to_string(),
    };
    let frames = preview.map(|preview| preview.frames).unwrap_or(1);
    let seed = preview.map(|preview| preview.seed).unwrap_or(42);
    let save_fixture = preview.and_then(|preview| preview.save_fixture.as_deref());
    let command = preview_command(preview, frames, seed);
    let command = command.as_str();
    let failed = |summary: &str, diagnostics: Vec<Diagnostic>| {
        step(&name, command, resolve_status(false, required), summary, diagnostics)
    };
    let sequence = match read_input_sequence(preview, root) {
        Ok(sequence) => sequence,
        Err(diagnostic) => return failed("the declared input sequence could not be read", vec![*diagnostic]),
    };
    let mut runtime = match EngineRuntime::load_ui_preview(project_root, seed, save_fixture) {
        Ok(runtime) => runtime,
        Err(diagnostic) => return failed("the project could not be loaded to draw its screen", vec![*diagnostic]),
    };
    let run = if sequence.is_empty() {
        runtime.run(frames, seed)
    } else {
        runtime.run_with_input_sequence(frames, seed, &sequence)
    };
    if !run.ok {
        return failed("the project could not reach this screen", run.diagnostics);
    }
    let Some(tree) = runtime.observe().presented_ui() else {
        return step(
            &name,
            command,
            StepStatus::NotApplicable,
            "the game publishes no UI tree",
            Vec::new(),
        );
    };
    let mut report = layout::inspect(
        &tree,
        layout::DEFAULT_LAYOUT_COLS,
        layout::DEFAULT_LAYOUT_ROWS,
    );
    if let Err(diagnostic) = apply_overlap_policy(preview, root, &mut report) {
        return failed("the declared art overlap policy could not be applied", vec![*diagnostic]);
    }
    step(
        &name,
        command,
        resolve_status(report.readable, required),
        findings_summary(&report),
        finding_diagnostics(&report),
    )
}

/// The command that reruns this gate on its own.
fn preview_command(preview: Option<&UiPreviewSpec>, frames: u64, seed: u64) -> String {
    let policy_arg = preview
        .and_then(|preview| preview.overlap_policy.as_deref())
        .map(|path| format!(" --overlap-policy {path}"))
        .unwrap_or_default();
    let fixture_arg = preview
        .and_then(|preview| preview.save_fixture.as_deref())
        .map(|path| format!(" --save-fixture {path:?}"))
        .unwrap_or_default();
    match preview.and_then(|preview| preview.input_sequence.as_deref()) {
        Some(sequence) => format!(
            "game ui preview --strict --frames {frames} --seed {seed} --input-sequence {sequence}{policy_arg}{fixture_arg}"
        ),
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
        .and_then(|text| {
            serde_json::from_str::<Vec<InputFrame>>(&text).map_err(|error| error.to_string())
        })
        .map_err(|error| {
            Box::new(Diagnostic::error(
                "INPUT_SEQUENCE_INVALID",
                "Could not read the input sequence declared by ui_previews",
                format!("{path}: {error}"),
            ))
        })
}

/// Applies the art overlap policy the preview declares, if any.
fn apply_overlap_policy(
    preview: Option<&UiPreviewSpec>,
    root: &Path,
    report: &mut LayoutReport,
) -> Result<(), Box<Diagnostic>> {
    let Some(path) = preview.and_then(|preview| preview.overlap_policy.as_deref()) else {
        return Ok(());
    };
    std::fs::read_to_string(root.join(path))
        .map_err(|error| error.to_string())
        .and_then(|text| {
            serde_json::from_str::<serde_json::Value>(&text).map_err(|error| error.to_string())
        })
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
            let mut diagnostic = Diagnostic::error(
                finding.code.clone(),
                "UI layout has structural problems",
                finding.detail.clone(),
            );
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
    format!(
        "{} findings; nodes: {}",
        report.findings.len(),
        report
            .nodes
            .iter()
            .map(|node| node.id.clone())
            .collect::<Vec<_>>()
            .join(", ")
    )
}
