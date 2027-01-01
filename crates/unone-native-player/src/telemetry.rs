//! What a run measured: how long it took to start, the frames it showed and
//! the time each part of them took.
use std::{collections::BTreeMap, io::Write, time::{Duration, Instant}};

use serde_json::{Value, json};

use crate::{Settings, describe::{NATIVE_RENDERER, READY_CONTRACT}, frame_log::gpu_bytes, process_memory::held, render::Renderer};

/// Samples a report keeps of each timing. Bounded, so a player that runs
/// for hours keeps the most recent ones.
pub(crate) const WINDOW: usize = 16384;

#[derive(Default)]
struct SampleWindow {
    values: Vec<f64>,
    cursor: usize,
}

impl SampleWindow {
    fn push(&mut self, value: f64) {
        if self.values.len() < WINDOW {
            self.values.push(value);
        } else {
            self.values[self.cursor] = value;
            self.cursor = (self.cursor + 1) % WINDOW;
        }
    }

    fn stats(&self) -> Value {
        if self.values.is_empty() {
            return Value::Null;
        }
        let mut sorted = self.values.clone();
        sorted.sort_by(f64::total_cmp);
        let p95 = ((sorted.len() as f64 * 0.95).ceil() as usize - 1).min(sorted.len() - 1);
        json!({"count":sorted.len(),"mean_ms":sorted.iter().sum::<f64>()/sorted.len() as f64,"p95_ms":sorted[p95],"max_ms":sorted.last()})
    }

    fn per_second(&self) -> f64 {
        if self.values.is_empty() { 0. } else { 1000. * self.values.len() as f64 / self.values.iter().sum::<f64>() }
    }
}

fn stats(windows: &BTreeMap<&'static str, SampleWindow>) -> BTreeMap<&'static str, Value> {
    windows.iter().map(|(name, samples)| (*name, samples.stats())).collect()
}

fn ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.
}

#[derive(Default)]
struct Samples {
    interval: SampleWindow,
    tick: SampleWindow,
    render_submit: SampleWindow,
    renderer_phases: BTreeMap<&'static str, SampleWindow>,
    /// GPU time by pass, and "frame" for all of them; empty without `--gpu-times`.
    gpu_passes: BTreeMap<&'static str, SampleWindow>,
}

pub(crate) struct Telemetry {
    boot: Instant,
    boot_ms: f64,
    /// Frames that reached the screen.
    drawn: u64,
    /// Frames drawn before measuring starts.
    warmup: u64,
    /// The simulation frame measuring started on.
    first_frame: Option<u64>,
    measured_ms: f64,
    /// The whole GPU time of the last frame that told it.
    gpu_ms: Option<f64>,
    /// How many frames told it since `load`, their sum and the longest.
    gpu_lately: (u32, f64, f64),
    samples: Samples,
}

impl Telemetry {
    /// A run that began at `boot`.
    pub(crate) fn new(boot: Instant, warmup: u64) -> Self {
        Self { boot, boot_ms: 0., drawn: 0, warmup, first_frame: None, measured_ms: 0., gpu_ms: None, gpu_lately: (0, 0., 0.), samples: Default::default() }
    }

    /// The game can be played from now on.
    pub(crate) fn booted(&mut self) {
        self.boot_ms = ms(self.boot.elapsed());
    }

    pub(crate) fn boot_ms(&self) -> f64 {
        self.boot_ms
    }

    pub(crate) fn drawn(&self) -> u64 {
        self.drawn
    }

    pub(crate) fn gpu_ms(&self) -> Option<f64> {
        self.gpu_ms
    }

    pub(crate) fn has_gpu_times(&self) -> bool {
        !self.samples.gpu_passes.is_empty()
    }

    /// Whether the frame that begins now is measured; `frame` is the simulation's.
    pub(crate) fn begin(&mut self, frame: u64) -> bool {
        let measured = self.drawn >= self.warmup;
        if measured {
            self.first_frame.get_or_insert(frame);
        }
        measured
    }

    pub(crate) fn ticked(&mut self, took: Duration) {
        self.samples.tick.push(ms(took));
    }

    /// Counts a frame that reached the screen; the first is announced on standard output.
    pub(crate) fn shown(&mut self, package_sha256: &str, renderer: &Renderer) {
        if self.drawn == 0 {
            announce(package_sha256, renderer);
        }
        self.drawn += 1;
    }

    /// Measures a shown frame, `elapsed` after the one before and `submitting` for that long.
    pub(crate) fn measure(&mut self, elapsed: Duration, submitting: Instant, renderer: &mut Renderer) {
        for (phase, took) in renderer.cpu_phases() {
            self.samples.renderer_phases.entry(phase).or_default().push(took);
        }
        for frame in renderer.gpu_times() {
            self.gpu_ms = frame.get("frame").copied();
            if let Some(took) = self.gpu_ms {
                let (frames, sum, most) = self.gpu_lately;
                self.gpu_lately = (frames + 1, sum + took, took.max(most));
            }
            for (pass, took) in frame {
                self.samples.gpu_passes.entry(pass).or_default().push(took);
            }
        }
        self.measured_ms += ms(elapsed);
        self.samples.interval.push(ms(elapsed));
        self.samples.render_submit.push(ms(submitting.elapsed()));
    }

    /// What the game asks of the device: the GPU's time for a frame since this was asked last, as far as frames are timed,
    /// and what there is now. None for what this system does not tell.
    #[cfg(any(embedded, test))]
    pub(crate) fn load(&mut self, heap: usize, renderer: &Renderer) -> Value {
        let (frames, sum, most) = std::mem::take(&mut self.gpu_lately);
        let told = frames > 0;
        json!({
            "gpu_ms": told.then(|| sum / f64::from(frames)),
            "gpu_ms_most": told.then_some(most),
            "draws": renderer.counts().draws,
            "world_share": renderer.world_share(),
            "gpu_speed": renderer.gpu_speed(),
            "script_bytes": heap,
            "picture_and_buffer_bytes": gpu_bytes(),
            "process_bytes": held(),
        })
    }

    /// Whether a run with a frame or time limit has measured what it was asked to.
    pub(crate) fn is_complete(&self, settings: &Settings) -> bool {
        (settings.frames > 0 && self.drawn >= settings.frames + self.warmup)
            || (settings.measure_seconds > 0. && self.measured_ms >= settings.measure_seconds * 1000.)
    }

    /// The timings, for a run that ends on simulation frame `frame`.
    pub(crate) fn report(&self, frame: u64) -> Value {
        let samples = &self.samples;
        json!({
            "simulation_hz_measured": self.first_frame.map(|first| (frame - first) as f64 * 1000. / self.measured_ms.max(0.001)),
            "measured_seconds": self.measured_ms / 1000.,
            "interval": samples.interval.stats(),
            "tick": samples.tick.stats(),
            "render_submit": samples.render_submit.stats(),
            "renderer_cpu_phases": stats(&samples.renderer_phases),
            "gpu_passes": stats(&samples.gpu_passes),
            "fps": samples.interval.per_second(),
        })
    }
}

/// The line a tool waits for: the game's first frame is on the screen.
fn announce(package_sha256: &str, renderer: &Renderer) {
    let value = json!({
        "contract": READY_CONTRACT,
        "package_sha256": package_sha256,
        "host": std::env::consts::OS,
        "renderer": NATIVE_RENDERER,
        "adapter": renderer.adapter(),
        "resolution": renderer.resolution(),
        "process_id": std::process::id()
    });
    println!("UNONE_NATIVE_READY {}", serde_json::to_string(&value).unwrap());
    let _ = std::io::stdout().flush();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timing_window_is_bounded_and_retains_recent_samples() {
        let mut samples = SampleWindow::default();
        for n in 0..20000 {
            samples.push(n as f64);
        }
        assert_eq!(samples.values.len(), WINDOW);
        assert_eq!(samples.values.iter().copied().min_by(f64::total_cmp), Some(3616.));
        assert_eq!(samples.values.iter().copied().max_by(f64::total_cmp), Some(19999.));
    }
}
