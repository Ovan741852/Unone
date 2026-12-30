//! Import preparation: before a host reads or packs a project's assets, every
//! asset that declares `import` gets its file produced by the named importer
//! from read-only sources. Importers are project Luau modules (registered in
//! project.unone.json `import.importers`), so a game adds source formats
//! without engine changes; the engine owns file access, typing, caching,
//! encoding products into engine formats and provenance. Results are cached by
//! everything that determines them, and a stamp of every file the last prepare
//! read or wrote lets an unchanged project skip even the hashing.
//! See docs/import-pipeline.md.
use crate::{AssetSpec, Diagnostic, ProjectConfig};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

mod cache;
mod encode;
pub(crate) mod nodes;
mod provenance;
mod run;
mod stamp;
mod wiring;

use run::ImportRun;
use stamp::{FileStamp, file_stamp, stamp_config_digest, stamped_report};
use wiring::{Wiring, import_order};

const CACHE_DIR: &str = ".unone/import-cache";
/// Machine-local import root paths: {"<root>": "<directory>"}; never committed.
pub const LOCAL_ROOTS_FILE: &str = ".unone/import-roots.json";
pub const PROVENANCE_FILE: &str = ".unone/import-provenance.json";
const STAMP_FILE: &str = ".unone/import-stamp.json";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ImportReport {
    pub imports: usize,
    /// Answered by the stamp: nothing the last prepare read or wrote has
    /// changed, so no source was read and no product checked.
    #[serde(default)]
    pub up_to_date: bool,
    pub ran: usize,
    pub cached: usize,
    /// Image products passed to the PNG encoder during this prepare.
    #[serde(default)]
    pub png_encoded: usize,
    /// PNG files checked by content against a previous successful prepare.
    #[serde(default)]
    pub png_reused: usize,
    #[serde(default)]
    pub webp_encoded: usize,
    #[serde(default)]
    pub webp_reused: usize,
    /// PCM WAV products of audio assets declared `.flac`, compressed (losslessly) this prepare.
    #[serde(default)]
    pub flac_encoded: usize,
    #[serde(default)]
    pub flac_reused: usize,
    /// PCM WAV products of audio assets declared `.mp3`, encoded (LAME VBR) this prepare.
    #[serde(default)]
    pub mp3_encoded: usize,
    #[serde(default)]
    pub mp3_reused: usize,
    pub written: usize,
    pub unchanged: usize,
    /// Assets kept as they are because a root they read is not on this machine.
    pub unverified: Vec<String>,
}

fn error(code: &str, message: impl Into<String>) -> Box<Diagnostic> {
    Box::new(Diagnostic::error(code, "Asset import failed", message.into()))
}
fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// A relative path that stays inside its root.
fn contained(root: &Path, relative: &str) -> Result<PathBuf, Box<Diagnostic>> {
    let path = Path::new(relative);
    if relative.is_empty() || path.is_absolute() || path.components().any(|c| !matches!(c, Component::Normal(_))) {
        return Err(error("IMPORT_PATH_INVALID", format!("'{relative}' must be a relative path without '..'")));
    }
    Ok(root.join(path))
}

/// `${NAME}` expands an environment variable; an unset one leaves no match.
fn expand(text: &str) -> Option<String> {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("${") {
        let end = rest[start..].find('}')? + start;
        out.push_str(&rest[..start]);
        out.push_str(&std::env::var(&rest[start + 2..end]).ok()?);
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    Some(out)
}

/// Where each declared root is on this machine: the local file, then the
/// UNONE_IMPORT_ROOT_<NAME> variable, then the first existing candidate.
fn resolve_roots(project: &Path, config: &crate::ImportConfig) -> BTreeMap<String, Option<PathBuf>> {
    let local: BTreeMap<String, String> =
        std::fs::read(project.join(LOCAL_ROOTS_FILE)).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
    config
        .roots
        .iter()
        .map(|(name, root)| {
            let variable = format!("UNONE_IMPORT_ROOT_{}", name.to_ascii_uppercase().replace('-', "_"));
            let found = local
                .get(name)
                .cloned()
                .or_else(|| std::env::var(variable).ok())
                .into_iter()
                .chain(root.candidates.iter().filter_map(|c| expand(c)))
                .map(PathBuf::from)
                .find(|path| path.is_dir());
            (name.clone(), found)
        })
        .collect()
}

enum Input<'a> {
    Root { root: &'a str, path: &'a str },
    Asset(&'a str),
}
fn parse_input(text: &str) -> Result<Input<'_>, Box<Diagnostic>> {
    if let Some(id) = text.strip_prefix("asset:") {
        return Ok(Input::Asset(id));
    }
    let (root, path) = text
        .split_once(':')
        .filter(|(r, p)| !r.is_empty() && !p.is_empty())
        .ok_or_else(|| error("IMPORT_INPUT_INVALID", format!("'{text}' must be <root>:<path> or asset:<id>")))?;
    Ok(Input::Root { root, path })
}

struct Importer {
    module: String,
    module_sha256: String,
    source: String,
    node: String,
    definition: crate::ImportNodeDefinition,
}

/// Brings every imported asset's file up to date. Projects without imports
/// return at once; a project or manifest that cannot be read is left to the
/// host's own loading, which reports it.
pub fn prepare_imports(project_root: &Path) -> Result<ImportReport, Box<Diagnostic>> {
    let Ok((config, paths)) = crate::ProjectPaths::discover(project_root) else { return Ok(ImportReport::default()) };
    let config: ProjectConfig = config;
    if paths.asset_manifest.is_none() {
        return Ok(ImportReport::default());
    }
    let Ok(manifest) = crate::asset_manifest::load_declared_manifest(&paths) else { return Ok(ImportReport::default()) };
    let imported: Vec<&AssetSpec> = manifest.assets.iter().filter(|a| a.import.is_some()).collect();
    let report = ImportReport { imports: imported.len(), ..ImportReport::default() };
    if imported.is_empty() {
        return Ok(report);
    }
    let root = paths.root.clone();
    let import_config = config.import.clone().unwrap_or_default();
    let roots = resolve_roots(&root, &import_config);
    let stamp_path = root.join(STAMP_FILE);
    let config_digest = stamp_config_digest(&config, &imported);
    if let Some(report) = stamped_report(&stamp_path, &roots, &config_digest) {
        return Ok(report);
    }
    let _ = std::fs::remove_file(&stamp_path);
    // Each file is stamped before it is read, so a change while reading shows next time.
    let mut files: BTreeMap<PathBuf, Option<FileStamp>> = BTreeMap::new();
    for path in [root.join(LOCAL_ROOTS_FILE)].into_iter().chain(paths.asset_manifest.clone()) {
        let stamp = file_stamp(&path);
        files.insert(path, stamp);
    }
    let importers = load_importers(&root, &import_config, &mut files)?;
    let by_id: BTreeMap<&str, &AssetSpec> = manifest.assets.iter().map(|a| (a.id.as_str(), a)).collect();
    let wiring = Wiring { config: &import_config, importers: &importers, by_id: &by_id };
    let order = import_order(&wiring.dependencies(&imported)?)?;
    let mut run = ImportRun::new(&root, roots, &importers, &by_id, files, report);
    for id in order {
        run.import_asset(id)?;
    }
    run.write_provenance()?;
    Ok(run.write_stamp(&stamp_path, config_digest))
}

/// Reads and describes each registered importer's module, stamping it first.
fn load_importers(
    root: &Path,
    config: &crate::ImportConfig,
    files: &mut BTreeMap<PathBuf, Option<FileStamp>>,
) -> Result<BTreeMap<String, Importer>, Box<Diagnostic>> {
    let mut importers = BTreeMap::new();
    for (name, spec) in &config.importers {
        let module = contained(root, &spec.module)?;
        files.insert(module.clone(), file_stamp(&module));
        let source = std::fs::read_to_string(module).map_err(|e| error("IMPORTER_MODULE_MISSING", format!("{}: {e}", spec.module)))?;
        let definition = crate::describe_import_nodes(&spec.module, &source)
            .map_err(|e| error("IMPORTER_INVALID", e))?
            .into_iter()
            .find(|n| n.name == spec.node)
            .ok_or_else(|| error("IMPORTER_NODE_MISSING", format!("{} has no node '{}'", spec.module, spec.node)))?;
        importers.insert(
            name.clone(),
            Importer { module: spec.module.clone(), module_sha256: sha256(source.as_bytes()), source, node: spec.node.clone(), definition },
        );
    }
    Ok(importers)
}
