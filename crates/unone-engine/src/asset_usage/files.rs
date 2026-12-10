//! Which source files the scan reads, and reading each within the byte limits.
use super::*;

/// The configured entry, job and main scene files, and every source found
/// under the root.
pub(super) fn source_paths(root: &Path, config: &ProjectConfig, scope: &mut AssetUsageScope) -> BTreeSet<String> {
    let mut files = BTreeSet::new();
    // Configured files must not disappear merely because they live in a normally excluded directory.
    for file in std::iter::once(&config.entry_script)
        .chain(config.job_scripts.values())
        .chain(config.main_scene.iter())
    {
        files.insert(file.replace('\\', "/"));
    }
    collect_files(root, root, config, &mut files, scope);
    files
}

fn collect_files(
    root: &Path,
    dir: &Path,
    config: &ProjectConfig,
    files: &mut BTreeSet<String>,
    scope: &mut AssetUsageScope,
) {
    if dir.strip_prefix(root).unwrap().components().count() > 32 {
        issue(
            scope,
            format!("{}: directory depth limit exceeded", dir.display()),
        );
        return;
    }
    let Some(entries) = sorted_entries(dir, scope) else {
        return;
    };
    for entry in entries {
        if files.len() >= MAX_FILES {
            issue(scope, "File discovery limit reached".into());
            return;
        }
        let path = entry.path();
        let relative = path
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let kind = match entry.file_type() {
            Ok(kind) => kind,
            Err(error) => {
                issue(scope, format!("{relative}: {error}"));
                continue;
            }
        };
        if kind.is_symlink() {
            issue(scope, format!("{relative}: symlink not traversed"));
            continue;
        }
        let name = entry.file_name();
        if kind.is_dir() {
            if !name.to_string_lossy().starts_with('.')
                && !EXCLUDED.contains(&name.to_string_lossy().as_ref())
            {
                collect_files(root, &path, config, files, scope);
            }
        } else if kind.is_file() && is_source(&path, name.to_str(), &relative, config) {
            files.insert(relative);
        }
    }
}

/// The directory's entries in name order; an entry that cannot be read is an
/// issue.
fn sorted_entries(dir: &Path, scope: &mut AssetUsageScope) -> Option<Vec<fs::DirEntry>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) => {
            issue(scope, format!("{}: {error}", dir.display()));
            return None;
        }
    };
    let mut entries = entries
        .filter_map(|entry| match entry {
            Ok(entry) => Some(entry),
            Err(error) => {
                issue(scope, error.to_string());
                None
            }
        })
        .collect::<Vec<_>>();
    entries.sort_by_key(|entry| entry.file_name());
    Some(entries)
}

/// Whether a file is a Luau, scene or UI source, and not a test, the project
/// file or a manifest.
fn is_source(path: &Path, name: Option<&str>, relative: &str, config: &ProjectConfig) -> bool {
    (matches!(
        path.extension().and_then(|value| value.to_str()),
        Some("luau" | "lua")
    ) || matches!(name, Some("scene.json" | "ui.json"))
        || relative.ends_with(".scene.json")
        || relative.ends_with(".ui.json"))
        && !config.test_files.iter().any(|file| file == relative)
        && relative != "project.unone.json"
        && config.asset_manifest.as_deref() != Some(relative)
        && config.bundle_manifest.as_deref() != Some(relative)
}

/// The text of one source file, when it resolves inside the project and fits
/// the byte limits with `total` bytes already read; otherwise an issue says
/// why.
pub(super) fn read_source(root: &Path, path: &str, total: usize, scope: &mut AssetUsageScope) -> Option<String> {
    let file = match resolve_project_path(root, path) {
        Ok(file) => file,
        Err(error) => {
            issue(scope, format!("{path}: {}", error.explanation));
            return None;
        }
    };
    let size = match fs::metadata(&file) {
        Ok(value) => value.len(),
        Err(error) => {
            issue(scope, format!("{path}: {error}"));
            return None;
        }
    };
    if size > MAX_FILE_BYTES || total.saturating_add(size as usize) > MAX_TOTAL_BYTES {
        issue(scope, format!("{path}: source byte limit exceeded"));
        return None;
    }
    let mut text = String::new();
    let read = fs::File::open(file)
        .and_then(|file| file.take(MAX_FILE_BYTES + 1).read_to_string(&mut text));
    match read {
        Ok(_)
            if text.len() <= MAX_FILE_BYTES as usize
                && total.saturating_add(text.len()) <= MAX_TOTAL_BYTES =>
        {
            Some(text)
        }
        Ok(_) => {
            issue(scope, format!("{path}: source grew beyond byte limit"));
            None
        }
        Err(error) => {
            issue(scope, format!("{path}: {error}"));
            None
        }
    }
}
