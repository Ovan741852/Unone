//! The report of a run: written when it ends, printed on standard output.
use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::App;
use crate::{describe::NATIVE_RENDERER, emit, telemetry};

impl App {
    /// Writes the report (and its end-frame PNG) and prints it.
    pub(super) fn finish(&mut self) {
        self.game.leave();
        // Read the renderer's pool before report capture allocates its own
        // render target and staging buffer. This is not process memory or VRAM.
        let gpu_allocator = self.report.as_ref().and_then(|_| self.display.as_ref()?.renderer.gpu_allocator_report());
        if let Some(dir) = &self.settings.capture_dir
            && let Err(error) = self.captures.write_list(dir)
        {
            self.error = Some(error);
        }
        if let (Some(display), Some(path)) = (&mut self.display, &self.report)
            && let Err(error) = display.renderer.capture(&path.with_extension("png"))
        {
            self.error = Some(error);
        }
        let mut value = self.run_report();
        value["gpu_allocator"] = json!(gpu_allocator);
        if let Some(path) = &self.report
            && let Err(error) = std::fs::write(path, serde_json::to_vec_pretty(&value).unwrap())
        {
            self.error = Some(format!("NATIVE_REPORT_WRITE_FAILED: {error}"));
            value["error"] = json!(self.error);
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
            "boot_ms": self.telemetry.boot_ms(),
            "error": self.error,
            "measurement": self.measurement_settings(),
        });
        let timings = self.telemetry.report(self.game.snapshot().frame);
        for part in [self.game.package().report(), self.game_report(), self.world_report(), self.frame_report(), timings] {
            let Value::Object(part) = part else { unreachable!("report parts are objects") };
            value.as_object_mut().expect("report is an object").extend(part);
        }
        value
    }

    /// How the game was run: its input, save, errors and services.
    fn game_report(&self) -> Value {
        let mut value = json!({
            "audio": self.audio.report(),
            "application": self.game.snapshot().application,
            "quit_request_presented": self.quit_request_presented,
            "spatial": self.game.spatial_report(),
            "save": self.game.save_report(),
            "error_policy": self.game.error_policy_report(&self.picture_errors()),
        });
        if let Some(mut replay) = self.game.replay_report() {
            replay["successful_presentations"] = json!(self.telemetry.drawn());
            replay["gpu_readiness_emitted"] = json!(self.telemetry.drawn() > 0);
            value["input_replay"] = replay;
        }
        value
    }

    fn world_report(&self) -> Value {
        let snapshot = self.game.snapshot();
        json!({
            "frame": snapshot.frame,
            "observation_digest": unone_engine::observation_digest(snapshot).ok(),
            "battle": snapshot.observations.get("battle"),
            "fx": snapshot.observations.get("fx"),
            "particle_count": snapshot.particles.len(),
            "camera3d": snapshot.camera3d,
            "observations": snapshot.observations,
            "heightfield_revisions": snapshot.heightfields.iter().map(|(id, field)| (id, field.revision())).collect::<BTreeMap<_, _>>(),
            "presentation_warnings": self.unsupported.warnings(),
            "undeclared_shader_looks": self.game.undeclared_shader_looks(),
        })
    }

    /// The renderer and what it drew in the last frame.
    fn frame_report(&self) -> Value {
        let snapshot = self.game.snapshot();
        let r = self.display.as_ref().map(|display| &display.renderer);
        let counts = r.map(|r| r.counts());
        json!({
            "adapter": r.map(|r| r.adapter()),
            "resolution": r.map(|r| r.resolution()),
            "bloom_enabled": r.map(|r| r.bloom_enabled()),
            "windows_gpu_memory": if cfg!(target_os = "windows") { json!(r.map(|r| r.memory_profile())) } else { Value::Null },
            "sprite_resources": r.map_or(Value::Null, |r| r.sprite_resource_report()),
            "picture_memory": r.map(|r| r.picture_memory()),
            "drawn": self.telemetry.drawn(),
            "dropped_ticks": self.pace.dropped(),
            "rules": self.lanes.report(),
            "submitted_instances_last_frame": counts.map(|c| c.submitted),
            "draw_calls_last_frame": counts.map(|c| c.draws),
            "upload_bytes_last_frame": counts.map(|c| c.uploaded),
            "mesh_triangles_last_frame": counts.map(|c| c.triangles),
            "world_last_frame": r.map(|r| r.world_report(snapshot)),
            "lod_instances_last_frame": counts.map(|c| c.lod_counts),
            "presentation_batches": r.map(|r| r.presentation_report(snapshot)),
            "projected_buffer_bytes_last_frame": r.map(|r| r.projected_buffer_bytes()),
            "instance_prepare_ms_last_frame": counts.map(|c| c.lod_ms),
        })
    }

    /// How this run was measured, so reports from different runs compare.
    fn measurement_settings(&self) -> Value {
        let settings = &self.settings;
        json!({
            "timing_window_capacity": telemetry::WINDOW,
            "seed": settings.seed,
            "warmup_presentations": settings.warmup,
            "prewarm_ticks": settings.prewarm_ticks,
            "fixed_tick": settings.fixed_tick,
            "gpu_time_available": self.telemetry.has_gpu_times(),
            "submitted_is_not_visible_count": true,
            "render_submit_includes_driver_wait": true,
            "digest_outside_timing": true,
            "capture_enabled": settings.capture_dir.is_some(),
            "freeze_simulation": settings.freeze_simulation,
            "lod_enabled": !settings.disable_lod,
        })
    }
}
