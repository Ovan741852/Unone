//! The replay's private snapshot: every script and declared asset copied
//! first, then hashed from the copy, so edits during a replay cannot change
//! the bytes its report describes.
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};
use unone_engine::ProjectConfig;

use super::{fault, file_hash, hash, read_bytes};

fn safe_path(root: &Path, name: &str) -> Result<PathBuf> {
    if name.is_empty()
        || name.contains(['\\', ':'])
        || name.starts_with('/')
        || name
            .split('/')
            .any(|s| s.is_empty() || s == "." || s == "..")
    {
        bail!("Invalid project-relative path: {name}");
    }
    let mut segment = root.to_path_buf();
    for part in name.split('/') {
        segment.push(part);
        if fs::symlink_metadata(&segment)?.file_type().is_symlink() {
            bail!("Symlinks are not supported in replay paths: {name}");
        }
    }
    let p = root
        .join(name)
        .canonicalize()
        .with_context(|| format!("Missing project file {name}"))?;
    if !p.starts_with(root) {
        bail!("File escapes project: {name}");
    }
    Ok(p)
}
fn script_files(
    root: &Path,
    dir: &Path,
    names: &mut BTreeSet<String>,
    visited: &mut usize,
) -> Result<()> {
    for e in fs::read_dir(dir)? {
        *visited += 1;
        if *visited > 50000 {
            return Err(fault("incomplete", "Project scan exceeds 50000 entries"));
        }
        let e = e?;
        let p = e.path();
        let ty = e.file_type()?;
        if ty.is_symlink() {
            bail!(
                "Replay requires a self-contained project without symlinks: {}",
                p.display()
            );
        }
        if ty.is_dir() {
            if ![".git", ".unone", "node_modules", "target", "dist", "build"]
                .contains(&e.file_name().to_string_lossy().as_ref())
            {
                script_files(root, &p, names, visited)?;
            }
        } else if p.extension().is_some_and(|s| s == "luau" || s == "lua") {
            names.insert(
                p.strip_prefix(root)?
                    .to_str()
                    .context("Non-UTF8 source path")?
                    .replace('\\', "/"),
            );
        }
    }
    Ok(())
}
// All payload bytes are copied first, then hashed from the private snapshot. This
// also prevents edits during replay from producing a report for different bytes.
pub(super) fn stage(root: &Path) -> Result<(tempfile::TempDir, Value)> {
    let root = root.canonicalize()?;
    let config_bytes = read_bytes(&safe_path(&root, "project.unone.json")?)?;
    let config: ProjectConfig = serde_json::from_slice(&config_bytes)?;
    let mut frozen_metadata = BTreeMap::from([("project.unone.json".to_string(), config_bytes)]);
    let mut sources = BTreeSet::new();
    script_files(&root, &root, &mut sources, &mut 0)?;
    sources.insert(config.entry_script.clone());
    sources.extend(config.job_scripts.values().cloned());
    let assets = declared_assets(&root, &config, &mut frozen_metadata)?;
    let temp = if let Some(base) = std::env::var_os("UNONE_REPLAY_TEMP_ROOT") {
        tempfile::tempdir_in(base)?
    } else {
        tempfile::tempdir()?
    };
    copy_snapshot(&root, temp.path(), sources.union(&assets), &frozen_metadata)?;
    let identity = fingerprint(temp.path(), &config, &sources, &assets)?;
    Ok((temp, identity))
}

/// The project config, scene, asset and bundle manifests, and every file the
/// manifests declare. The manifests' bytes are kept as read.
fn declared_assets(
    root: &Path,
    config: &ProjectConfig,
    frozen_metadata: &mut BTreeMap<String, Vec<u8>>,
) -> Result<BTreeSet<String>> {
    let mut assets = BTreeSet::from(["project.unone.json".to_string()]);
    if let Some(p) = &config.main_scene {
        assets.insert(p.clone());
    }
    if let Some(p) = &config.asset_manifest {
        assets.insert(p.clone());
        let bytes = read_bytes(&safe_path(root, p)?)?;
        let manifest: unone_engine::AssetManifest = serde_json::from_slice(&bytes)?;
        frozen_metadata.insert(p.clone(), bytes);
        for a in manifest.assets {
            assets.insert(a.source);
            assets.extend(a.files);
            if let Some(e) = a.encoding {
                assets.extend(e.companions.into_iter().map(|c| c.path));
            }
        }
    }
    if let Some(p) = &config.bundle_manifest {
        assets.insert(p.clone());
        let bytes = read_bytes(&safe_path(root, p)?)?;
        let manifest: unone_engine::BundleManifest = serde_json::from_slice(&bytes)?;
        frozen_metadata.insert(p.clone(), bytes);
        for b in manifest.bundles {
            assets.insert(b.source);
        }
    }
    Ok(assets)
}

/// Copy each named file into `temp` (kept metadata as read), at most 2 GiB.
fn copy_snapshot<'a>(
    root: &Path,
    temp: &Path,
    names: impl IntoIterator<Item = &'a String>,
    frozen_metadata: &BTreeMap<String, Vec<u8>>,
) -> Result<()> {
    let mut total = 0u64;
    for name in names {
        let p = safe_path(root, name)?;
        total = total
            .checked_add(fs::metadata(&p)?.len())
            .context("Size overflow")?;
        if total > 2 * 1024 * 1024 * 1024 {
            return Err(fault("incomplete", "Replay snapshot exceeds 2 GiB"));
        }
        let target = temp.join(name);
        fs::create_dir_all(target.parent().unwrap())?;
        if let Some(bytes) = frozen_metadata.get(name) {
            fs::write(target, bytes)?;
        } else {
            fs::copy(p, target)?;
        }
    }
    Ok(())
}

/// The snapshot's identity: game (scripts, assets, bundles), engine, assets.
fn fingerprint(
    dir: &Path,
    config: &ProjectConfig,
    sources: &BTreeSet<String>,
    assets: &BTreeSet<String>,
) -> Result<Value> {
    let script = file_manifest(dir, sources, &config.entry_script)?;
    // Bundle inventories can list main.luau as a resource. Its bytes belong to
    // scriptHash, not asset identity. Bundle metadata is retained independently
    // in the overall content revision so source/version edits do not masquerade
    // as changed texture/scene payloads.
    let mut asset_files: BTreeSet<_> = assets.difference(sources).cloned().collect();
    if let Some(p) = &config.bundle_manifest {
        asset_files.remove(p);
    }
    let asset = file_manifest(dir, &asset_files, &config.entry_script)?;
    let bundle_hash = config
        .bundle_manifest
        .as_ref()
        .map(|p| file_hash(&dir.join(p)))
        .transpose()?;
    let script_hash = hash(&serde_json::to_vec(&script)?);
    let asset_hash = hash(&serde_json::to_vec(&asset)?);
    Ok(json!({"game":{"id":config.name,"revision":hash(&serde_json::to_vec(&json!([script_hash,asset_hash,bundle_hash]))?),"scriptHash":script_hash},
        "engine":{"version":env!("CARGO_PKG_VERSION"),"coreRevision":file_hash(&std::env::current_exe()?)?},
        "assets":{"manifestHash":asset_hash}}))
}

/// The named files' hashes in UTF-16 order, with the entry script.
fn file_manifest(dir: &Path, names: &BTreeSet<String>, entry_script: &str) -> Result<Value> {
    let mut names: Vec<_> = names.iter().collect();
    names.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    let files=names.into_iter().map(|p|Ok(json!({"path":p,"sha256":file_hash(&dir.join(p))?.trim_start_matches("sha256:")}))).collect::<Result<Vec<_>>>()?;
    Ok(json!({"schemaVersion":1,"files":files,"entrypoints":[entry_script]}))
}
