//! What an asset declaration is, how the manifest is loaded, and what makes it valid.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Component, Path},
};

use serde::{Deserialize, Serialize};

use super::project_path_from_path;
use crate::{
    bundle::BundleManager,
    diagnostics::{Diagnostic, EngineResult},
    project::{ProjectPaths, resolve_project_path},
};

pub const SUPPORTED_ASSET_MANIFEST_VERSION: u32 = 1;
pub const SUPPORTED_ASSET_KINDS: &[&str] = &["texture2d", "mesh3d", "spine", "effekseer", "audio", "data"];
const ACTIVE_ASSET_MANIFEST_BUNDLE_ID: &str = "asset-manifest";

#[derive(Debug, Clone, Deserialize, Serialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AssetManifest {
    #[serde(default = "default_manifest_version")]
    pub version: u32,
    #[serde(default)]
    pub assets: Vec<AssetSpec>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AssetSpec {
    pub id: String,
    pub source: String,
    #[serde(default = "default_asset_kind")]
    #[cfg_attr(feature = "dev-tools", schemars(schema_with = "asset_kind_schema"))]
    pub kind: String,
    #[serde(default = "default_asset_bundle")]
    pub bundle: String,
    /// Extra project-relative sources this asset cannot be used without, such
    /// as a Spine atlas and its texture pages. They are packed into the same
    /// bundle; the engine does not parse them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    /// Optional explicit encoding contract. Absence means legacy/unspecified,
    /// not that a host can decode this asset. Every companion still belongs in files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encoding: Option<AssetEncoding>,
    /// How `source` is produced: an importer turns source files into this
    /// asset's file before hosts read or pack it (docs/import-pipeline.md).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub import: Option<AssetImport>,
}

/// How an asset's file is made: copied `from` one root file, or produced by a
/// project importer.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AssetImport {
    /// `<root>:<path>`: the asset's file is that file, copied as it is. Takes
    /// no importer, inputs, params or product.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// A name registered in project.unone.json `import.importers`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub importer: Option<String>,
    /// Importer input -> `<root>:<path>` (a file under a declared import
    /// root) or `asset:<id>` (another asset: its import product, or its file).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub inputs: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
    pub params: serde_json::Value,
    /// Which importer product this asset's file holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub product: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AssetEncoding {
    pub format: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format_version: Option<String>,
    pub mime: String,
    /// Capability id the selected host must explicitly advertise. No extension inference.
    pub decoder: String,
    #[serde(default)]
    pub companions: Vec<AssetCompanion>,
    /// Decode the first time it is used instead of before the game starts. For
    /// a bank too large to decode up front; its first use starts late by as long
    /// as the decode takes. Data assets with the bytes decoder instead wait
    /// for an explicit request and a successful tick-boundary delivery.
    #[serde(default, skip_serializing_if = "is_false")]
    pub on_demand: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AssetCompanion {
    pub path: String,
    pub role: String,
    pub mime: String,
}

#[cfg(feature = "dev-tools")]
fn asset_kind_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({"type":"string", "enum": SUPPORTED_ASSET_KINDS})
}

pub(crate) fn load_for_pack(root: &Path, path: &Path) -> Result<AssetManifest, Box<Diagnostic>> {
    let path = project_path_from_path(root, path, "asset manifest")?;
    let manifest = load_asset_manifest_file(root, &path)?;
    for asset in &manifest.assets {
        let source = resolve_project_path(root, &asset.source)?;
        if !source.is_file() {
            return Err(Box::new(Diagnostic::error(
                "ASSET_SOURCE_NOT_FOUND",
                "Asset source not found",
                format!(
                    "Asset '{}' points to '{}', but the source file does not exist.",
                    asset.id, asset.source
                ),
            )));
        }
        for file in &asset.files {
            let companion = resolve_project_path(root, file)?;
            if !companion.is_file() {
                return Err(Box::new(Diagnostic::error(
                    "ASSET_SOURCE_NOT_FOUND",
                    "Asset companion file not found",
                    format!(
                        "Asset '{}' requires '{file}', but the file does not exist.",
                        asset.id
                    ),
                )));
            }
        }
    }
    Ok(manifest)
}

fn default_manifest_version() -> u32 {
    1
}

fn default_asset_kind() -> String {
    "texture2d".to_string()
}

fn default_asset_bundle() -> String {
    "content".to_string()
}

pub(crate) fn load_declared_manifest(
    paths: &ProjectPaths,
) -> Result<AssetManifest, Box<Diagnostic>> {
    let Some(manifest_path) = paths.asset_manifest.as_deref() else {
        return Err(Box::new(Diagnostic::error(
            "ASSET_MANIFEST_MISSING",
            "Project does not declare an asset manifest",
            "Set asset_manifest in project.unone.json so the host can resolve assets from the bundle.",
        )));
    };
    let manifest_path = project_path_from_path(&paths.root, manifest_path, "asset manifest")?;
    load_asset_manifest_file(&paths.root, &manifest_path)
}

/// Read, parse and validate the asset manifest file at `path`.
pub(super) fn load_asset_manifest_file(
    root: &Path,
    path: &Path,
) -> Result<AssetManifest, Box<Diagnostic>> {
    let text = fs::read_to_string(path).map_err(|error| {
        Box::new(Diagnostic::error(
            "ASSET_MANIFEST_READ_FAILED",
            "Unable to read asset manifest",
            format!("{}: {}", path.display(), error),
        ))
    })?;
    let manifest: AssetManifest = serde_json::from_str(&text).map_err(|error| {
        Box::new(Diagnostic::error(
            "ASSET_MANIFEST_INVALID",
            "Asset manifest is not valid JSON",
            format!("{}: {}", path.display(), error),
        ))
    })?;
    validate_asset_manifest(root, &manifest)?;
    Ok(manifest)
}

pub(crate) fn load_active_asset_manifest(
    root: &Path,
    manager: &BundleManager,
) -> Result<AssetManifest, Box<Diagnostic>> {
    let bytes = manager.read_active_bundle(ACTIVE_ASSET_MANIFEST_BUNDLE_ID)?;
    let manifest: AssetManifest = serde_json::from_slice(&bytes).map_err(|error| {
        Box::new(Diagnostic::error(
            "ASSET_ACTIVE_MANIFEST_INVALID",
            "Active asset manifest is not valid JSON",
            error.to_string(),
        ))
    })?;
    validate_asset_manifest(root, &manifest)?;
    Ok(manifest)
}

/// Load the game-owned asset manifest a host needs before resolving bundles.
///
/// The engine validates only the declaration contract: supported manifest
/// version, stable ids, project-relative sources, kind and bundle id.
pub fn manifest(project_root: impl AsRef<Path>) -> EngineResult<AssetManifest> {
    let (_, paths) = match ProjectPaths::discover(project_root) {
        Ok(value) => value,
        Err(diagnostic) => return EngineResult::failure(*diagnostic),
    };
    let manifest = match load_declared_manifest(&paths) {
        Ok(manifest) => manifest,
        Err(diagnostic) => return EngineResult::failure(*diagnostic),
    };
    EngineResult::success(manifest)
}

pub(crate) fn validate_asset_manifest(
    root: &Path,
    manifest: &AssetManifest,
) -> Result<(), Box<Diagnostic>> {
    if manifest.version != SUPPORTED_ASSET_MANIFEST_VERSION {
        return Err(Box::new(Diagnostic::error(
            "ASSET_MANIFEST_VERSION_INVALID",
            "Invalid asset manifest version",
            format!(
                "Only asset manifest version {} is supported; unsupported versions will not be silently treated as the current format.",
                SUPPORTED_ASSET_MANIFEST_VERSION
            ),
        )));
    }
    let mut ids = BTreeSet::new();
    for asset in &manifest.assets {
        validate_asset_spec(asset)?;
        if !ids.insert(asset.id.clone()) {
            return Err(Box::new(Diagnostic::error(
                "ASSET_MANIFEST_DUPLICATE_ID",
                "Asset manifest contains a duplicate asset id",
                format!("Asset id '{}' may be declared only once.", asset.id),
            )));
        }
        validate_asset_paths(root, asset)?;
    }
    Ok(())
}

pub(crate) fn validate_asset_paths(root: &Path, asset: &AssetSpec) -> Result<(), Box<Diagnostic>> {
    resolve_project_path(root, &asset.source)?;
    for file in &asset.files {
        resolve_project_path(root, file)?;
    }
    Ok(())
}

pub(crate) fn validate_asset_spec(asset: &AssetSpec) -> Result<(), Box<Diagnostic>> {
    validate_encoding(asset)?;
    validate_identity(asset)?;
    validate_files(asset)
}

/// The encoding contract, when declared: on demand only where it can be
/// streamed, nonblank format and decoder, MIME types, and one descriptor for
/// every companion file.
fn validate_encoding(asset: &AssetSpec) -> Result<(), Box<Diagnostic>> {
    let Some(encoding) = &asset.encoding else {
        return Ok(());
    };
    if encoding.on_demand && !(asset.kind=="audio" || (asset.kind=="data" && encoding.decoder=="bytes")) {
        return Err(Box::new(Diagnostic::error("ASSET_DEFERRED_INVALID", "Unsupported on-demand encoding",
            "Use on_demand with audio or a data asset using the bytes decoder.")));
    }
    let mime_valid = |mime: &str| {
        mime.split_once('/')
            .is_some_and(|(a, b)| !a.is_empty() && !b.is_empty())
            && !mime.chars().any(char::is_whitespace)
    };
    let mut described = BTreeSet::new();
    if encoding.format.trim().is_empty()
        || encoding.decoder.trim().is_empty()
        || !mime_valid(&encoding.mime)
        || encoding
            .format_version
            .as_ref()
            .is_some_and(|version| version.trim().is_empty())
        || encoding.companions.iter().any(|file| {
            file.role.trim().is_empty()
                || !mime_valid(&file.mime)
                || !asset.files.contains(&file.path)
                || !described.insert(&file.path)
        })
        || described.len() != asset.files.len()
    {
        return Err(Box::new(Diagnostic::error(
            "ASSET_ENCODING_INVALID",
            "Invalid asset encoding contract",
            "Declare nonblank format/decoder, MIME types, and exactly one role/MIME descriptor for every required files entry.",
        )));
    }
    Ok(())
}

/// The id, the kind and the bundle.
fn validate_identity(asset: &AssetSpec) -> Result<(), Box<Diagnostic>> {
    if !looks_like_asset_id(&asset.id) {
        let mut diagnostic = Diagnostic::error(
            "ASSET_ID_INVALID",
            "Invalid asset id",
            format!(
                "Asset id '{}' must be a stable identifier with a scheme, such as asset://characters/bird/red or mesh://car.",
                asset.id
            ),
        );
        diagnostic.facts = serde_json::json!({"asset_id": asset.id});
        return Err(Box::new(diagnostic));
    }
    if !is_supported_asset_kind(&asset.kind) || asset.bundle.trim().is_empty() {
        return Err(Box::new(Diagnostic::error(
            "ASSET_SPEC_INVALID",
            "Invalid asset spec kind or bundle",
            format!(
                "Asset '{}' must have kind texture2d, mesh3d, spine, effekseer, audio, or data, and bundle must not be empty.",
                asset.id
            ),
        )));
    }
    if !is_safe_bundle_id(&asset.bundle) {
        return Err(Box::new(Diagnostic::error(
            "ASSET_BUNDLE_ID_INVALID",
            "Invalid asset bundle id",
            format!(
                "Asset '{}' bundle '{}' may contain only a single safe name and no path separators.",
                asset.id, asset.bundle
            ),
        )));
    }
    Ok(())
}

/// The source and every companion file: project-relative, and each named
/// once.
fn validate_files(asset: &AssetSpec) -> Result<(), Box<Diagnostic>> {
    if !is_project_relative(&asset.source) {
        return Err(Box::new(Diagnostic::error(
            "ASSET_SOURCE_OUTSIDE_PROJECT",
            "Asset source is outside the project root",
            format!(
                "Asset '{}' source '{}' must be a project-relative path.",
                asset.id, asset.source
            ),
        )));
    }
    let mut files = BTreeSet::new();
    for file in &asset.files {
        if !is_project_relative(file) {
            return Err(Box::new(Diagnostic::error(
                "ASSET_SOURCE_OUTSIDE_PROJECT",
                "Asset companion file is outside the project root",
                format!(
                    "Asset '{}' files entry '{file}' must be a project-relative path.",
                    asset.id
                ),
            )));
        }
        if *file == asset.source {
            return Err(Box::new(Diagnostic::error(
                "ASSET_SPEC_INVALID",
                "Asset companion file duplicates the source",
                format!(
                    "Asset '{}' files must not list the source itself again.",
                    asset.id
                ),
            )));
        }
        if !files.insert(file) {
            return Err(Box::new(Diagnostic::error(
                "ASSET_SPEC_INVALID",
                "Duplicate asset companion file declaration",
                format!(
                    "Asset '{}' files must not list '{file}' more than once.",
                    asset.id
                ),
            )));
        }
    }
    Ok(())
}

fn looks_like_asset_id(id: &str) -> bool {
    let Some((scheme, path)) = id.split_once("://") else {
        return false;
    };
    !scheme.is_empty()
        && scheme.chars().all(|character| {
            character.is_ascii_alphanumeric() || character == '-' || character == '_'
        })
        && !path.trim().is_empty()
        && !id.chars().any(char::is_whitespace)
}

fn is_project_relative(source: &str) -> bool {
    if source.trim().is_empty() || source.contains('\\') || source.contains(':') {
        return false;
    }
    let path = Path::new(source);
    !path.is_absolute()
        && path
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
}

fn is_supported_asset_kind(kind: &str) -> bool {
    SUPPORTED_ASSET_KINDS.contains(&kind)
}

fn is_safe_bundle_id(bundle: &str) -> bool {
    bundle != "."
        && bundle != ".."
        && !bundle.is_empty()
        && !bundle.chars().any(|character| {
            character == '/' || character == '\\' || character == ':' || character.is_whitespace()
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explicit_encoding_requires_exact_companion_descriptors() {
        let mut asset: AssetSpec = serde_json::from_str(r#"{"id":"asset://actor","source":"actor.json","kind":"spine","files":["actor.atlas"],"encoding":{"format":"spine-json","mime":"application/json","decoder":"spine","companions":[{"path":"actor.atlas","role":"atlas","mime":"text/plain"}]}}"#).unwrap();
        validate_asset_spec(&asset).unwrap();
        let original = asset.clone();
        asset.encoding.as_mut().unwrap().companions.clear();
        assert_eq!(
            validate_asset_spec(&asset).unwrap_err().code,
            "ASSET_ENCODING_INVALID"
        );
        assert_ne!(asset, original);
        let mut typo = serde_json::to_value(original).unwrap();
        typo["encoding"]["decodre"] = serde_json::json!("spine");
        assert!(serde_json::from_value::<AssetSpec>(typo).is_err());
    }

    #[test]
    fn rejects_nonportable_asset_source_paths() {
        assert!(!is_project_relative(""));
        assert!(!is_project_relative("."));
        assert!(!is_project_relative(r"assets\bird.svg"));
        assert!(!is_project_relative("../outside.svg"));
        assert!(!is_project_relative("C:/outside.svg"));
        assert!(is_project_relative("assets/bird.svg"));
    }
}
