//! The frames `--capture-dir` keeps as pictures.
use std::{path::Path, time::Instant};

use serde_json::json;

use crate::{R, Settings, render::Renderer};

/// Seconds between two captures.
const EVERY: f64 = 0.1;

#[derive(Default)]
pub(crate) struct Captures {
    first: Option<Instant>,
    /// File name and seconds since the first capture was due.
    taken: Vec<(String, f64)>,
}

impl Captures {
    /// Saves the frame just drawn, the `drawn`-th, when it is one to keep: the
    /// one `--capture-frame` names, or one every 0.1 s of wall time.
    pub(crate) fn take(&mut self, settings: &Settings, drawn: u64, renderer: &mut Renderer) -> R<()> {
        let Some(dir) = &settings.capture_dir else {
            return Ok(());
        };
        let now = Instant::now();
        let time = now.duration_since(*self.first.get_or_insert(now)).as_secs_f64();
        let wanted = match settings.capture_frame {
            0 => self.taken.last().is_none_or(|(_, last)| time - *last >= EVERY),
            only => drawn == only,
        };
        if !wanted {
            return Ok(());
        }
        if self.taken.is_empty() {
            std::fs::create_dir(dir).map_err(|e| format!("CAPTURE_DIRECTORY: {e}"))?;
        }
        let name = format!("frame-{:06}.png", self.taken.len());
        renderer.capture(&dir.join(&name))?;
        self.taken.push((name, time));
        Ok(())
    }

    /// Lists what was captured in `dir`, if anything was.
    pub(crate) fn write_list(&self, dir: &Path) -> R<()> {
        if self.taken.is_empty() {
            return Ok(());
        }
        let list = json!({"frames":self.taken,"timing":"wall clock seconds from first capture; includes readback/PNG overhead"});
        std::fs::write(dir.join("frames.json"), serde_json::to_vec_pretty(&list).unwrap()).map_err(|e| format!("CAPTURE_MANIFEST: {e}"))
    }
}
