//! Measurement samples, the readiness line, and the report a run writes
//! when it ends.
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
        let mut value = json!({"host":std::env::consts::OS,"renderer":if self.settings.headless{"none"}else{"wgpu-native-instanced"},"native_codegen_compiled":cfg!(feature="native-codegen"),"profile":if cfg!(debug_assertions){"debug"}else{"release"},"adapter":r.map(|r|r.adapter()),"resolution":r.map(|r|r.resolution()),"bloom_enabled":r.map(|r|r.bloom_enabled()),"simulation_hz_measured":self.measured_initial_frame.map(|f|(self.snapshot.frame-f) as f64*1000./self.measured_ms.max(0.001)),"measured_seconds":self.measured_ms/1000.,"package_sha256":self.package.digest,"boot_ms":self.boot_ms,"frame":self.snapshot.frame,"observation_digest":unone_engine::observation_digest(&self.snapshot).ok(),"battle":self.snapshot.observations.get("battle"),"fx":self.snapshot.observations.get("fx"),"particle_count":self.snapshot.particles.len(),"camera3d":self.snapshot.camera3d,"observations":self.snapshot.observations,"heightfield_revisions":self.snapshot.heightfields.iter().map(|(id,field)|(id,field.revision())).collect::<BTreeMap<_,_>>(),"drawn":self.drawn,"dropped_ticks":self.dropped,"submitted_instances_last_frame":r.map(|r|r.stats.submitted),"draw_calls_last_frame":r.map(|r|r.stats.draws),"upload_bytes_last_frame":r.map(|r|r.stats.uploaded),"mesh_triangles_last_frame":r.map(|r|r.stats.triangles),"lod_instances_last_frame":r.map(|r|r.stats.lod_counts),"presentation_batches":r.map(|r|r.presentation_report(&self.snapshot)),"projected_buffer_bytes_last_frame":r.map(|r|r.projected_buffer_bytes()),"instance_prepare_ms_last_frame":r.map(|r|r.stats.lod_ms),"presentation_warnings":self.presentation_warnings,"interval":stats(&self.samples.interval_ms),"tick":stats(&self.samples.tick_ms),"render_submit":stats(&self.samples.render_submit_ms),"renderer_cpu_phases":self.samples.renderer_phases.iter().map(|(k,v)|(*k,stats(v))).collect::<BTreeMap<_,_>>(),"fps":if self.samples.interval_ms.is_empty(){0.}else{1000.*self.samples.interval_ms.len() as f64/self.samples.interval_ms.iter().sum::<f64>()},"error":self.error,"measurement":{"timing_window_capacity":16384,"seed":self.settings.seed,"warmup_presentations":self.settings.warmup,"prewarm_ticks":self.settings.prewarm_ticks,"fixed_tick":self.settings.fixed_tick,"gpu_time_available":false,"submitted_is_not_visible_count":true,"render_submit_includes_driver_wait":true,"digest_outside_timing":true,"capture_enabled":self.settings.capture_dir.is_some(),"freeze_simulation":self.settings.freeze_simulation,"lod_enabled":!self.settings.disable_lod}});
        value["audio"] = self.audio.report();
        value["application"] = json!(self.snapshot.application);
        value["quit_request_presented"] = json!(self.quit_request_presented);
        value["spatial"] = self.runtime.spatial_report();
        value["save"] = self.save.report();
        value["error_policy"] = recovery::report(self.error_policy.0.as_ref(), self.error_policy.1, self.snapshot.recovered_errors.as_ref());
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
