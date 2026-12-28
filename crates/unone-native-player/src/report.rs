//! Measurement samples, printing the readiness line, and the report a run
//! writes when it ends.
use std::{collections::BTreeMap, io::Write};

use serde::Serialize;
use serde_json::{Value, json};

use crate::{App, describe::{NATIVE_RENDERER, READY_CONTRACT}, emit, recovery, render};

// Keep development observation bounded during indefinitely running players.
#[derive(Default, Serialize)]
pub(crate) struct SampleWindow {
    values: Vec<f64>,
    cursor: usize,
}
impl SampleWindow {
    pub(crate) fn push(&mut self, value: f64) {
        if self.values.len() < 16384 {
            self.values.push(value);
        } else {
            self.values[self.cursor] = value;
            self.cursor = (self.cursor + 1) % 16384;
        }
    }
}
impl std::ops::Deref for SampleWindow {
    type Target = [f64];
    fn deref(&self) -> &[f64] {
        &self.values
    }
}
#[derive(Default, Serialize)]
pub(crate) struct Samples {
    pub(crate) interval_ms: SampleWindow,
    pub(crate) tick_ms: SampleWindow,
    pub(crate) render_submit_ms: SampleWindow,
    pub(crate) renderer_phases: BTreeMap<&'static str, SampleWindow>,
    /// GPU time by pass, and "frame" for all of them; empty without `--gpu-times`.
    pub(crate) gpu_passes: BTreeMap<&'static str, SampleWindow>,
}
fn stats(v: &[f64]) -> Value {
    if v.is_empty() {
        return Value::Null;
    }
    let mut s = v.to_vec();
    s.sort_by(f64::total_cmp);
    json!({"count":s.len(),"mean_ms":s.iter().sum::<f64>()/s.len() as f64,"p95_ms":s[((s.len() as f64*0.95).ceil() as usize-1).min(s.len()-1)],"max_ms":s.last()})
}
pub(crate) fn emit_ready(package_sha256: &str, renderer: &render::Renderer) {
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

impl App {
    /// Write the report (and its end-frame PNG) and print it.
    pub(crate) fn finish(&mut self) {
        // Read the renderer's pool before report capture allocates its own
        // render target and staging buffer. This is not process memory or VRAM.
        let gpu_allocator = if self.report.is_some() {
            self.renderer.as_ref().and_then(render::Renderer::gpu_allocator_report)
        } else {
            None
        };
        if let Some(dir) = self
            .settings
            .capture_dir
            .as_ref()
            .filter(|_| !self.captures.is_empty())
        {
            let result=std::fs::write(dir.join("frames.json"),serde_json::to_vec_pretty(&json!({"frames":self.captures,"timing":"wall clock seconds from first capture; includes readback/PNG overhead"})).unwrap());
            if let Err(e) = result {
                self.error = Some(format!("CAPTURE_MANIFEST: {e}"));
            }
        }

        if let (Some(r), Some(path)) = (&mut self.renderer, &self.report) {
            if let Err(e) = r.capture(&path.with_extension("png")) {
                self.error = Some(e);
            }
        }
        let r = self.renderer.as_ref();
        let mut value = self.run_report();
        value["audio"] = self.audio.report();
        value["application"] = json!(self.snapshot.application);
        value["quit_request_presented"] = json!(self.quit_request_presented);
        value["spatial"] = self.runtime.spatial_report();
        value["save"] = self.save.report();
        value["error_policy"] = recovery::report(self.error_policy.0.as_ref(), self.error_policy.1,
            recovery::all(self.snapshot.recovered_errors.as_ref(), &self.picture_errors()));
        value["sprite_resources"] = r.map(|r|r.sprite_resource_report()).unwrap_or(Value::Null);
        value["windows_gpu_memory"] = if cfg!(target_os = "windows") {
            json!(r.map(|r| r.memory_profile()))
        } else {
            Value::Null
        };
        value["gpu_allocator"] = json!(gpu_allocator);
        if let Some(replay) = &self.input_replay {
            value["input_replay"] = replay.report();
            value["input_replay"]["successful_presentations"] = json!(self.drawn);
            value["input_replay"]["gpu_readiness_emitted"] = json!(self.ready_emitted);
        }
        if let Some(path) = &self.report {
            if let Err(e) = std::fs::write(path, serde_json::to_vec_pretty(&value).unwrap()) {
                self.error = Some(format!("NATIVE_REPORT_WRITE_FAILED: {e}"));
                value["error"] = json!(self.error);
            }
        }
        emit(&value);
    }

    /// The run, the world it ended on, the renderer's last frame and the
    /// timing samples. Keys serialize sorted, so the parts merge freely.
    fn run_report(&self) -> Value {
        let mut value = json!({
            "host": std::env::consts::OS,
            "renderer": if self.settings.headless { "none" } else { NATIVE_RENDERER },
            "native_codegen_compiled": cfg!(feature = "native-codegen"),
            "profile": if cfg!(debug_assertions) { "debug" } else { "release" },
            "package_sha256": self.package.digest,
            "boot_ms": self.boot_ms,
            "error": self.error,
            "measurement": self.measurement_settings(),
        });
        for part in [self.world_report(), self.frame_report(), self.timing_report()] {
            let Value::Object(part) = part else { unreachable!("report parts are objects") };
            value.as_object_mut().expect("report is an object").extend(part);
        }
        value
    }
    fn world_report(&self) -> Value {
        json!({
            "frame": self.snapshot.frame,
            "observation_digest": unone_engine::observation_digest(&self.snapshot).ok(),
            "battle": self.snapshot.observations.get("battle"),
            "fx": self.snapshot.observations.get("fx"),
            "particle_count": self.snapshot.particles.len(),
            "camera3d": self.snapshot.camera3d,
            "observations": self.snapshot.observations,
            "heightfield_revisions": self.snapshot.heightfields.iter().map(|(id, field)| (id, field.revision())).collect::<BTreeMap<_, _>>(),
            "presentation_warnings": self.presentation_warnings,
        })
    }
    /// The renderer and what it drew in the last frame.
    fn frame_report(&self) -> Value {
        let r = self.renderer.as_ref();
        json!({
            "adapter": r.map(|r| r.adapter()),
            "resolution": r.map(|r| r.resolution()),
            "bloom_enabled": r.map(|r| r.bloom_enabled()),
            "drawn": self.drawn,
            "dropped_ticks": self.dropped,
            "submitted_instances_last_frame": r.map(|r| r.stats.submitted),
            "draw_calls_last_frame": r.map(|r| r.stats.draws),
            "upload_bytes_last_frame": r.map(|r| r.stats.uploaded),
            "mesh_triangles_last_frame": r.map(|r| r.stats.triangles),
            "world_last_frame": r.map(|r| r.world_report(&self.snapshot)),
            "lod_instances_last_frame": r.map(|r| r.stats.lod_counts),
            "presentation_batches": r.map(|r| r.presentation_report(&self.snapshot)),
            "projected_buffer_bytes_last_frame": r.map(|r| r.projected_buffer_bytes()),
            "instance_prepare_ms_last_frame": r.map(|r| r.stats.lod_ms),
        })
    }
    fn timing_report(&self) -> Value {
        let samples = &self.samples;
        json!({
            "simulation_hz_measured": self.measured_initial_frame.map(|f| (self.snapshot.frame - f) as f64 * 1000. / self.measured_ms.max(0.001)),
            "measured_seconds": self.measured_ms / 1000.,
            "interval": stats(&samples.interval_ms),
            "tick": stats(&samples.tick_ms),
            "render_submit": stats(&samples.render_submit_ms),
            "renderer_cpu_phases": samples.renderer_phases.iter().map(|(k, v)| (*k, stats(v))).collect::<BTreeMap<_, _>>(),
            "gpu_passes": samples.gpu_passes.iter().map(|(k, v)| (*k, stats(v))).collect::<BTreeMap<_, _>>(),
            "fps": if samples.interval_ms.is_empty() { 0. } else { 1000. * samples.interval_ms.len() as f64 / samples.interval_ms.iter().sum::<f64>() },
        })
    }
    /// How this run was measured, so reports from different runs compare.
    fn measurement_settings(&self) -> Value {
        let settings = &self.settings;
        json!({
            "timing_window_capacity": 16384,
            "seed": settings.seed,
            "warmup_presentations": settings.warmup,
            "prewarm_ticks": settings.prewarm_ticks,
            "fixed_tick": settings.fixed_tick,
            "gpu_time_available": !self.samples.gpu_passes.is_empty(),
            "submitted_is_not_visible_count": true,
            "render_submit_includes_driver_wait": true,
            "digest_outside_timing": true,
            "capture_enabled": settings.capture_dir.is_some(),
            "freeze_simulation": settings.freeze_simulation,
            "lod_enabled": !settings.disable_lod,
        })
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn timing_window_is_bounded_and_retains_recent_samples() {
        let mut samples = super::SampleWindow::default();
        for n in 0..20000 {
            samples.push(n as f64);
        }
        assert_eq!(samples.len(), 16384);
        assert_eq!(samples.iter().copied().min_by(f64::total_cmp), Some(3616.));
        assert_eq!(samples.iter().copied().max_by(f64::total_cmp), Some(19999.));
    }
}
