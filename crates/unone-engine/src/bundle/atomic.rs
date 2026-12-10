//! Writing a file so readers see the old bytes or the new ones, never a
//! partial file.
use std::{fs::{self, File}, io::Write, path::{Path, PathBuf}};

use crate::project::resolve_project_path;

use super::*;

pub(super) fn write_atomic(root: &Path, path: &Path, bytes: &[u8]) -> Result<(), String> {
    let path =
        resolve_project_path(
            root,
            &normalize_relative_path(path.strip_prefix(root).map_err(|error| {
                format!("path '{}' is outside project: {error}", path.display())
            })?),
        )
        .map_err(|diagnostic| diagnostic.explanation)?;
    let parent = path
        .parent()
        .ok_or_else(|| format!("path '{}' has no parent directory", path.display()))?;
    fs::create_dir_all(parent)
        .map_err(|error| format!("create '{}': {error}", parent.display()))?;
    let staging_candidate = PathBuf::from(format!("{}.part", path.display()));
    let staging = resolve_project_path(
        root,
        &normalize_relative_path(
            staging_candidate
                .strip_prefix(root)
                .map_err(|error| format!("staging path is outside project: {error}"))?,
        ),
    )
    .map_err(|diagnostic| diagnostic.explanation)?;
    let mut file = File::create(&staging)
        .map_err(|error| format!("create '{}': {error}", staging.display()))?;
    file.write_all(bytes)
        .map_err(|error| format!("write '{}': {error}", staging.display()))?;
    file.flush()
        .map_err(|error| format!("flush '{}': {error}", staging.display()))?;
    file.sync_all()
        .map_err(|error| format!("sync '{}': {error}", staging.display()))?;
    drop(file);
    replace_staged_file(&staging, &path)
}

#[cfg(not(windows))]
pub(super) fn replace_staged_file(staging: &Path, path: &Path) -> Result<(), String> {
    fs::rename(staging, path).map_err(|error| {
        format!(
            "rename '{}' -> '{}': {error}",
            staging.display(),
            path.display()
        )
    })
}

#[cfg(windows)]
pub(super) fn replace_staged_file(staging: &Path, path: &Path) -> Result<(), String> {
    use std::{os::windows::ffi::OsStrExt, ptr};

    use windows_sys::Win32::{
        Foundation::GetLastError,
        Storage::FileSystem::{
            MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
            REPLACEFILE_WRITE_THROUGH, ReplaceFileW,
        },
    };

    fn wide(path: &Path) -> Vec<u16> {
        path.as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    let staging_wide = wide(staging);
    let path_wide = wide(path);
    // ReplaceFileW is preferred because it keeps the previous destination until
    // the replacement is committed. It is not always available: it needs the
    // destination to exist, and it returns ACCESS_DENIED on paths where its
    // backup semantics cannot be satisfied, which is reproducible on ordinary
    // project directories. MoveFileExW with replace and write-through is the
    // documented fallback, so try it whenever ReplaceFileW declines, and only
    // report a failure when both refuse.
    let replaced = unsafe {
        ReplaceFileW(
            path_wide.as_ptr(),
            staging_wide.as_ptr(),
            ptr::null(),
            REPLACEFILE_WRITE_THROUGH,
            ptr::null(),
            ptr::null(),
        )
    };
    if replaced != 0 {
        return Ok(());
    }
    let replace_error = unsafe { GetLastError() };
    let moved = unsafe {
        MoveFileExW(
            staging_wide.as_ptr(),
            path_wide.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if moved == 0 {
        let move_error = unsafe { GetLastError() };
        return Err(format!(
            "replace '{}' -> '{}' failed: {} (and the rename fallback failed: {})",
            staging.display(),
            path.display(),
            std::io::Error::from_raw_os_error(replace_error as i32),
            std::io::Error::from_raw_os_error(move_error as i32)
        ));
    }
    Ok(())
}
