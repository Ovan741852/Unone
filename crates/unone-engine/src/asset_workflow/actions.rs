//! The next safe workflow steps for a described asset, as manual steps and
//! `game` commands that list what each waits on.
use std::path::Path;

use crate::asset::AssetSpec;

use super::{AssetActiveReport, AssetAuthoringFileReport, AssetPublicationReport, AssetWorkflowAction};

/// The steps from the authoring files and active observation to fresh,
/// readable active bytes, in order.
pub(super) fn required_next_actions(
    root: &Path,
    selected: &AssetSpec,
    authoring_files: &[AssetAuthoringFileReport],
    active: &AssetActiveReport,
    publication: &AssetPublicationReport,
) -> Vec<AssetWorkflowAction> {
    let project = root.display().to_string();
    let mut actions = Vec::new();
    let authoring_ready = authoring_files
        .iter()
        .all(|file| file.exists && file.sha256.is_some() && file.size_bytes.is_some());
    let active_corrupt = active
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == "BUNDLE_ACTIVE_GENERATION_UNREADABLE");
    if !authoring_ready {
        actions.push(manual_action(
            "authoring_files_ready",
            "Have the AI or author complete or fix the primary and companion authoring files; init does not create art.",
            Vec::new(),
        ));
    }
    if active_corrupt {
        actions.push(manual_action(
            "repair_active_generation_record",
            "The latest native-local active generation record cannot be read; diagnose and repair that record through the host first. Do not assume pack, strict, or install will repair it, and do not clear the cache as a first response.",
            if authoring_ready {
                Vec::new()
            } else {
                vec!["authoring_files_ready".to_string()]
            },
        ));
    }
    let mut pack_prerequisites = Vec::new();
    if !authoring_ready {
        pack_prerequisites.push("authoring_files_ready".to_string());
    }
    if active_corrupt {
        pack_prerequisites.push("repair_active_generation_record".to_string());
    }
    if publication.matches_authoring != Some(true) {
        publish_actions(&project, selected, authoring_files, pack_prerequisites, &mut actions);
    } else {
        for file in authoring_files {
            actions.push(read_action(
                &project,
                selected,
                file,
                "Active bytes match authoring; if the host needs a file, read it with an explicit read export.",
                Vec::new(),
                true,
            ));
        }
    }
    actions
}

/// Pack, strict inspection, install, describe and then a read of each file,
/// each step waiting on the one before.
fn publish_actions(
    project: &str,
    selected: &AssetSpec,
    authoring_files: &[AssetAuthoringFileReport],
    pack_prerequisites: Vec<String>,
    actions: &mut Vec<AssetWorkflowAction>,
) {
    actions.push(command_action(
        "bundle_pack",
        "Regenerate the bundle from the current authoring manifest/source; pack is the first mechanical step for initial creation or after content changes and is not blocked by strict inspection.",
        vec!["--project", project, "bundle", "pack", "--json"],
        pack_prerequisites.clone(),
        pack_prerequisites.is_empty(),
    ));
    let strict_prerequisites = after(pack_prerequisites, "bundle_pack");
    actions.push(command_action(
        "asset_inspect_strict",
        "After pack, verify static main-scene references, manifest sources, and bundle declarations; dynamic Luau references remain out of scope.",
        vec!["--project", project, "asset", "inspect", "--strict", "--json"],
        strict_prerequisites.clone(),
        false,
    ));
    let install_prerequisites = after(strict_prerequisites, "asset_inspect_strict");
    actions.push(command_action(
        "bundle_install_all",
        "After strict inspection passes, activate the complete generation at once; the query does not install bundles individually or clear the cache.",
        vec!["--project", project, "bundle", "install", "--all", "--json"],
        install_prerequisites.clone(),
        false,
    ));
    let describe_prerequisites = after(install_prerequisites, "bundle_install_all");
    actions.push(command_action(
        "asset_describe",
        "After activation, capture the same native-local observation again to confirm AssetSpec and primary/companion byte freshness.",
        vec!["--project", project, "asset", "describe", "--id", selected.id.as_str(), "--json"],
        describe_prerequisites,
        false,
    ));
    for file in authoring_files {
        actions.push(read_action(
            project,
            selected,
            file,
            "Read only confirmed native-local verified bytes; describe argv has no output path, and a read export is not an authoring source.",
            vec!["asset_describe".to_string()],
            false,
        ));
    }
}

/// `prerequisites` with `step` added last.
fn after(mut prerequisites: Vec<String>, step: &str) -> Vec<String> {
    prerequisites.push(step.to_string());
    prerequisites
}

/// `game asset read` for one authoring file, the primary or a companion.
fn read_action(
    project: &str,
    selected: &AssetSpec,
    file: &AssetAuthoringFileReport,
    reason: &str,
    prerequisites: Vec<String>,
    ready: bool,
) -> AssetWorkflowAction {
    let action = if file.role == "primary" {
        "asset_read_primary"
    } else {
        "asset_read_companion"
    };
    let mut argv = vec!["--project", project, "asset", "read", "--id", selected.id.as_str()];
    if file.role != "primary" {
        argv.push("--file");
        argv.push(file.path.as_str());
    }
    argv.push("--json");
    command_action(action, reason, argv, prerequisites, ready)
}

fn manual_action(action: &str, reason: &str, prerequisites: Vec<String>) -> AssetWorkflowAction {
    AssetWorkflowAction {
        action: action.to_string(),
        kind: "manual".to_string(),
        reason: reason.to_string(),
        executable: None,
        argv: Vec::new(),
        ready: prerequisites.is_empty(),
        status: if prerequisites.is_empty() {
            "manual_required".to_string()
        } else {
            "blocked".to_string()
        },
        prerequisites,
    }
}

fn command_action(
    action: &str,
    reason: &str,
    argv: Vec<&str>,
    prerequisites: Vec<String>,
    ready: bool,
) -> AssetWorkflowAction {
    let ready = ready && prerequisites.is_empty();
    AssetWorkflowAction {
        action: action.to_string(),
        kind: "command".to_string(),
        reason: reason.to_string(),
        executable: Some("game".to_string()),
        argv: argv.into_iter().map(str::to_string).collect(),
        ready,
        status: if ready {
            "ready".to_string()
        } else {
            "blocked".to_string()
        },
        prerequisites,
    }
}
