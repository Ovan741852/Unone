//! `--heap-dumps DIR`: what the scripts hold, object by object, whenever the round the game tells in `frame_mark` changes
//! and at the end of the run; garbage is collected before each. Two rounds beside each other show what a game keeps of
//! every round it played (scripts/heap-dump.mjs, docs/profiling.md).
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::{R, game::Game};

pub(crate) struct HeapDumps {
    folder: PathBuf,
    round: Option<String>,
}

/// The number in "round 3 …".
fn round(mark: &Value) -> Option<&str> {
    mark.as_str()?.strip_prefix("round ")?.split(' ').next()
}

impl HeapDumps {
    pub(crate) fn into(folder: &Path) -> R<Self> {
        std::fs::create_dir_all(folder).map_err(|error| format!("HEAP_DUMP_FAILED: {}: {error}", folder.display()))?;
        Ok(Self { folder: folder.into(), round: None })
    }

    /// After a tick: writes the round that ended down.
    pub(crate) fn look(&mut self, game: &Game) -> R<()> {
        let now = game.snapshot().observations.get(crate::frame_log::MARK).and_then(round);
        if now.is_none() || now == self.round.as_deref() {
            return Ok(());
        }
        let ended = self.round.replace(now.unwrap_or_default().to_owned());
        ended.map_or(Ok(()), |round| self.write(game, &format!("round-{round}")))
    }

    pub(crate) fn write(&self, game: &Game, name: &str) -> R<()> {
        let dump = game.heap_dump().ok_or("HEAP_DUMP_FAILED: the scripts' memory cannot be read")?;
        let file = self.folder.join(format!("{name}.json"));
        std::fs::write(&file, dump).map_err(|error| format!("HEAP_DUMP_FAILED: {}: {error}", file.display()))
    }
}
