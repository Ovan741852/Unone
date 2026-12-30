//! Where a runtime's script comes from, and which version of it runs.
//!
//! A host hands the script over as source, or as bytecode in a production
//! player; without either, the project folder is read. A player keeps neither
//! afterwards, since it never reloads. A development build keeps what it needs
//! to reload, and knows the version it last loaded.
use std::rc::Rc;
#[cfg(feature = "dev-tools")]
use std::{
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};

#[cfg(feature = "dev-tools")]
use sha2::{Digest, Sha256};

use super::script_modules::ScriptModules;
#[cfg(feature = "dev-tools")]
use super::{
    digest::hex_digest,
    script_modules::{self, ScriptModuleSources},
};
#[cfg(feature = "dev-tools")]
use crate::diagnostics::Diagnostic;

pub(super) struct ScriptFiles {
    source: Option<String>,
    /// Host-provided modules; a file-backed project reads them beside the entry.
    modules: Option<ScriptModules>,
    /// Precompiled entry chunk, which replaces `source`.
    bytecode: Option<Vec<u8>>,
    #[cfg(feature = "dev-tools")]
    running: Running,
}

/// The version that runs now.
#[cfg(feature = "dev-tools")]
#[derive(Default)]
struct Running {
    /// How often the script was replaced.
    generation: u64,
    digest: String,
    /// The files as last seen, also when what they held failed to load.
    stamp: Option<Stamp>,
}

/// What tells whether the files changed.
#[cfg(feature = "dev-tools")]
#[derive(Debug, Clone, PartialEq, Eq)]
struct Stamp {
    modified: SystemTime,
    size: u64,
    /// Path, modification time and size of every module beside the entry.
    modules: Vec<(PathBuf, Option<SystemTime>, u64)>,
}

/// One version of the script, read and ready to load.
#[cfg(feature = "dev-tools")]
pub(super) struct ScriptVersion {
    pub source: String,
    pub modules: Rc<ScriptModuleSources>,
    stamp: Stamp,
    /// A host gave this source in place of the one held.
    replacement: bool,
}

impl ScriptFiles {
    /// What a host fetched itself.
    pub(super) fn handed_over(source: String, bytecode: Option<Vec<u8>>, modules: ScriptModules) -> Self {
        Self {
            source: Some(source),
            modules: Some(modules),
            bytecode,
            #[cfg(feature = "dev-tools")]
            running: Running::default(),
        }
    }

    /// The modules and the entry chunk, given away: a player loads once.
    #[cfg(not(feature = "dev-tools"))]
    pub(super) fn take(&mut self) -> (ScriptModules, Option<(Vec<u8>, mlua::ChunkMode)>) {
        let source = self.source.take().map(|source| (source.into_bytes(), mlua::ChunkMode::Text));
        let entry = self.bytecode.take().map(|chunk| (chunk, mlua::ChunkMode::Binary)).or(source);
        (self.modules.take().unwrap_or_else(|| ScriptModules::Source(Rc::default())), entry)
    }
}

#[cfg(feature = "dev-tools")]
impl ScriptFiles {
    /// The files of a project folder, read when they are needed.
    pub(super) fn in_folder() -> Self {
        Self { source: None, modules: None, bytecode: None, running: Running::default() }
    }

    pub(super) fn generation(&self) -> u64 {
        self.running.generation
    }

    pub(super) fn digest(&self) -> &str {
        &self.running.digest
    }

    /// The script as it is now, or with `replacement` as its entry.
    pub(super) fn read(&self, entry: &Path, replacement: Option<String>) -> Result<ScriptVersion, Box<Diagnostic>> {
        if self.bytecode.is_some() {
            return Err(Box::new(Diagnostic::error(
                "SCRIPT_BYTECODE_UNSUPPORTED",
                "Developer players load script source",
                "Hot reload and script digests need the source; export a production player to load bytecode.",
            )));
        }
        let stamp = self.stamp(entry)?;
        let replaced = replacement.is_some();
        let source = match replacement.or_else(|| self.source.clone()) {
            Some(source) => source,
            None => fs::read_to_string(entry).map_err(|err| {
                Box::new(Diagnostic::error("SCRIPT_READ_FAILED", "Unable to read entry script", format!("{}: {}", entry.display(), err)))
            })?,
        };
        Ok(ScriptVersion { source, modules: self.read_modules(entry)?, stamp, replacement: replaced })
    }

    fn read_modules(&self, entry: &Path) -> Result<Rc<ScriptModuleSources>, Box<Diagnostic>> {
        match &self.modules {
            Some(ScriptModules::Source(modules)) => Ok(Rc::clone(modules)),
            Some(ScriptModules::Bytecode(_)) => Err(Box::new(Diagnostic::error(
                "SCRIPT_BYTECODE_UNSUPPORTED",
                "Developer players load script source",
                "Hot reload and script digests need module source; export a production player to load bytecode.",
            ))),
            None => Ok(Rc::new(script_modules::read_from_disk(entry)?)),
        }
    }

    fn stamp(&self, entry: &Path) -> Result<Stamp, Box<Diagnostic>> {
        if self.source.is_some() {
            return Ok(Stamp { modified: SystemTime::UNIX_EPOCH, size: 0, modules: Vec::new() });
        }
        let failed = |what: &str, err: std::io::Error| {
            Box::new(Diagnostic::error(
                "SCRIPT_METADATA_FAILED",
                format!("Unable to get entry script {what}"),
                format!("{}: {}", entry.display(), err),
            ))
        };
        let metadata = fs::metadata(entry).map_err(|err| failed("metadata", err))?;
        let modified = metadata.modified().map_err(|err| failed("modification time", err))?;
        Ok(Stamp { modified, size: metadata.len(), modules: script_modules::stamp(entry) })
    }

    /// Whether the files differ from the ones last seen. They count as seen
    /// from now on, so a file that does not load is not tried again until it
    /// changes once more.
    pub(super) fn changed(&mut self, entry: &Path) -> Result<bool, Box<Diagnostic>> {
        let current = self.stamp(entry)?;
        let changed = self.running.stamp.as_ref() != Some(&current);
        self.running.stamp = Some(current);
        Ok(changed)
    }

    /// `version` is the first that runs.
    pub(super) fn started(&mut self, version: ScriptVersion) {
        self.running.digest = version.digest();
        self.running.stamp = Some(version.stamp);
    }

    /// `version` runs in place of the one before.
    pub(super) fn replaced(&mut self, version: ScriptVersion) {
        self.running.generation += 1;
        if version.replacement {
            self.source = Some(version.source.clone());
        }
        self.started(version);
    }
}

#[cfg(feature = "dev-tools")]
impl ScriptVersion {
    /// The entry source alone for a single-file game; with modules, every source.
    fn digest(&self) -> String {
        if self.modules.is_empty() {
            return format!("sha256:{}", hex_digest(self.source.as_bytes()));
        }
        let mut hasher = Sha256::new();
        hasher.update(self.source.as_bytes());
        for (key, text) in self.modules.iter() {
            hasher.update([0]);
            hasher.update(key.as_bytes());
            hasher.update([0]);
            hasher.update(text.as_bytes());
        }
        format!("sha256:{:x}", hasher.finalize())
    }
}
