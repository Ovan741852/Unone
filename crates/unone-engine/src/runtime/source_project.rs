//! What a host hands over when it fetched a project itself.
use std::collections::BTreeMap;

use crate::{project::ProjectConfig, scene::SceneFile};

/// A project a host assembled from bytes it fetched itself.
///
/// Defaults match a file-backed project that declares nothing, so a host adds
/// only what it actually has.
#[derive(Debug, Default)]
pub struct SourceProject {
    pub config: ProjectConfig,
    pub source: String,
    /// Entry chunk precompiled by `compile_production_script`; replaces `source`.
    pub script_bytecode: Option<Vec<u8>>,
    pub job_sources: BTreeMap<String, String>,
    /// Modules the entry script may `require`, keyed by their path relative
    /// to the entry script's directory ("world/terrain.luau").
    pub script_modules: BTreeMap<String, String>,
    /// Module chunks precompiled by `compile_production_modules`, keyed like
    /// `script_modules`; replaces them.
    pub script_module_bytecode: BTreeMap<String, Vec<u8>>,
    pub scene: Option<SceneFile>,
    pub seed: u64,
    pub restored_save: Option<serde_json::Value>,
    /// What the host knows before the game begins, read with api.input.getHostData in Game.start.
    pub host_data: BTreeMap<String, serde_json::Value>,
    pub viewport_aspect: Option<f64>,
    pub viewport_size: Option<[u32; 2]>,
    /// Normalized left, top, right and bottom insets, available at Game.start.
    pub viewport_safe_area: Option<[f64; 4]>,
    /// Declared data assets and the bytes the host delivered for each.
    pub data_assets: Vec<crate::DataAssetDecl>,
    pub data: BTreeMap<String, Vec<u8>>,
    pub asset_catalog: Vec<crate::AssetCatalogEntry>,
    /// Strict unless a presenting host opts in; in force from `Game.start` on.
    pub error_policy: crate::ErrorPolicy,
    /// Group names from the project's image plan; empty without one.
    pub image_groups: Vec<String>,
    /// Texture selectors that may be held separately from named groups.
    pub image_streams: Vec<String>,
    /// The host applies api.assets.imageGroups requests and reports their state.
    pub image_group_host: bool,
}
