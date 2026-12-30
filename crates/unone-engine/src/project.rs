use std::{collections::BTreeMap, path::PathBuf};

use serde::{Deserialize, Serialize};

use crate::values::Vec2;

#[derive(Debug, Clone, Deserialize, Default, Serialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ProjectConfig {
    pub name: String,
    /// Importers and read-only import roots for assets declaring `import`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub import: Option<ImportConfig>,
    /// Explicit opt-in demand-sampled host time; absent keeps deterministic legacy behavior.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_time: Option<crate::HostTimeConfig>,
    #[serde(default = "default_entry_script")]
    pub entry_script: String,
    /// The script the type check reads, when a tool writes the entry script in a
    /// form that has lost its types: bundled, minified, or split so that it
    /// fits Luau's limits. Give the typed text the tool starts from, outside
    /// the entry script's folder, where every script is part of the game.
    /// Undeclared means the entry script. Only `check --types`, `verify` and
    /// `project prepare` read it, so an export leaves it out.
    #[serde(default, skip_serializing)]
    pub types_script: Option<String>,
    /// Isolated Luau job modules, keyed by operation name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub job_scripts: BTreeMap<String, String>,
    /// Exact versions of SDK-bundled Luau runtime packages used by this project.
    /// Declare @unone/ui for api.ui.components and @unone/gestures for
    /// api.input.gestures.create. This is
    /// compatibility data, not a network resolver or filesystem module loader.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub runtime_packages: BTreeMap<String, String>,
    #[serde(default)]
    pub main_scene: Option<String>,
    #[serde(default)]
    pub test_files: Vec<String>,
    #[serde(default)]
    pub bundle_manifest: Option<String>,
    #[serde(default)]
    pub asset_manifest: Option<String>,
    /// Screens `game ui check` checks the layout of.
    ///
    /// Without this only the opening screen is ever drawn, so a broken win or
    /// lose screen goes unseen. Each entry says how to reach a screen,
    /// the same way `test_files` says how to reach a state worth asserting.
    #[serde(default)]
    pub ui_previews: Vec<UiPreviewSpec>,
    /// Engine systems this game explicitly turns on or off.
    ///
    /// Anything not declared keeps the engine default; the engine rejects
    /// unknown ids instead of treating a typo as a disabled system.
    #[serde(default)]
    pub systems: BTreeMap<String, bool>,
    /// The game's own input action names, beyond host key names and the actions
    /// its UI publishes; `Prefix*` declares a family. A name nothing can produce
    /// can never fire, so check, run and test report it: as an error once this
    /// list is declared, even empty, and as a warning while it is not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_actions: Option<Vec<String>>,
    /// Longest one call into the script may run under the developer tools
    /// before it is stopped with `SCRIPT_TIME_LIMIT_EXCEEDED`: the script's
    /// top-level code, `start`, `onReload` or a single `update`. Undeclared
    /// means 600; new projects declare 60. Players do not enforce it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script_time_limit_seconds: Option<std::num::NonZeroU32>,
    /// Which gates `verify` runs, in what order, and which of them are
    /// advisory.
    ///
    /// Undeclared means the engine's default order with every gate required.
    #[serde(default)]
    pub verify: Option<VerifyConfig>,
    /// Sound categories and the rules between them.
    ///
    /// Undeclared means no rules, not no sound: a game can still play and loop
    /// without ever naming a category. Categories exist to say what happens
    /// *between* sounds, which is the part the engine owns.
    #[serde(default)]
    pub audio: Option<crate::audio::AudioConfig>,
    /// Ordered render passes the official hosts execute (ADR 0048). Undeclared
    /// keeps each host's built-in order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub render_pipeline: Option<crate::RenderPipeline>,
    /// How many particle effects and particles the game may have at once.
    /// Undeclared means 64 plays and 4096 particles; `api.particle.stats`
    /// reads both limits and how much of them is in use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub particles: Option<crate::ParticleLimits>,
    /// Which way is up for timed effects, and how many pieces may be alive at once. Undeclared means y up and
    /// 8192 pieces; `api.fx.stats` reads the limit and its use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fx: Option<crate::FxSettings>,
    /// What the game's measurements must stay under. The engine measures but
    /// cannot know what fast enough is for a game; declared here, `perf`,
    /// `run` and `verify` warn when a measurement misses a target and say
    /// where the time goes. Undeclared, they say that none are declared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub performance: Option<crate::PerformanceTargets>,
    /// The screen the game is designed for: its design size, and what hosts do
    /// on a device of another shape. Undeclared means 1280 x 720 (16:9),
    /// expanding to the device's shape; new projects declare it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<DisplayConfig>,
}

fn default_entry_script() -> String {
    "scripts/main.luau".to_string()
}

/// The screen a game is designed for.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct DisplayConfig {
    /// Design width in pixels.
    pub width: std::num::NonZeroU32,
    /// Design height in pixels. Width and height give the viewport shape every
    /// headless run, test and layout check uses, and a native window's first
    /// size.
    pub height: std::num::NonZeroU32,
    /// What a host does when the device's shape differs from the design;
    /// undeclared means `expand`.
    #[serde(default)]
    pub aspect: AspectMode,
    /// What one pixel is to a game that draws its own screen pixels
    /// (`api.projected`'s viewport and scissors, the points of
    /// `api.input.getPhysicalBatch`); undeclared means `device`, which is left out when written back so a
    /// runtime from before the field still loads the project.
    #[serde(default, skip_serializing_if = "PixelUnit::is_device")]
    pub pixels: PixelUnit,
}

impl DisplayConfig {
    /// Width over height.
    pub fn aspect_ratio(&self) -> f64 {
        f64::from(self.width.get()) / f64::from(self.height.get())
    }
    /// The design size when the game works in design pixels.
    pub fn design_pixels(&self) -> Option<[u32; 2]> {
        (self.pixels == PixelUnit::Design).then(|| [self.width.get(), self.height.get()])
    }
}

/// What one pixel is to a game that draws its own screen pixels.
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum PixelUnit {
    /// A pixel of the drawing buffer: a larger window shows more of a world
    /// the game draws at a fixed pixel scale.
    #[default]
    Device,
    /// A pixel of the design size scaled to fit the drawing buffer: the
    /// design size always fits whole and the window's longer side extends
    /// the viewport, so the game looks the same at any size. The engine
    /// converts what it hands the game and the scissors it gets back; the
    /// host still draws at its full resolution.
    Design,
}

impl PixelUnit {
    fn is_device(&self) -> bool {
        *self == PixelUnit::Device
    }
}

/// What a host does when the device's shape differs from the design.
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum AspectMode {
    /// The viewport takes the device's shape: anchored UI and the camera's
    /// visible width follow it.
    #[default]
    Expand,
    /// The game is shown at exactly the design shape: the Web player
    /// letterboxes it and the native player holds its window to it.
    Keep,
}

#[derive(Debug, Clone)]
pub struct ProjectPaths {
    pub root: PathBuf,
    pub config: PathBuf,
    pub entry_script: PathBuf,
    pub main_scene: Option<PathBuf>,
    pub test_files: Vec<PathBuf>,
    pub bundle_manifest: Option<PathBuf>,
    pub asset_manifest: Option<PathBuf>,
}

#[cfg(feature = "dev-tools")]
impl ProjectPaths {
    /// The project in the folder `root`: its checked configuration and where its files are.
    pub fn discover(root: impl AsRef<std::path::Path>) -> Result<(ProjectConfig, Self), Box<crate::Diagnostic>> {
        crate::project_files::discover(root.as_ref())
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ProjectFileStatus {
    pub path: String,
    pub exists: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProjectInspectReport {
    pub project: String,
    pub root: String,
    pub config: ProjectFileStatus,
    pub entry_script: ProjectFileStatus,
    pub main_scene: Option<ProjectFileStatus>,
    pub test_files: Vec<ProjectFileStatus>,
    pub bundle_manifest: Option<ProjectFileStatus>,
    pub asset_manifest: Option<ProjectFileStatus>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProjectInitReport {
    pub project: String,
    pub root: String,
    pub files: Vec<ProjectInitFile>,
    pub workflow_scope: String,
    pub suggested_next_actions: Vec<ProjectInitAction>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProjectInitFile {
    pub path: String,
    pub role: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProjectInitAction {
    pub executable: String,
    pub argv: Vec<String>,
    pub reason: String,
    pub prerequisites: Vec<usize>,
}

mod checks;
mod input;

pub use checks::{
    AnimationAssertion, AudioAssertion, EffectsAssertion, ObservationAssertion, TestAssertion, TestSpec, UiAssertion, UiPreviewSpec,
    VerifyConfig,
};
pub use input::{
    GAMEPAD_BUTTONS, GAMEPAD_SLOTS, GamepadInput, HOST_DATA_MAX_BYTES, HOST_DATA_MAX_CHANNELS, InputFrame, PointerInput, SliderInteraction,
    SliderPhase, TextInputInteraction, TextInputPhase, valid_host_data_channel,
};

/// The project's import pipeline declarations (docs/import-pipeline.md).
#[derive(Debug, Clone, Deserialize, Default, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ImportConfig {
    /// Importer name -> a node of a project Luau module. This is where a game
    /// adds formats; the engine needs no change for a new source format.
    #[serde(default)]
    pub importers: BTreeMap<String, ImporterSpec>,
    /// Read-only directories outside the project that imports read, such as an
    /// original game installation the project may not redistribute.
    #[serde(default)]
    pub roots: BTreeMap<String, ImportRoot>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ImporterSpec {
    /// Project-relative Luau module returning node definitions.
    pub module: String,
    pub node: String,
}

#[derive(Debug, Clone, Deserialize, Default, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ImportRoot {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// Directories tried in order (${VAR} expands environment variables) when
    /// the machine-local .unone/import-roots.json does not name this root.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub candidates: Vec<String>,
}
