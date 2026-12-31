//! The schema of player.presentation.json: how the players present the game
//! (renderer, UI fonts, startup screen, observation keys) and how it is
//! checked when an export reads it.
use anyhow::{Context, Result, ensure};
use std::path::Path;

use super::{physical_input, projected_frame, projected_raster, texture_cache, without_gpu};

#[derive(serde::Deserialize, serde::Serialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct JobPolicy {
    pub mode: JobMode,
    pub max_workers: u8,
    pub memory_budget_mb: u16,
}
impl Default for JobPolicy {
    fn default() -> Self {
        Self { mode: JobMode::Auto, max_workers: 2, memory_budget_mb: 128 }
    }
}
#[derive(serde::Deserialize, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum JobMode {
    Auto,
    Inline,
    Workers,
}
#[derive(Default, serde::Deserialize, serde::Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct PresentationSettings {
    /// Allocation policy for the Windows wgpu device. Other exports omit it.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "unone_engine::WindowsGpuMemory::deserialize_declared")]
    pub windows_gpu_memory: Option<unone_engine::WindowsGpuMemory>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "declared_ui_text_atlas_size")]
    pub ui_text_atlas_size: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "texture_cache::declared")]
    pub texture_cache: Option<texture_cache::TextureCachePolicy>,
    pub spatial_backend: SpatialBackend,
    /// Official player is the default. Replacing its renderer is an explicit
    /// Web-host extension, never an implicit consequence of a shader/effect.
    pub renderer_mode: RendererMode,
    pub renderer_module: Option<String>,
    pub renderer_files: Vec<String>,
    pub ui: PresentationUi,
    pub bloom: bool,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "declared_bool")]
    pub antialias: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "declared_bool")]
    pub webgl_desynchronized: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "projected_raster::declared")]
    pub projected_raster: Option<projected_raster::ProjectedRasterPolicy>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "projected_frame::declared")]
    pub projected_material_profile: Option<projected_frame::ProjectedMaterialProfile>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "physical_input::declared")]
    pub physical_input: Option<physical_input::PhysicalInputProfile>,
    pub show_performance: bool,
    pub runtime_backend: RuntimeBackend,
    /// The simulation Worker runs the next ticks while the page draws the
    /// current ones, for one more frame of input latency
    /// (docs/player-workers.md). Needs `runtime_backend: "worker"` or `"auto"`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub simulate_ahead: bool,
    pub job_policy: JobPolicy,
    pub interpolation: bool,
    pub interpolate_instances: Vec<String>,
    /// How the production Web player answers recoverable errors (a UI publish
    /// over capacity, an error escaping Game.update). Undeclared, production
    /// exports write ErrorPolicy::release(); development exports always write
    /// the strict policy, like every CLI run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_policy: Option<unone_engine::ErrorPolicy>,
    /// Render pass kinds the official Web renderer loads for render_pipeline
    /// (ADR 0048). Each module exports createPass; TypeScript is compiled by
    /// the project's own build before export.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub render_extensions: Vec<RenderExtension>,
    /// How the game looks on a page without WebGL. Undeclared, the game does not start there.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "without_gpu::declared")]
    pub without_gpu: Option<without_gpu::WithoutGpu>,
    /// What the players show while they start. Web exports also write it into
    /// index.html, so it shows before any script loads; the native player
    /// reads it from the packaged presentation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub startup: Option<StartupScreen>,
    /// The only observation keys the production Web page reads (its own host
    /// extensions). Undeclared, the page receives every observation. The URL
    /// `?unone_observations=all` and `?digest=1` restore every observation for tools.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observation_keys: Option<Vec<String>>,
    /// An export option only. Absent means enabled.
    #[serde(default, skip_serializing, deserialize_with = "declared_bool")]
    pub image_start_auto: Option<bool>,
    /// Written by the exporter, refused in a project (`load_presentation`): the pictures the Web
    /// player downloads before the game asks, from the scenes or from the look at the first screen.
    #[serde(default, skip_serializing_if = "empty_list")]
    pub image_order: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_ahead: Option<String>,
    /// Written by the exporter as well: pictures the first screen needs. The page asks for them at once,
    /// with standard preload links any host understands (docs/web-image-assets.md).
    #[serde(default, skip_serializing_if = "empty_list")]
    pub image_start: Option<Vec<String>>,
    /// Bytes of downloaded picture files the Web page keeps, so that a picture used again is decoded
    /// from memory; the other pictures are then fetched whenever the line is idle. 0 keeps none.
    #[serde(default, skip_serializing_if = "is_zero", deserialize_with = "declared_bytes")]
    pub image_keep_bytes: Option<u64>,
    /// Encoded files from background bundle downloads, separate from picture files.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "declared_bytes")]
    pub fetch_keep_bytes: Option<u64>,
    /// The Web player starts the game once every picture and sound file is there, so nothing is
    /// downloaded during play. Needs `image_keep_bytes` with room for all pictures.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub load_all_first: bool,
}

fn empty_list(list: &Option<Vec<String>>) -> bool {
    list.as_ref().is_none_or(Vec::is_empty)
}

fn declared_bytes<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<u64>, D::Error> {
    <u64 as serde::Deserialize>::deserialize(deserializer).map(Some)
}
fn is_zero(value: &Option<u64>) -> bool {
    value.unwrap_or_default() == 0
}

/// What the official players show while they start: a logo over a
/// background, with the progress bar and any startup error below it.
/// Undeclared fields keep the Unone logo and the players' dark background.
#[derive(Debug, Default, Clone, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct StartupScreen {
    /// Project-relative PNG, JPEG, WebP or SVG shown instead of the Unone logo.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub logo: Option<String>,
    /// Background colour as `#rrggbb`; `unone_engine::StartupTheme` picks the
    /// text, bar and error colours that contrast with it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background: Option<String>,
}

/// A startup logo arrives before the game's own content; keep it small.
pub const STARTUP_LOGO_MAX_BYTES: usize = 1024 * 1024;

impl StartupScreen {
    pub fn validate(&self) -> Result<()> {
        if let Some(logo) = &self.logo {
            ensure!(
                safe_relative_path(logo),
                coded!("STARTUP_LOGO_PATH_INVALID", "startup.logo must be a safe project-relative forward-slash path: {logo}")
            );
            ensure!(
                startup_logo_format(logo).is_some(),
                coded!("STARTUP_LOGO_FORMAT_UNSUPPORTED", "startup.logo must be a .png, .jpg, .jpeg, .webp or .svg file: {logo}")
            );
        }
        if let Some(color) = &self.background {
            unone_engine::StartupTheme::for_background(Some(color))?;
        }
        Ok(())
    }
}

fn startup_logo_format(path: &str) -> Option<&'static str> {
    let extension = path.rsplit_once('.')?.1.to_ascii_lowercase();
    match extension.as_str() {
        "png" => Some("png"),
        "jpg" | "jpeg" => Some("jpeg"),
        "webp" => Some("webp"),
        "svg" => Some("svg"),
        _ => None,
    }
}

/// The packaged logo must be the format its name says, so a browser can show it.
pub fn validate_startup_logo(path: &str, bytes: &[u8]) -> Result<()> {
    ensure!(
        !bytes.is_empty() && bytes.len() <= STARTUP_LOGO_MAX_BYTES,
        coded!("STARTUP_LOGO_SIZE_INVALID", "startup.logo must hold 1..{STARTUP_LOGO_MAX_BYTES} bytes, {path} has {}", bytes.len())
    );
    let matches = match startup_logo_format(path) {
        Some("png") => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
        Some("jpeg") => bytes.starts_with(&[0xFF, 0xD8, 0xFF]),
        Some("webp") => bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP",
        Some("svg") => std::str::from_utf8(bytes).is_ok_and(|text| text.contains("<svg")),
        _ => false,
    };
    ensure!(matches, coded!("STARTUP_LOGO_FORMAT_UNSUPPORTED", "{path} does not hold the image its extension names"));
    Ok(())
}

#[derive(Debug, Clone, serde::Deserialize, serde::Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RenderExtension {
    /// Namespaced pass kind, such as "studio.vignette".
    pub kind: String,
    /// Project-relative .js/.mjs ES module exporting createPass.
    pub module: String,
    /// Further project-relative files the module imports or loads.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
}
#[derive(Debug, Default, serde::Deserialize, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SpatialBackend {
    #[default]
    Cpu,
    Gpu,
    Auto,
}
#[derive(Debug, Default, serde::Deserialize, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RendererMode {
    #[default]
    Official,
    Custom,
}

fn declared_bool<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<bool>, D::Error> {
    <bool as serde::Deserialize>::deserialize(deserializer).map(Some)
}

fn declared_ui_text_atlas_size<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<u32>, D::Error> {
    <u32 as serde::Deserialize>::deserialize(deserializer).map(Some)
}

impl PresentationSettings {
    /// Which pictures come first and how many bytes are kept.
    fn validate_images(&self) -> Result<()> {
        ensure!(self.image_order.as_deref().unwrap_or_default().len() <= 16384, coded!("IMAGE_ORDER_INVALID", "at most 16384 images"));
        ensure!(
            matches!(self.image_ahead.as_deref(), None | Some("order" | "all")),
            coded!("IMAGE_AHEAD_INVALID", "expected order or all")
        );
        let images = self.image_start.as_deref().unwrap_or_default();
        let start: std::collections::BTreeSet<&String> = images.iter().collect();
        ensure!(start.len() <= 512 && start.len() == images.len(), coded!("IMAGE_START_INVALID", "at most 512 distinct images"));
        ensure!(self.fetch_keep_bytes.unwrap_or_default() <= 256 << 20, coded!("FETCH_KEEP_BYTES_INVALID", "at most 268435456 (256 MiB)"));
        ensure!(self.image_keep_bytes.unwrap_or_default() <= 256 << 20, coded!("IMAGE_KEEP_BYTES_INVALID", "at most 268435456 (256 MiB)"));
        ensure!(
            !self.load_all_first || !is_zero(&self.image_keep_bytes),
            coded!("LOAD_ALL_FIRST_KEEPS_NOTHING", "load_all_first needs image_keep_bytes with room for every picture file")
        );
        Ok(())
    }

    pub fn validate_renderer(&self) -> Result<()> {
        if let Some(size) = self.ui_text_atlas_size {
            ensure!(self.renderer_mode == RendererMode::Official, coded!("UI_TEXT_ATLAS_OFFICIAL_ONLY"));
            ensure!(
                (256..=4096).contains(&size) && size.is_power_of_two(),
                coded!("UI_TEXT_ATLAS_SIZE_INVALID", "expected a power of two from 256 to 4096")
            );
        }
        if let Some(policy) = &self.texture_cache {
            ensure!(self.renderer_mode == RendererMode::Official, coded!("TEXTURE_CACHE_OFFICIAL_ONLY"));
            policy.validate()?;
        }
        if self.simulate_ahead {
            ensure!(
                self.runtime_backend != RuntimeBackend::Main,
                coded!("SIMULATE_AHEAD_WORKER_REQUIRED", "simulate_ahead needs runtime_backend: \"worker\" or \"auto\"")
            );
            ensure!(
                self.physical_input.is_none(),
                coded!("SIMULATE_AHEAD_PHYSICAL_INPUT_UNSUPPORTED", "ordered physical input owns one tick at a time")
            );
        }
        physical_input::validate(self.physical_input, self.renderer_mode == RendererMode::Official)?;
        if let Some(policy) = self.error_policy {
            policy.validate()?;
        }
        if let Some(keys) = &self.observation_keys {
            let distinct: std::collections::BTreeSet<&str> = keys.iter().map(String::as_str).collect();
            ensure!(
                keys.len() <= 256 && distinct.len() == keys.len() && keys.iter().all(|key| !key.trim().is_empty()),
                coded!("OBSERVATION_KEYS_INVALID", "at most 256 distinct non-empty observation keys")
            );
        }
        self.validate_images()?;
        projected_frame::validate(
            self.projected_material_profile,
            self.projected_raster,
            self.antialias,
            self.bloom,
            self.renderer_mode == RendererMode::Official,
        )?;
        projected_raster::validate(self.projected_raster, self.antialias, self.bloom, self.renderer_mode == RendererMode::Official)?;
        if let Some(declared) = &self.without_gpu {
            declared.validate(self.projected_raster)?;
        }
        match self.renderer_mode {
            RendererMode::Official => ensure!(
                self.renderer_module.is_none() && self.renderer_files.is_empty(),
                coded!(
                    "RENDERER_REPLACEMENT_NOT_DECLARED",
                    "renderer_module/renderer_files require explicit renderer_mode: custom; use engine particle and shader APIs with the official renderer by default"
                )
            ),
            RendererMode::Custom => self.validate_custom_renderer()?,
        }
        self.validate_render_extensions()
    }

    /// A custom renderer declares no official-only option and names its
    /// module among its unique renderer files.
    fn validate_custom_renderer(&self) -> Result<()> {
        ensure!(
            self.render_extensions.is_empty(),
            coded!(
                "RENDER_EXTENSIONS_OFFICIAL_ONLY",
                "render_extensions add passes to the official renderer; a custom renderer owns its own passes"
            )
        );
        ensure!(
            self.antialias.is_none(),
            coded!("ANTIALIAS_OFFICIAL_ONLY", "antialias is an official renderer construction option; omit it for a custom renderer")
        );
        ensure!(
            self.webgl_desynchronized.is_none(),
            coded!("WEBGL_DESYNCHRONIZED_OFFICIAL_ONLY", "omit this WebGL option for a custom renderer")
        );
        let module = self.renderer_module.as_deref().filter(|v| !v.trim().is_empty()).with_context(|| {
            coded!("RENDERER_MODULE_REQUIRED", "renderer_mode custom requires a project-relative .js/.mjs renderer_module")
        })?;
        ensure!(
            module.ends_with(".js") || module.ends_with(".mjs"),
            coded!("RENDERER_MODULE_INVALID", "renderer_module must be a .js/.mjs ES module exporting createRenderer")
        );
        ensure!(
            self.renderer_files.iter().any(|path| path == module),
            coded!("RENDERER_FILES_INCOMPLETE", "renderer_files must explicitly include renderer_module and all its local imports/assets")
        );
        let unique: std::collections::BTreeSet<_> = self.renderer_files.iter().collect();
        ensure!(
            unique.len() == self.renderer_files.len(),
            coded!("RENDERER_FILES_DUPLICATE", "renderer_files must contain unique project-relative paths")
        );
        Ok(())
    }

    /// Each render extension has a namespaced kind of its own, not a built-in
    /// pass, and an ES module.
    fn validate_render_extensions(&self) -> Result<()> {
        let mut kinds = std::collections::BTreeSet::new();
        for extension in &self.render_extensions {
            let kind_ok = (1..=64).contains(&extension.kind.len())
                && extension.kind.contains('.')
                && extension.kind.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-'));
            ensure!(
                kind_ok,
                coded!(
                    "RENDER_EXTENSION_INVALID",
                    "kind '{}' must be namespaced (such as studio.vignette) with a-z, 0-9, '.', '_' or '-'",
                    extension.kind
                )
            );
            ensure!(
                !unone_engine::BUILTIN_RENDER_PASSES.contains(&extension.kind.as_str()),
                coded!("RENDER_EXTENSION_INVALID", "'{}' is a built-in pass kind", extension.kind)
            );
            ensure!(
                kinds.insert(extension.kind.as_str()),
                coded!("RENDER_EXTENSION_DUPLICATE", "kind '{}' is declared twice", extension.kind)
            );
            ensure!(
                extension.module.ends_with(".js") || extension.module.ends_with(".mjs"),
                coded!("RENDER_EXTENSION_INVALID", "module '{}' must be a .js/.mjs ES module exporting createPass", extension.module)
            );
        }
        Ok(())
    }
}
#[derive(Default, serde::Deserialize, serde::Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct PresentationUi {
    pub font_source: Option<String>,
    pub font_family: Option<String>,
    pub fonts: Vec<PresentationFontFace>,
    /// Build-time settings for faces declared with `subset: true`. Players
    /// never read them, so the packaged presentation omits them.
    #[serde(skip_serializing)]
    pub font_subset: Option<FontSubsetSettings>,
}

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct PresentationFontFace {
    pub family: String,
    pub source: String,
    #[serde(default = "default_font_weight")]
    pub weight: u16,
    /// Register this Web face at startup and fetch it when the UI first uses it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub on_demand: bool,
    /// Web exports cut this face down to the characters the game shows
    /// (`crate::font_subset`). Every face naming the same source must agree.
    #[serde(default, skip_serializing)]
    pub subset: bool,
}

fn default_font_weight() -> u16 {
    400
}

/// Characters the build cannot see in the game's content, and what to do when
/// no packaged face has a character the game shows.
#[derive(Default, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FontSubsetSettings {
    /// Characters that only appear at run time, such as the characters a
    /// player may use in a name.
    pub runtime_text: String,
    /// Project-relative UTF-8 files whose every character appears at run time.
    pub runtime_text_files: Vec<String>,
    /// Characters the content contains but never shows; they are not reported
    /// as missing. They are still kept when a face has them.
    pub ignore_missing: String,
    pub missing: MissingGlyphPolicy,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MissingGlyphPolicy {
    /// A character no packaged face has fails the export.
    #[default]
    Error,
    /// The export succeeds and reports the characters as a warning.
    Warn,
}

impl PresentationUi {
    pub fn validate_fonts(&self) -> Result<()> {
        let mut faces = std::collections::BTreeSet::new();
        if self.font_source.is_some() {
            let family = self
                .font_family
                .as_deref()
                .filter(|value| !value.trim().is_empty())
                .with_context(|| coded!("UI_FONT_FAMILY_REQUIRED", "specify the packaged font's family name"))?;
            faces.insert((family, 400));
        }
        ensure!(
            self.fonts.len() + usize::from(self.font_source.is_some()) <= 32,
            coded!("UI_FONT_LIMIT", "at most 32 font faces may be packaged, including font_source")
        );
        for face in &self.fonts {
            ensure!(
                !face.family.trim().is_empty() && face.family.len() <= 128 && !face.family.chars().any(char::is_control),
                coded!("UI_FONT_FAMILY_INVALID", "family must contain 1..128 UTF-8 bytes without control characters")
            );
            ensure!((100..=900).contains(&face.weight), coded!("UI_FONT_WEIGHT_INVALID", "weight must be an integer from 100 to 900"));
            let extension = std::path::Path::new(&face.source).extension().and_then(|value| value.to_str()).unwrap_or_default();
            ensure!(
                extension.eq_ignore_ascii_case("ttf") || extension.eq_ignore_ascii_case("otf"),
                coded!("UI_FONT_FORMAT_UNSUPPORTED", "ui.fonts supports shared TTF/OTF faces")
            );
            ensure!(
                faces.insert((&face.family, face.weight)),
                coded!("UI_FONT_DUPLICATE", "family and weight must identify a unique packaged face")
            );
        }
        // Subsetting rewrites a packaged file, so it is a property of the source.
        let mut subset_by_source = std::collections::BTreeMap::new();
        let legacy = self.font_source.iter().map(|source| (source.as_str(), false));
        for (source, subset) in legacy.chain(self.fonts.iter().map(|face| (face.source.as_str(), face.subset))) {
            ensure!(
                *subset_by_source.entry(source).or_insert(subset) == subset,
                coded!(
                    "UI_FONT_SUBSET_CONFLICT",
                    "every face packaging {source} must declare the same \"subset\" (font_source faces are never subset)"
                )
            );
        }
        if let Some(settings) = &self.font_subset {
            ensure!(
                self.subset_enabled(),
                coded!("UI_FONT_SUBSET_UNUSED", "ui.font_subset has no effect because no ui.fonts face declares \"subset\": true")
            );
            for path in &settings.runtime_text_files {
                ensure!(
                    safe_relative_path(path),
                    coded!("UI_FONT_SUBSET_PATH_INVALID", "runtime_text_files must use safe project-relative forward-slash paths: {path}")
                );
            }
        }
        Ok(())
    }

    /// Whether any face asks Web exports to subset it.
    pub fn subset_enabled(&self) -> bool {
        self.fonts.iter().any(|face| face.subset)
    }
}

pub(crate) fn safe_relative_path(path: &str) -> bool {
    !path.is_empty()
        && !path.contains(['\\', ':', '%', '?', '#'])
        && !path.chars().any(char::is_control)
        && !path.starts_with('/')
        && path.split('/').all(|part| !part.is_empty() && part != "." && part != "..")
}
#[derive(Default, serde::Deserialize, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeBackend {
    #[default]
    Main,
    Worker,
    /// The Web player picks: a Worker where the machine and the page allow one, or the page itself.
    Auto,
}

pub fn load_presentation(project: &Path) -> Result<Option<PresentationSettings>> {
    let path = project.join("player.presentation.json");
    if !path.is_file() {
        return Ok(None);
    }
    let mut presentation: PresentationSettings = serde_json::from_slice(&std::fs::read(&path)?)?;
    ensure!(
        presentation.image_start.is_none() && presentation.image_order.is_none(),
        coded!(
            "LOAD_ORDER_REMOVED",
            "take image_start and image_order out of player.presentation.json. Say in player.scenes.json what each scene needs and the exporter orders the files; without that file it finds the first screen's pictures by itself (docs/scenes.md)"
        )
    );
    // load_all_first checks its room before the Web exporter applies scene defaults.
    let scenes = project.join("player.scenes.json");
    if presentation.load_all_first
        && presentation.image_keep_bytes.is_none()
        && scenes.is_file()
        && serde_json::from_slice::<serde_json::Value>(&std::fs::read(scenes)?)?["packs"] != false
    {
        presentation.image_keep_bytes = Some(32 << 20);
    }
    presentation.validate_renderer()?;
    presentation.ui.validate_fonts()?;
    if let Some(startup) = &presentation.startup {
        startup.validate()?;
    }
    Ok(Some(presentation))
}
