//! `--frame-log FILE`: a line for every frame a run draws. Averages and percentiles hide a single late frame and a slow
//! leak; with every frame written down, each late one can be looked at, and rounds of the same game compared.
//! docs/profiling.md says what the columns are.
use std::{fs::File, io::{BufWriter, Write}, path::Path, time::{Duration, Instant}};

use serde_json::Value;

use crate::{R, thread_time::thread_time};

const COLUMNS: &str = "frame\tat_ms\tinterval_ms\twork_ms\twaited_ms\trules_ms\ttick_wait_ms\tpictures_ms\tsound_ms\tdraw_ms\tworked_ms\trules_worked_ms\tgpu_ms\theap_bytes\tgpu_bytes\tdraws\tworld\tgpu_speed\tbeside\tmark\tphases";
/// The observation whose value goes to the column `mark` when it changed: a game says there which round it is in.
pub(crate) const MARK: &str = "frame_mark";
/// A frame that worked this long tells its phases too.
const TELLING_MS: f64 = 8.;

/// One drawn frame.
#[derive(Default)]
pub(crate) struct Frame {
    /// The simulation's frame.
    pub(crate) frame: u64,
    /// Since the frame before began.
    pub(crate) interval: Duration,
    /// What drawing waited for the display.
    pub(crate) waited: Duration,
    /// How long its ticks ran, on their own thread.
    pub(crate) rules: Duration,
    /// Waiting for those ticks.
    pub(crate) tick_wait: Duration,
    pub(crate) pictures: Duration,
    pub(crate) sound: Duration,
    pub(crate) draw: Duration,
    /// How long the processor worked for the last tick; less than `rules` when other programs were in its way.
    pub(crate) rules_worked: Option<Duration>,
    /// Of the last frame whose GPU time came back.
    pub(crate) gpu_ms: Option<f64>,
    pub(crate) heap: usize,
    pub(crate) draws: u64,
    /// The share of the width a 3D world is drawn at, and how fast the GPU ran lately, of the fastest it can.
    pub(crate) world: f64,
    pub(crate) gpu_speed: Option<f64>,
    pub(crate) beside: bool,
}

pub(crate) struct FrameLog {
    file: BufWriter<File>,
    begun: Instant,
    /// The processor's time of this thread at the line before.
    worked: Option<Duration>,
    mark: Value,
}

impl FrameLog {
    pub(crate) fn create(path: &Path) -> R<Self> {
        let failed = |error: std::io::Error| format!("FRAME_LOG_FAILED: {}: {error}", path.display());
        let mut file = BufWriter::new(File::create(path).map_err(failed)?);
        writeln!(file, "{COLUMNS}").map_err(failed)?;
        Ok(Self { file, begun: Instant::now(), worked: thread_time(), mark: Value::Null })
    }

    pub(crate) fn write(&mut self, f: &Frame, mark: Option<&Value>, phases: impl Iterator<Item = (&'static str, f64)>, programs: &[String]) -> R<()> {
        let ms = |took: Duration| took.as_secs_f64() * 1000.;
        let now = thread_time();
        let worked = now.zip(std::mem::replace(&mut self.worked, now)).map(|(now, then)| now - then);
        let told_ms = |ms: Option<f64>| ms.map_or(String::new(), |ms| format!("{ms:.3}"));
        let work = ms(f.tick_wait + f.pictures + f.sound + f.draw) - ms(f.waited);
        let mark = mark.filter(|mark| **mark != self.mark).cloned();
        let told = mark.as_ref().map_or(String::new(), |mark| mark.as_str().map_or_else(|| mark.to_string(), str::to_owned)).replace(['\t', '\n'], " ");
        let mut told_phases: Vec<String> = if work < TELLING_MS { Vec::new() } else {
            phases.filter(|(_, ms)| *ms >= 0.3).map(|(name, ms)| format!("{name}={ms:.2}")).collect()
        };
        if !programs.is_empty() {
            told_phases.push(format!("built:{}", programs.join(",")));
        }
        writeln!(self.file, "{}\t{:.2}\t{:.3}\t{work:.3}\t{:.3}\t{:.3}\t{:.3}\t{:.3}\t{:.3}\t{:.3}\t{}\t{}\t{}\t{}\t{}\t{}\t{:.4}\t{}\t{}\t{told}\t{}",
            f.frame, ms(self.begun.elapsed()), ms(f.interval), ms(f.waited), ms(f.rules), ms(f.tick_wait), ms(f.pictures), ms(f.sound), ms(f.draw),
            told_ms(worked.map(ms)), told_ms(f.rules_worked.map(ms)), told_ms(f.gpu_ms), f.heap, gpu_bytes().map_or(String::new(), |bytes| bytes.to_string()),
            f.draws, f.world, told_ms(f.gpu_speed), u8::from(f.beside), told_phases.join(" ")).map_err(|error| format!("FRAME_LOG_FAILED: {error}"))?;
        if let Some(mark) = mark {
            self.mark = mark;
        }
        Ok(())
    }
}

/// What the system's GPU holds for this process; None where only the report can tell (`gpu_allocator`).
#[cfg(target_vendor = "apple")]
pub(crate) fn gpu_bytes() -> Option<usize> {
    use objc2::{msg_send, runtime::AnyObject};
    unsafe extern "C" {
        fn MTLCreateSystemDefaultDevice() -> *mut AnyObject;
    }
    static DEVICE: std::sync::LazyLock<usize> = std::sync::LazyLock::new(|| unsafe { MTLCreateSystemDefaultDevice() } as usize);
    let device = *DEVICE as *mut AnyObject;
    (!device.is_null()).then(|| unsafe { msg_send![device, currentAllocatedSize] })
}

#[cfg(not(target_vendor = "apple"))]
pub(crate) fn gpu_bytes() -> Option<usize> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_frame_has_a_line_and_a_mark_only_when_it_changed() {
        let path = std::env::temp_dir().join(format!("unone-frame-log-{}.tsv", std::process::id()));
        let mut log = FrameLog::create(&path).unwrap();
        let round = |n: i32| Value::from(format!("round {n}"));
        let slow = Frame { frame: 7, draw: Duration::from_millis(12), waited: Duration::from_millis(2), heap: 5, ..Default::default() };
        log.write(&slow, Some(&round(1)), [("ui", 4.), ("mesh", 0.1)].into_iter(), &["fire".to_owned()]).unwrap();
        log.write(&Frame { frame: 8, ..Default::default() }, Some(&round(1)), std::iter::empty(), &[]).unwrap();
        log.write(&Frame { frame: 9, ..Default::default() }, Some(&round(2)), std::iter::empty(), &[]).unwrap();
        drop(log);
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let rows: Vec<Vec<&str>> = text.lines().map(|line| line.split('\t').collect()).collect();
        let at = |name: &str| rows[0].iter().position(|column| *column == name).unwrap();
        assert_eq!(rows.len(), 4);
        assert!(rows.iter().all(|row| row.len() == rows[0].len()));
        assert_eq!((rows[1][at("work_ms")], rows[1][at("phases")], rows[1][at("heap_bytes")]), ("10.000", "ui=4.00 built:fire", "5"));
        assert_eq!([1, 2, 3].map(|row| rows[row][at("mark")]), ["round 1", "", "round 2"]);
    }
}
