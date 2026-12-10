//! The asset as the native-local active generation holds it, and whether its
//! spec and bytes match the authoring files.
use std::path::Path;

use crate::{
    asset::{AssetSpec, load_active_asset_manifest},
    bundle::{BundleManager, digest_bytes, read_asset_from_archive},
    diagnostics::Diagnostic,
};

use super::{AssetActiveFileReport, AssetActiveReport, AssetAuthoringFileReport, AssetPublicationReport};

/// One active observation: its report and, when the active generation
/// declares the asset, the active spec.
#[derive(Debug, Clone)]
pub(super) struct ActiveComparison {
    pub(super) report: AssetActiveReport,
    pub(super) spec: Option<AssetSpec>,
}

/// Reads `selected` from the active generation between two observation
/// tokens. A file that cannot be read is reported unverified with why.
pub(super) fn observe_active(
    root: &Path,
    selected: &AssetSpec,
    authoring_files: &[AssetAuthoringFileReport],
) -> ActiveComparison {
    let mut report = AssetActiveReport {
        scope: "native_local".to_string(),
        generation: None,
        asset_manifest_json_pointer: None,
        asset: None,
        files: Vec::new(),
        diagnostics: Vec::new(),
        observation_token_before: None,
        observation_token_after: None,
        observation_consistent: false,
    };
    let manager = match open_observation(root, &mut report) {
        Ok(manager) => manager,
        Err(diagnostic) => {
            let diagnostic = *diagnostic;
            report.diagnostics.push(diagnostic.clone());
            fill_active_failures(&mut report, authoring_files, Some(&diagnostic));
            return ActiveComparison { report, spec: None };
        }
    };
    match manager.active_generation() {
        Ok(generation) => report.generation = generation,
        Err(diagnostic) => push_active_diagnostic(&mut report, *diagnostic),
    }

    let active_spec = if report.generation.is_some() {
        active_spec(root, &manager, selected, &mut report)
    } else {
        None
    };
    if let Some(active) = active_spec.as_ref() {
        report.asset = Some(active.clone());
        read_active_files(&manager, active, &mut report);
    } else {
        let diagnostic = report.diagnostics.last().cloned().unwrap_or_else(|| {
            Diagnostic::error(
                "BUNDLE_GENERATION_MISMATCH",
                "No active asset generation is available to describe",
                "First have the host install and activate a generation that includes the asset manifest.",
            )
        });
        push_active_diagnostic(&mut report, diagnostic.clone());
        fill_active_failures(&mut report, authoring_files, Some(&diagnostic));
    }

    close_observation(&manager, &mut report);
    ActiveComparison {
        report,
        spec: active_spec,
    }
}

/// The project's bundle manager, with the observation token taken before
/// anything is read.
fn open_observation(
    root: &Path,
    report: &mut AssetActiveReport,
) -> Result<BundleManager, Box<Diagnostic>> {
    let manager = BundleManager::from_project(root)?;
    report.observation_token_before = Some(manager.observation_token()?);
    Ok(manager)
}

/// The active generation's spec for `selected`, with its JSON pointer noted,
/// or `None` with the reason added to the report.
fn active_spec(
    root: &Path,
    manager: &BundleManager,
    selected: &AssetSpec,
    report: &mut AssetActiveReport,
) -> Option<AssetSpec> {
    let manifest = match load_active_asset_manifest(root, manager) {
        Ok(manifest) => manifest,
        Err(diagnostic) => {
            push_active_diagnostic(report, *diagnostic);
            return None;
        }
    };
    let Some((index, candidate)) = manifest
        .assets
        .iter()
        .enumerate()
        .find(|(_, candidate)| candidate.id == selected.id)
    else {
        push_active_diagnostic(
            report,
            Diagnostic::error(
                "ASSET_ACTIVE_ID_MISSING",
                "The active asset manifest has no requested asset id",
                format!("The active generation does not declare asset '{}'.", selected.id),
            ),
        );
        return None;
    };
    report.asset_manifest_json_pointer = Some(format!("/assets/{index}"));
    Some(candidate.clone())
}

/// Reads the active spec's primary and companion bytes from its bundle into
/// the report, verified or with the reason they could not be read.
fn read_active_files(manager: &BundleManager, active: &AssetSpec, report: &mut AssetActiveReport) {
    let mut entries = Vec::with_capacity(active.files.len() + 1);
    entries.push((active.source.clone(), "primary".to_string()));
    entries.extend(
        active
            .files
            .iter()
            .cloned()
            .map(|path| (path, "companion".to_string())),
    );
    let archive = manager.read_active_bundle(&active.bundle);
    for (path, role) in entries {
        let mut spec = active.clone();
        spec.source = path.clone();
        let bytes = match archive.as_ref() {
            Ok(archive) => read_asset_from_archive(archive, &spec),
            Err(diagnostic) => Err(diagnostic.clone()),
        };
        match bytes {
            Ok(bytes) => report.files.push(AssetActiveFileReport {
                path,
                role,
                verified: true,
                size_bytes: Some(bytes.len() as u64),
                sha256: Some(digest_bytes(&bytes)),
                diagnostic: None,
            }),
            Err(diagnostic) => {
                push_active_diagnostic(report, (*diagnostic).clone());
                report.files.push(AssetActiveFileReport {
                    path,
                    role,
                    verified: false,
                    size_bytes: None,
                    sha256: None,
                    diagnostic: Some(*diagnostic),
                });
            }
        }
    }
}

/// Takes the observation token again: the report is consistent only when
/// the token did not change while the asset was read.
fn close_observation(manager: &BundleManager, report: &mut AssetActiveReport) {
    match manager.observation_token() {
        Ok(token) => report.observation_token_after = Some(token),
        Err(diagnostic) => push_active_diagnostic(report, *diagnostic),
    }
    report.observation_consistent = match (
        report.observation_token_before.as_deref(),
        report.observation_token_after.as_deref(),
    ) {
        (Some(before), Some(after)) if before == after => true,
        (Some(_), Some(_)) => {
            push_active_diagnostic(
                report,
                Diagnostic::error(
                    "ASSET_OBSERVATION_CHANGED",
                    "The active observation changed during describe",
                    "The query does not combine freshness data from different generations; run describe again after the host finishes writing.",
                ),
            );
            false
        }
        _ => false,
    };
}

fn fill_active_failures(
    report: &mut AssetActiveReport,
    authoring_files: &[AssetAuthoringFileReport],
    diagnostic: Option<&Diagnostic>,
) {
    if !report.files.is_empty() {
        return;
    }
    for file in authoring_files {
        report.files.push(AssetActiveFileReport {
            path: file.path.clone(),
            role: file.role.clone(),
            verified: false,
            size_bytes: None,
            sha256: None,
            diagnostic: diagnostic.cloned(),
        });
    }
}

fn push_active_diagnostic(report: &mut AssetActiveReport, diagnostic: Diagnostic) {
    let duplicate = report.diagnostics.iter().any(|existing| {
        existing.code == diagnostic.code
            && existing.summary == diagnostic.summary
            && existing.explanation == diagnostic.explanation
    });
    if !duplicate {
        report.diagnostics.push(diagnostic);
    }
}

/// Whether the active spec and bytes match authoring, with the reasons.
pub(super) fn publication_report(
    selected: &AssetSpec,
    authoring_files: &[AssetAuthoringFileReport],
    active: &ActiveComparison,
) -> AssetPublicationReport {
    let mut publication = AssetPublicationReport {
        scope: "selected_asset_native_local".to_string(),
        matches_authoring: None,
        asset_spec_matches: None,
        primary_bytes_match: None,
        companion_bytes_match: None,
        bytes_match: None,
        reasons: Vec::new(),
    };
    if let Some(reason) = comparison_blocked(selected, authoring_files, active, &mut publication) {
        publication.reasons.push(reason.to_string());
        return publication;
    }

    let (primary_match, companion_match) = compare_bytes(authoring_files, &active.report.files);
    let bytes_match = primary_match == Some(true) && companion_match == Some(true);
    publication.primary_bytes_match = primary_match;
    publication.companion_bytes_match = companion_match;
    publication.bytes_match = Some(bytes_match);
    publication.matches_authoring = Some(bytes_match);
    if bytes_match {
        publication
            .reasons
            .push("active AssetSpec and primary/companion verified bytes match authoring".to_string());
    } else {
        publication
            .reasons
            .push("one or more primary/companion verified bytes differ from authoring".to_string());
    }
    publication
}

/// Why the bytes cannot be compared, if they cannot. A spec that differs is
/// recorded on `publication` as not matching.
fn comparison_blocked(
    selected: &AssetSpec,
    authoring_files: &[AssetAuthoringFileReport],
    active: &ActiveComparison,
    publication: &mut AssetPublicationReport,
) -> Option<&'static str> {
    if !active.report.observation_consistent {
        return Some("active observation is missing or inconsistent");
    }
    let Some(active_spec) = active.spec.as_ref() else {
        return Some("native-local active asset spec is unavailable");
    };
    let spec_matches = active_spec == selected;
    publication.asset_spec_matches = Some(spec_matches);
    if !spec_matches {
        publication.matches_authoring = Some(false);
        return Some("active AssetSpec differs from the authoring manifest");
    }
    if authoring_files
        .iter()
        .any(|file| file.sha256.is_none() || file.size_bytes.is_none())
    {
        return Some("one or more authoring primary/companion files cannot be verified");
    }
    if active.report.files.iter().any(|file| !file.verified) {
        return Some("one or more active primary/companion reads failed verification");
    }
    None
}

/// Whether the primary, and all the companions, match their active bytes.
/// The primary is `None` when no authoring hash was compared.
fn compare_bytes(
    authoring_files: &[AssetAuthoringFileReport],
    active_files: &[AssetActiveFileReport],
) -> (Option<bool>, Option<bool>) {
    let mut primary_match = None;
    let mut companion_match = Some(true);
    for file in authoring_files {
        let Some(authoring_hash) = file.sha256.as_deref() else {
            continue;
        };
        let Some(active_file) = active_files
            .iter()
            .find(|candidate| candidate.path == file.path && candidate.role == file.role)
        else {
            if file.role == "primary" {
                primary_match = Some(false);
            } else {
                companion_match = Some(false);
            }
            continue;
        };
        let matches = active_file.verified
            && active_file.sha256.as_deref() == Some(authoring_hash)
            && active_file.size_bytes == file.size_bytes;
        if file.role == "primary" {
            primary_match = Some(matches);
        } else if !matches {
            companion_match = Some(false);
        }
    }
    (primary_match, companion_match)
}
