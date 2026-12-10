//! The Windows executable a hash-verified runtime declares, which a host may
//! launch.
use anyhow::{Context, Result, ensure};
use std::{
    fs,
    path::{Path, PathBuf},
};

use super::{SdkSelection, hash};

#[derive(Clone, Debug)]
pub(crate) struct VerifiedExecutable {
    pub(crate) relative: PathBuf,
    pub(crate) path: PathBuf,
    pub(crate) sha256: String,
}

/// Resolve the single Windows executable declared by a hash-verified runtime.
/// The canonical path must stay inside that runtime; this is the path a host
/// may launch, while the standalone export still carries its own copy.
pub(crate) fn verified_windows_executable(
    selection: &SdkSelection,
) -> Result<VerifiedExecutable> {
    ensure!(
        selection.runtime_manifest["target"] == "windows",
        "PREPARE_RUNTIME_DESCRIPTOR_INVALID: selected runtime is not a Windows runtime"
    );
    let declared = selection.runtime_manifest["executable"].as_str();
    let mut candidates = verified_executables(selection, declared)?;
    let candidate = if let Some(declared) = declared {
        ensure!(
            candidates.len() == 1,
            "PREPARE_RUNTIME_DESCRIPTOR_INVALID: declared executable is not a verified .exe file"
        );
        ensure!(
            normalize_runtime_file(&candidates[0].relative) == declared,
            "PREPARE_RUNTIME_DESCRIPTOR_INVALID: declared executable is not the verified runtime file"
        );
        candidates.pop().unwrap()
    } else {
        ensure!(
            candidates.len() == 1,
            "PREPARE_EXECUTABLE_AMBIGUOUS: verified Windows runtime must declare exactly one .exe"
        );
        candidates.pop().unwrap()
    };
    Ok(candidate)
}

/// The runtime's .exe files (only the declared one, when it declares one),
/// each inside the runtime and matching its declared hash.
fn verified_executables(selection: &SdkSelection, declared: Option<&str>) -> Result<Vec<VerifiedExecutable>> {
    let files = selection.runtime_manifest["files"]
        .as_array()
        .context("PREPARE_RUNTIME_DESCRIPTOR_INVALID: Windows runtime.json has no files")?;
    let mut candidates = Vec::new();
    for file in files {
        let path = file["path"]
            .as_str()
            .context("PREPARE_RUNTIME_DESCRIPTOR_INVALID: runtime file path is missing")?;
        let expected_hash = file["sha256"]
            .as_str()
            .context("PREPARE_RUNTIME_DESCRIPTOR_INVALID: runtime file hash is missing")?;
        let relative = safe_runtime_file(path)?;
        if relative
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("exe"))
        {
            if declared
                .is_some_and(|declared| normalize_runtime_file(&relative) != declared)
            {
                continue;
            }
            let path = selection
                .runtime_root
                .join(&relative)
                .canonicalize()
                .with_context(|| format!("PREPARE_RUNTIME_DESCRIPTOR_INVALID: missing {path}"))?;
            ensure!(
                path.starts_with(&selection.runtime_root),
                "PREPARE_RUNTIME_DESCRIPTOR_INVALID: runtime executable escapes the selected runtime"
            );
            let bytes = fs::read(&path)
                .with_context(|| format!("PREPARE_RUNTIME_DESCRIPTOR_INVALID: missing {path:?}"))?;
            ensure!(
                hash(&bytes).eq_ignore_ascii_case(expected_hash),
                "PREPARE_RUNTIME_DESCRIPTOR_INVALID: runtime executable hash is invalid"
            );
            candidates.push(VerifiedExecutable {
                relative,
                path,
                sha256: expected_hash.to_string(),
            });
        }
    }
    Ok(candidates)
}

pub(crate) fn ensure_windows_runtime_executable_path(path: &Path) -> Result<()> {
    let length = path.to_string_lossy().encode_utf16().count();
    ensure!(
        length < 260,
        "SDK_RUNTIME_EXECUTABLE_PATH_TOO_LONG: canonical SDK runtime executable path is {} UTF-16 code units (the Windows native host requires fewer than 260); Fix: install the trusted SDK in a shallow directory and retry",
        length
    );
    Ok(())
}

fn normalize_runtime_file(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn safe_runtime_file(path: &str) -> Result<PathBuf> {
    let candidate = Path::new(path);
    ensure!(
        !path.is_empty() && !candidate.is_absolute(),
        "PREPARE_RUNTIME_DESCRIPTOR_INVALID: executable path must be relative"
    );
    ensure!(
        candidate
            .components()
            .all(|component| matches!(component, std::path::Component::Normal(_))),
        "PREPARE_RUNTIME_DESCRIPTOR_INVALID: executable path escapes the runtime"
    );
    Ok(candidate.to_path_buf())
}
