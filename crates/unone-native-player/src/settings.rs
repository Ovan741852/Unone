//! What run settings imply (a tool run, the seed, the Windows GPU memory
//! profile) and how the desktop command line sets them.
use std::path::PathBuf;

use serde::Deserialize;
use serde_json::Value;
use unone_engine::WindowsGpuMemory;

use crate::{R, lanes::Mode};

#[derive(Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Settings {
    pub(crate) spatial_backend: Option<String>,
    pub(crate) input_sequence: Option<PathBuf>,
    /// `--live-resources`: a replay whose data and pictures come from this machine, not from its frames.
    pub(crate) live_resources: bool,
    pub(crate) width: Option<u32>,
    pub(crate) height: Option<u32>,
    pub(crate) frames: u64,
    pub(crate) warmup: u64,
    /// Explicit RNG seed; see `resolve_seed` for the default.
    pub(crate) seed: Option<u64>,
    pub(crate) headless: bool,
    pub(crate) fixed_tick: bool,
    pub(crate) prewarm_ticks: u64,
    pub(crate) capture_dir: Option<PathBuf>,
    /// `--capture-frame`: only this drawn frame is captured, counted from 1; 0 for one every 0.1 s.
    pub(crate) capture_frame: u64,
    pub(crate) freeze_simulation: bool,
    /// `--gpu-times`: the report says how long the GPU took for each pass.
    pub(crate) gpu_times: bool,
    /// `--offscreen`, macOS: a measurement run that draws to no window.
    pub(crate) offscreen: bool,
    /// `--away`: after this drawn frame of an offscreen run the game goes to the background and comes back.
    pub(crate) away: Option<u64>,
    /// `--pixel-ratio`: physical pixels of a point there; 1 unless said.
    pub(crate) pixel_ratio: Option<f64>,
    /// `--frame-log`: a file that gets a line for every frame.
    pub(crate) frame_log: Option<PathBuf>,
    /// `--heap-dumps`: a folder that gets what the scripts hold after every round.
    pub(crate) heap_dumps: Option<PathBuf>,
    /// `--ready-code`, macOS: nothing is played; the file gets the code the game draws with (gpu_code::make).
    pub(crate) ready_code: Option<PathBuf>,
    /// `--ready-code-sdk`: what it is made for; iphoneos unless said.
    pub(crate) ready_code_sdk: Option<String>,
    pub(crate) disable_lod: bool,
    /// `--rules auto|beside|inline`: whether a tick runs beside the drawing.
    pub(crate) rules: Mode,
    pub(crate) measure_seconds: f64,
    /// `--error-policy package|strict`; see `recovery::resolve` for the default.
    pub(crate) error_policy: Option<String>,
    /// Explicit `--save` file; packaged Android settings cannot redirect saves.
    #[serde(skip)]
    pub(crate) save: Option<PathBuf>,
    /// Set by the native host before the first script starts, in stage percentages (L/T/R/B).
    #[serde(skip)]
    pub(crate) host_safe_area: Option<[f64; 4]>,
}

impl Settings {
    /// One argument with its value.
    fn set(&mut self, key: &str, v: &str) -> R<()> {
        match key {
            "--spatial-backend" => self.spatial_backend = Some(v.to_owned()),
            "--pixel-ratio" => {
                let ratio: f64 = v.parse().map_err(|_| "INVALID_PIXEL_RATIO")?;
                if !(0.5..=8.).contains(&ratio) { return Err("INVALID_PIXEL_RATIO: use 0.5..8".into()); }
                self.pixel_ratio = Some(ratio);
            }
            "--away" => self.away = Some(v.parse().map_err(|_| "INVALID_AWAY")?),
            "--error-policy" => self.error_policy = Some(v.to_owned()),
            "--rules" => self.rules = Mode::parse(v).ok_or("INVALID_RULES: use auto, beside or inline")?,
            "--heap-dumps" => self.heap_dumps = Some(PathBuf::from(v)),
            "--ready-code" => self.ready_code = Some(PathBuf::from(v)),
            "--ready-code-sdk" => self.ready_code_sdk = Some(v.to_owned()),
            "--frame-log" => self.frame_log = Some(PathBuf::from(v)),
            "--save" => self.save = Some(PathBuf::from(v)),
            "--input-sequence" => self.input_sequence = Some(PathBuf::from(v)),
            "--width" | "--height" => {
                let pixels: u32 = v.parse().map_err(|_| "INVALID_WINDOW_SIZE")?;
                if !(180..=7680).contains(&pixels) { return Err("INVALID_WINDOW_SIZE: use 180..7680 pixels".into()); }
                if key == "--width" { self.width = Some(pixels); }
                else { self.height = Some(pixels); }
            }
            "--seconds" => {
                self.measure_seconds =
                    v.parse().map_err(|_| "INVALID_MEASUREMENT_DURATION")?
            }
            "--capture-dir" => self.capture_dir = Some(PathBuf::from(v)),
            "--capture-frame" => self.capture_frame = v.parse().map_err(|_| "INVALID_CAPTURE_FRAME")?,
            "--prewarm-ticks" => {
                self.prewarm_ticks = v.parse().map_err(|_| "INVALID_PREWARM")?
            }
            "--frames" => self.frames = v.parse().map_err(|_| "INVALID_FRAMES")?,
            "--warmup" => self.warmup = v.parse().map_err(|_| "INVALID_WARMUP")?,
            _ => self.seed = Some(v.parse().map_err(|_| "INVALID_SEED")?),
        }
        Ok(())
    }

    /// What cannot be asked for together.
    fn check(&self) -> R<()> {
        if self.headless && self.measure_seconds > 0. {
            return Err("HEADLESS_REQUIRES_FRAME_LIMIT: use --frames instead of --seconds".into());
        }
        if self.live_resources && self.input_sequence.is_none() {
            return Err("LIVE_RESOURCES_REQUIRE_INPUT_SEQUENCE: every other run has them already".into());
        }
        if self.pixel_ratio.is_some() && !self.offscreen {
            return Err("PIXEL_RATIO_REQUIRES_OFFSCREEN: a window has its screen's".into());
        }
        if self.away.is_some() && !self.offscreen {
            return Err("AWAY_REQUIRES_OFFSCREEN: a window goes to the background by itself".into());
        }
        if self.offscreen && self.frames == 0 && self.measure_seconds == 0. {
            return Err("OFFSCREEN_REQUIRES_LIMIT: set --frames or --seconds".into());
        }
        if self.capture_dir.is_some() && self.frames == 0 && self.measure_seconds == 0. {
            return Err("CAPTURE_REQUIRES_LIMIT: set --frames or --seconds".into());
        }
        Ok(())
    }

    /// Whether what is not ready yet comes a moment later instead of halting the frames: a player looks on.
    pub(crate) fn goes_on_beside(&self) -> bool {
        self.live_resources || !tool_run(self)
    }

    /// The first window's size: the one asked for, else 1280 x 720.
    pub(crate) fn window_size(&self) -> [u32; 2] {
        [self.width.unwrap_or(1280), self.height.unwrap_or(720)]
    }
}

/// Replay, headless, frame- or time-limited measurement and capture runs. They
/// keep a fixed seed and the strict error policy, and leave the save alone
/// unless `--save` names one (save::SaveFile::open).
pub(crate) fn tool_run(settings: &Settings) -> bool {
    settings.input_sequence.is_some() || settings.headless || settings.frames > 0
        || settings.measure_seconds > 0. || settings.capture_dir.is_some()
}
/// Interactive play draws a fresh seed per launch, like the official Web player,
/// so shipped games do not repeat the same api.random rolls. Tool runs (replay,
/// headless, frame- or time-limited measurement, capture) keep the fixed seed 42
/// so reports and digests stay comparable. An explicit seed always wins.
pub(crate) fn resolve_seed(settings: &Settings) -> u64 {
    if let Some(seed) = settings.seed {
        return seed;
    }
    if tool_run(settings) {
        return 42;
    }
    use std::hash::{BuildHasher, Hasher};
    // RandomState is keyed from OS randomness per process; no extra dependency.
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    hasher.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos()));
    hasher.finish()
}

#[cfg(test)]
mod seed_tests {
    use super::{Settings, resolve_seed};

    #[test]
    fn play_draws_a_session_seed_while_tool_runs_and_explicit_seeds_are_fixed() {
        let play = Settings::default();
        assert_ne!(resolve_seed(&play), resolve_seed(&play));
        assert_eq!(resolve_seed(&Settings { seed: Some(7), headless: true, ..Default::default() }), 7);
        for tool in [
            Settings { headless: true, ..Default::default() },
            Settings { frames: 180, ..Default::default() },
            Settings { measure_seconds: 5., ..Default::default() },
            Settings { input_sequence: Some("inputs.json".into()), ..Default::default() },
            Settings { capture_dir: Some("captures".into()), ..Default::default() },
        ] {
            assert_eq!(resolve_seed(&tool), 42);
        }
        // Exported packages no longer pin a seed, so shipped play is random.
        let exported: Settings = serde_json::from_str(r#"{"frames":0,"warmup":60,"headless":false,"fixed_tick":false}"#).unwrap();
        assert_eq!(exported.seed, None);
    }
}

pub(crate) fn windows_gpu_memory(presentation: &Value) -> R<WindowsGpuMemory> {
    let Some(profile) = presentation.get(WindowsGpuMemory::CONFIG_KEY) else {
        return Ok(WindowsGpuMemory::default());
    };
    if !cfg!(target_os = "windows") {
        return Err("WINDOWS_GPU_MEMORY_UNSUPPORTED: this player is not running on Windows".into());
    }
    WindowsGpuMemory::deserialize(profile)
        .map_err(|error| format!("WINDOWS_GPU_MEMORY_INVALID: {error}"))
}


/// The arguments that take the one after them.
const WITH_VALUE: &[&str] = &[
    "--seconds", "--capture-dir", "--root", "--frames", "--warmup", "--seed", "--report", "--prewarm-ticks",
    "--width", "--height", "--input-sequence", "--spatial-backend", "--save", "--error-policy",
    "--pixel-ratio", "--away", "--capture-frame", "--rules", "--frame-log", "--heap-dumps",
    "--ready-code", "--ready-code-sdk",
];

/// Parse the desktop command line. `root` is the package directory unless
/// `--root` names another.
pub(crate) fn parse_args(mut root: PathBuf, args: &[String]) -> R<(PathBuf, Settings, Option<PathBuf>)> {
    let mut settings = Settings {
        warmup: 60,
        ..Default::default()
    };
    let mut report = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--disable-lod" => settings.disable_lod = true,
            "--freeze-simulation" => settings.freeze_simulation = true,
            "--headless" => settings.headless = true,
            "--gpu-times" => settings.gpu_times = true,
            "--offscreen" => settings.offscreen = true,
            "--fixed-tick" => settings.fixed_tick = true,
            "--live-resources" => settings.live_resources = true,
            key if WITH_VALUE.contains(&key) => {
                i += 1;
                let v = args.get(i).ok_or("NATIVE_ARGUMENT_VALUE_REQUIRED")?;
                match key {
                    "--root" => root = v.into(),
                    "--report" => report = Some(PathBuf::from(v)),
                    _ => settings.set(key, v)?,
                }
            }
            _ => return Err(format!("NATIVE_ARGUMENT_UNKNOWN: {}", args[i])),
        }
        i += 1;
    }
    settings.check()?;
    Ok((root, settings, report))
}

#[cfg(test)]
mod gpu_memory_tests {
    use serde_json::{Value, json};
    use unone_engine::WindowsGpuMemory;

    use super::windows_gpu_memory;

    #[test]
    fn windows_gpu_memory_requires_an_explicit_supported_profile() {
        assert_eq!(windows_gpu_memory(&json!({})).unwrap(), WindowsGpuMemory::Performance);
        let compact = windows_gpu_memory(&json!({"windows_gpu_memory":"memory_usage"}));
        if cfg!(target_os = "windows") {
            assert_eq!(compact.unwrap(), WindowsGpuMemory::MemoryUsage);
            assert_eq!(windows_gpu_memory(&json!({"windows_gpu_memory":"performance"})).unwrap(), WindowsGpuMemory::Performance);
            for invalid in [Value::Null, json!(true), json!("balanced")] {
                assert!(windows_gpu_memory(&json!({"windows_gpu_memory":invalid})).unwrap_err().starts_with("WINDOWS_GPU_MEMORY_INVALID"));
            }
        } else {
            assert!(compact.unwrap_err().starts_with("WINDOWS_GPU_MEMORY_UNSUPPORTED"));
        }
    }
}
