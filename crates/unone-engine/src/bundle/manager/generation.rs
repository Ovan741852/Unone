//! Active generations: the record of what is installed, read back newest
//! first and written once per install.
use std::{collections::BTreeMap, fs::{self, File}, io::Write, path::PathBuf};

use serde::{Deserialize, Serialize};

use crate::diagnostics::Diagnostic;

use super::*;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct ActiveGeneration {
    pub(super) generation: u64,
    pub(super) manifest_version: u32,
    pub(super) bundles: BTreeMap<String, String>,
}

pub(super) struct LoadedActiveGeneration {
    pub(super) record: ActiveGeneration,
    pub(super) path: PathBuf,
    pub(super) bytes: Vec<u8>,
}

fn formal_generation_number(name: &str) -> Result<Option<u64>, String> {
    let Some(number) = name
        .strip_prefix("generation-")
        .and_then(|value| value.strip_suffix(".json"))
    else {
        return Ok(None);
    };
    if number.is_empty() || !number.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(format!(
            "Invalid generation number in active-generation filename '{}'.",
            name
        ));
    }
    number.parse::<u64>().map(Some).map_err(|error| {
        format!(
            "Invalid generation number in active-generation filename '{}': {}",
            name, error
        )
    })
}

fn validate_active_generation(record: &ActiveGeneration) -> Result<(), String> {
    if record.generation == 0 {
        return Err("Active generation number cannot be 0.".to_string());
    }
    if record.bundles.is_empty() {
        return Err("Active generation cannot contain an empty bundle set.".to_string());
    }
    for (id, sha256) in &record.bundles {
        if id.trim().is_empty() || !is_valid_sha256(sha256) {
            return Err(format!(
                "Active generation contains an invalid record for bundle '{}'.",
                id
            ));
        }
    }
    Ok(())
}

pub(super) fn active_generation_error(error: String) -> Diagnostic {
    let mut diagnostic = Diagnostic::error(
        "BUNDLE_ACTIVE_GENERATION_UNREADABLE",
        "Could not read the active bundle generation",
        error,
    );
    diagnostic.facts = serde_json::json!({
        "active_record_policy": "latest formal generation only; corrupt records do not fall back",
    });
    diagnostic
}

impl BundleManager {
    pub(super) fn latest_active(&self) -> Result<Option<LoadedActiveGeneration>, String> {
        let active_dir = self
            .checked_project_path(
                &self.active_dir,
                "active bundle storage",
                "BUNDLE_STORAGE_PATH_UNSAFE",
            )
            .map_err(|diagnostic| diagnostic.explanation)?;
        let entries = match fs::read_dir(&active_dir) {
            Ok(entries) => entries,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(err.to_string()),
        };
        let mut paths = Vec::new();
        for entry in entries {
            let path = entry.map_err(|error| error.to_string())?.path();
            let Some(name) = path.file_name().and_then(|value| value.to_str()) else {
                continue;
            };
            let Some(number) = formal_generation_number(name)? else {
                continue;
            };
            paths.push((number, path));
        }
        let Some((generation_number, path)) = paths.into_iter().max_by_key(|(number, _)| *number)
        else {
            return Ok(None);
        };
        let path = self
            .checked_project_path(&path, "active bundle record", "BUNDLE_STORAGE_PATH_UNSAFE")
            .map_err(|diagnostic| diagnostic.explanation)?;
        let bytes = fs::read(&path).map_err(|error| error.to_string())?;
        let record = serde_json::from_slice::<ActiveGeneration>(&bytes)
            .map_err(|error| format!("{}: {}", path.display(), error))?;
        if record.generation != generation_number {
            return Err(format!(
                "{} record generation {} does not match filename generation {}.",
                path.display(),
                record.generation,
                generation_number
            ));
        }
        validate_active_generation(&record)?;
        Ok(Some(LoadedActiveGeneration {
            record,
            path,
            bytes,
        }))
    }

    pub(super) fn write_generation(&self, generation: &ActiveGeneration) -> Result<(), String> {
        let active_dir = self
            .checked_project_path(
                &self.active_dir,
                "active bundle storage",
                "BUNDLE_STORAGE_PATH_UNSAFE",
            )
            .map_err(|diagnostic| diagnostic.explanation)?;
        fs::create_dir_all(&active_dir)
            .map_err(|err| format!("create active dir '{}': {err}", self.active_dir.display()))?;
        let path = active_dir.join(format!("generation-{:020}.json", generation.generation));
        let staging_path = active_dir.join(format!(
            "generation-{:020}.json.part",
            generation.generation
        ));
        let path = self
            .checked_project_path(&path, "active bundle record", "BUNDLE_STORAGE_PATH_UNSAFE")
            .map_err(|diagnostic| diagnostic.explanation)?;
        let staging_path = self
            .checked_project_path(
                &staging_path,
                "active bundle staging",
                "BUNDLE_STORAGE_PATH_UNSAFE",
            )
            .map_err(|diagnostic| diagnostic.explanation)?;
        let text = serde_json::to_vec_pretty(generation).map_err(|err| err.to_string())?;
        let mut file = File::create(&staging_path).map_err(|err| {
            format!(
                "write generation staging '{}': {err}",
                staging_path.display()
            )
        })?;
        file.write_all(&text).map_err(|err| {
            format!(
                "write generation staging '{}': {err}",
                staging_path.display()
            )
        })?;
        file.flush().map_err(|err| {
            format!(
                "flush generation staging '{}': {err}",
                staging_path.display()
            )
        })?;
        file.sync_all().map_err(|err| {
            format!(
                "sync generation staging '{}': {err}",
                staging_path.display()
            )
        })?;
        drop(file);
        replace_staged_file(&staging_path, &path)
    }
}
