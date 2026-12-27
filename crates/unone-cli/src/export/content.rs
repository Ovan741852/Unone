//! The game content every player export packages: the payload the player
//! ingests (config, scripts, scene, data declarations) and the asset files,
//! each checked against what the players can decode.
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{fs, path::Path};
use unone_engine::MeshAsset as StaticMesh;

use super::{digest, inside};

type ExportContent =
    (unone_engine::ProjectConfig, unone_engine::SystemSettings, Value, Vec<(String, Vec<u8>)>, Option<super::scenes::Scenes>);

pub(crate) fn content(project: &Path) -> Result<ExportContent> {
    // Imported assets' files are produced before any export reads them.
    unone_engine::prepare_imports(project).map_err(|e| unone_engine::CodedError::new(e.code, e.explanation))?;
    let mut files = Vec::new();
    let (config, _) =
        unone_engine::ProjectPaths::discover(project).map_err(|e| unone_engine::CodedError::with_text(e.code, e.explanation))?;
    let settings =
        unone_engine::SystemSettings::from_config(&config).map_err(|e| unone_engine::CodedError::with_text(e.code, e.explanation))?;
    let scene: Value =
        if let Some(path) = &config.main_scene { serde_json::from_slice(&fs::read(inside(project, path)?)?)? } else { Value::Null };
    let mut assets = packaged_assets(project, &config, &settings, &mut files)?;
    let scenes = super::scenes::compile(project, &mut assets, &mut files)?;
    let (mut payload, mut data_assets) = player_payload(project, &config, &scene, &assets, &files, scenes.as_ref())?;
    for entity in scene["entities"].as_array().into_iter().flatten() {
        if let Some(mesh) = entity["mesh3d"]["asset"].as_str() {
            ensure!(
                ["mesh://primitive/box", "mesh://primitive/sphere"].contains(&mesh)
                    || assets["assets"].as_array().unwrap().iter().any(|a| a["id"] == mesh && a["kind"] == "mesh3d"),
                coded!("PLAYER_DECODER_UNAVAILABLE", "mesh {mesh}; declare a supported mesh asset")
            );
        }
    }
    if !data_assets.is_empty() {
        share_data_sources(&mut data_assets, &files)?;
        payload["data_assets"] = serde_json::to_value(&data_assets)?;
    }
    push_unique_content_file(&mut files, "content/engine-api.json".into(), serde_json::to_vec(&engine_api(&payload))?)?;
    push_unique_content_file(&mut files, "content/project.json".into(), serde_json::to_vec(&payload)?)?;
    push_unique_content_file(&mut files, "content/assets.json".into(), serde_json::to_vec(&assets)?)?;
    Ok((config, settings, assets, files, scenes))
}

/// The engine APIs the game's scripts name. A player that lacks one says so before the game starts. This is a file
/// of its own because players refuse fields they do not know in project.json.
fn engine_api(payload: &Value) -> Value {
    let modules = payload["script_modules"].as_object().into_iter().flat_map(|all| all.values());
    let sources = std::iter::once(&payload["script"]).chain(modules).filter_map(Value::as_str);
    json!({"version": 1, "uses": unone_engine::api_used_by(sources)})
}

/// True for a game that draws a UI over the whole of any screen and never asks which part a phone leaves free. A game
/// of one fixed shape is left alone: its host puts bars around it.
pub(crate) fn safe_area_unread(files: &[(String, Vec<u8>)]) -> bool {
    let Some((_, bytes)) = files.iter().find(|(path, _)| path == "content/project.json") else { return false };
    let Ok(payload) = serde_json::from_slice::<Value>(bytes) else { return false };
    let modules = payload["script_modules"].as_object().into_iter().flat_map(|all| all.values());
    let sources: Vec<&str> = std::iter::once(&payload["script"]).chain(modules).filter_map(Value::as_str).collect();
    let says = |words: &[&str]| sources.iter().any(|source| words.iter().any(|word| source.contains(word)));
    payload["config"]["display"]["aspect"] != "keep"
        && says(&["ui.setRoot"])
        && !says(&["safeBounds", "safeInsets", "safeRect", "fitSafeArea"])
}

/// The payload the player ingests, already run through the player's own
/// ingestion contract, with the data assets it declares.
fn player_payload(
    project: &Path,
    config: &unone_engine::ProjectConfig,
    scene: &Value,
    assets: &Value,
    files: &[(String, Vec<u8>)],
    scenes: Option<&super::scenes::Scenes>,
) -> Result<(Value, Vec<unone_engine::DataAssetDecl>)> {
    let job_sources: std::collections::BTreeMap<_, _> =
        config.job_scripts.iter().map(|(id, path)| Ok((id.clone(), fs::read_to_string(inside(project, path)?)?))).collect::<Result<_>>()?;
    let entry = inside(project, &config.entry_script)?;
    let script_modules = unone_engine::read_script_modules(&entry).map_err(|e| unone_engine::CodedError::new(e.code, e.explanation))?;
    let mut payload = json!({"job_sources":job_sources,"config":config,"script":fs::read_to_string(&entry)?,"scene":scene});
    if !script_modules.is_empty() {
        payload["script_modules"] = json!(script_modules);
    }
    // Every player validates api.assets.imageGroups names against the plan the
    // project declares, whether or not its host holds the images.
    if let Some(scenes) = scenes {
        super::scenes::selectors(scenes, &mut payload)?;
    } else {
        let preloads =
            unone_engine::image_preload_declarations(project).map_err(|e| unone_engine::CodedError::new(e.code, e.explanation))?;
        if !preloads.groups.is_empty() {
            payload["image_groups"] = json!(preloads.groups);
        }
        if !preloads.streams.is_empty() {
            payload["image_streams"] = json!(preloads.streams);
        }
    }
    // Data assets travel as content files; the payload only declares them.
    let (data_assets, asset_catalog) = manifest_declarations(assets)?;
    let packaged: std::collections::HashMap<_, _> =
        files.iter().filter_map(|(path, bytes)| Some((path.strip_prefix("content/")?, bytes))).collect();
    let data = data_assets
        .iter()
        .filter(|asset| !asset.on_demand)
        .map(|asset| (asset.id.clone(), packaged[asset.source.as_str()].clone()))
        .collect();
    if !data_assets.is_empty() {
        payload["data_assets"] = serde_json::to_value(&data_assets)?;
    }
    if !asset_catalog.is_empty() {
        payload["asset_catalog"] = serde_json::to_value(&asset_catalog)?;
    }
    // Exercise the exact player ingestion contract before creating any output.
    unone_engine::HostProject::parse(&serde_json::to_vec(&payload)?)
        .map_err(|e| unone_engine::CodedError::with_text(e.code, e.explanation))?
        .into_runtime_with_data(42, data)
        .map_err(|e| unone_engine::CodedError::with_text(e.code, e.explanation))?;
    // Players derive the catalog from content/assets.json, which they load
    // anyway; shipping a second copy would grow project.json by the manifest.
    if let Some(payload) = payload.as_object_mut() {
        payload.remove("asset_catalog");
    }
    Ok((payload, data_assets))
}

/// The data assets the asset manifest declares, and the catalog of the assets
/// that can back sprite resources; both empty without a manifest.
pub(super) fn manifest_declarations(assets: &Value) -> Result<(Vec<unone_engine::DataAssetDecl>, Vec<Value>)> {
    let manifest: unone_engine::AssetManifest = serde_json::from_value(assets.clone())?;
    // Only textures can back sprite resources.
    let asset_catalog =
        manifest.assets.iter().filter(|asset| asset.kind == "texture2d").map(|asset| json!({"id":asset.id,"kind":asset.kind})).collect();
    let data_assets = manifest.assets.iter().filter(|asset| asset.kind == "data").map(unone_engine::data_asset_decl).collect();
    Ok((data_assets, asset_catalog))
}

/// The asset manifest, with each asset's files packaged once it is one the
/// players can decode.
fn packaged_assets(
    project: &Path,
    config: &unone_engine::ProjectConfig,
    settings: &unone_engine::SystemSettings,
    files: &mut Vec<(String, Vec<u8>)>,
) -> Result<Value> {
    Ok(if let Some(path) = &config.asset_manifest {
        let assets: unone_engine::AssetManifest = serde_json::from_slice(&fs::read(inside(project, path)?)?)?;
        ensure!(assets.version == 1, "unsupported asset manifest version");
        for asset in &assets.assets {
            if !["texture2d", "audio", "mesh3d", "effekseer", "data"].contains(&asset.kind.as_str()) {
                bail!(coded!("PLAYER_DECODER_UNAVAILABLE", "{} ({})", asset.id, asset.kind));
            }
            if asset.kind == "effekseer" {
                ensure!(settings.is_enabled("effekseer"), coded!("SYSTEM_DISABLED", "effekseer assets require systems.effekseer=true"));
                validate_effekseer(project, asset)?;
            }
            if asset.kind == "mesh3d" {
                validate_mesh(project, asset, &assets)?;
            }
            for path in std::iter::once(&asset.source).chain(&asset.files) {
                push_unique_content_file(files, format!("content/{path}"), fs::read(inside(project, path)?)?)?;
            }
        }
        serde_json::to_value(assets)?
    } else {
        json!({"version":1,"assets":[]})
    })
}

/// A legacy SKFE 1500 effect names its companion files in six resource
/// tables; each must be declared in the asset's files and lie inside the
/// project.
fn validate_effekseer(project: &Path, asset: &unone_engine::AssetSpec) -> Result<()> {
    let bytes = fs::read(inside(project, &asset.source)?)?;
    ensure!(
        bytes.starts_with(b"SKFE") && bytes.get(4..8) == Some(1500_i32.to_le_bytes().as_slice()),
        coded!("PLAYER_DECODER_UNAVAILABLE", "{} requires legacy SKFE 1500 with declared companions", asset.id)
    );
    let mut table = ResourceTable { bytes: &bytes, offset: 8 };
    for _ in 0..6 {
        let count = table.count()?;
        for _ in 0..count {
            let name = table.name()?;
            ensure!(!name.is_empty() && !name.split('/').any(|p| p == ".."), coded!("EFFEKSEER_INVALID", "resource path"));
            let companion = Path::new(&asset.source).parent().unwrap().join(name).to_string_lossy().replace('\\', "/");
            ensure!(asset.files.contains(&companion), coded!("EFFEKSEER_COMPANION_MISSING", "{companion}; declare it in asset.files"));
            inside(project, &companion)?;
        }
    }
    Ok(())
}

/// Reads an SKFE resource table: little-endian i32 counts and lengths, then
/// UTF-16 names.
struct ResourceTable<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl ResourceTable<'_> {
    /// The next little-endian i32; EFFEKSEER_INVALID naming `what` when the table ends first.
    fn i32(&mut self, what: &str) -> Result<i32> {
        let bytes = self.bytes.get(self.offset..self.offset + 4).with_context(|| coded!("EFFEKSEER_INVALID", "{what}"))?;
        let value = i32::from_le_bytes(bytes.try_into()?);
        self.offset += 4;
        Ok(value)
    }

    fn count(&mut self) -> Result<usize> {
        let value = self.i32("truncated resource table")?;
        ensure!((0..=4096).contains(&value), coded!("EFFEKSEER_INVALID", "resource count/length"));
        Ok(value as usize)
    }

    /// The next name, without trailing NULs and with forward slashes.
    fn name(&mut self) -> Result<String> {
        let length = self.i32("resource length")?;
        ensure!((1..=4096).contains(&length), coded!("EFFEKSEER_INVALID", "resource name"));
        let raw = self
            .bytes
            .get(self.offset..self.offset + length as usize * 2)
            .with_context(|| coded!("EFFEKSEER_INVALID", "truncated resource name"))?;
        self.offset += raw.len();
        let name = String::from_utf16(&raw.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect::<Vec<_>>())?;
        Ok(name.trim_end_matches('\0').replace('\\', "/"))
    }
}

/// A mesh asset is converted .mesh.json whose texture is a declared texture.
fn validate_mesh(project: &Path, asset: &unone_engine::AssetSpec, manifest: &unone_engine::AssetManifest) -> Result<()> {
    ensure!(asset.source.ends_with(".mesh.json"), coded!("PLAYER_DECODER_UNAVAILABLE", "{} requires .mesh.json conversion", asset.id));
    let data: StaticMesh = serde_json::from_slice(&fs::read(inside(project, &asset.source)?)?)?;
    data.validate()?;
    ensure!(
        manifest.assets.iter().any(|a| a.id == data.texture && a.kind == "texture2d"),
        coded!("MESH_TEXTURE_MISSING", "{}", data.texture)
    );
    Ok(())
}

// Logical IDs and their decoders remain independent. Pick the first declared
// source for identical packaged bytes, even when their original paths differ.
pub(super) fn share_data_sources(assets: &mut [unone_engine::DataAssetDecl], files: &[(String, Vec<u8>)]) -> Result<()> {
    use std::collections::HashMap;
    let packaged: HashMap<_, _> =
        files.iter().filter_map(|(path, bytes)| Some((path.strip_prefix("content/")?, bytes.as_slice()))).collect();
    let mut sources = HashMap::new();
    for asset in assets {
        let bytes = *packaged.get(asset.source.as_str()).with_context(|| format!("Missing packaged data asset {}", asset.source))?;
        let source = sources.entry(bytes).or_insert_with(|| asset.source.clone());
        asset.source.clone_from(source);
    }
    Ok(())
}

/// Replaces the payload's entry and module sources with production bytecode
/// served beside it, so the player neither parses source out of JSON nor
/// compiles at load. Every module is compiled, required at start or not.
/// `native_codegen` must match the target runtime, whose bytecode format
/// includes its type-information level. Returns the SHA-256 of each source it
/// compiled, so tools that check an export against its project (the image
/// plan publisher) can still do so once the source is gone.
pub(crate) fn precompile_scripts(files: &mut Vec<(String, Vec<u8>)>, native_codegen: bool) -> Result<Value> {
    let index = files.iter().position(|(path, _)| path == "content/project.json").context("content/project.json missing")?;
    let mut payload: Value = serde_json::from_slice(&files[index].1)?;
    let source = payload.as_object_mut().and_then(|p| p.remove("script")).with_context(|| coded!("ENTRY_SCRIPT_MISSING"))?;
    let source = source.as_str().with_context(|| coded!("ENTRY_SCRIPT_MISSING"))?.to_owned();
    let mut sources = json!({"entry_sha256": digest(source.as_bytes())});
    let compiled = unone_engine::compile_production_script(&source, native_codegen)
        .map_err(|error| anyhow::anyhow!(coded!("SCRIPT_COMPILE_FAILED", "{error}")))?;
    // Shipped zlib-compressed: hosts send `.luaubc` uncompressed, and core inflates it.
    let decl = unone_engine::ScriptBytecodeDecl {
        source: "script.luaubc".into(),
        format: compiled.format,
        byte_length: compiled.bytes.len(),
        encoding: Some(unone_engine::BytecodeEncoding::Zlib),
    };
    payload["script_bytecode"] = serde_json::to_value(&decl)?;
    let mut bytecode_files = vec![(decl.source, unone_engine::encode_bytecode(&compiled.bytes))];
    if let Some(modules) = payload.as_object_mut().and_then(|p| p.remove("script_modules")) {
        let modules: std::collections::BTreeMap<String, String> = serde_json::from_value(modules)?;
        sources["modules"] =
            json!(modules.iter().map(|(path, text)| (path.clone(), digest(text.as_bytes()))).collect::<std::collections::BTreeMap<_, _>>());
        let compiled = unone_engine::compile_production_modules(&modules, native_codegen)
            .map_err(|error| anyhow::anyhow!(coded!("SCRIPT_COMPILE_FAILED", "{error}")))?;
        let decl = unone_engine::ScriptModuleBytecodeDecl {
            source: "script-modules.luaubc".into(),
            format: compiled.format,
            byte_length: compiled.bytes.len(),
            modules: compiled.modules,
            encoding: Some(unone_engine::BytecodeEncoding::Zlib),
        };
        payload["script_module_bytecode"] = serde_json::to_value(&decl)?;
        bytecode_files.push((decl.source, unone_engine::encode_bytecode(&compiled.bytes)));
    }
    let encoded = serde_json::to_vec(&payload)?;
    unone_engine::HostProject::parse(&encoded).map_err(|e| unone_engine::CodedError::with_text(e.code, e.explanation))?;
    files[index].1 = encoded;
    for (source, bytes) in bytecode_files {
        push_unique_content_file(files, format!("content/{source}"), bytes)?;
    }
    Ok(sources)
}

/// What the native players, which build every declared shader material the same
/// way (unone-shader), would refuse: an author reads the error here, not a
/// player on the screen.
pub(crate) fn native_shader_errors(files: &[(String, Vec<u8>)]) -> Result<Vec<String>> {
    let Some((_, bytes)) = files.iter().find(|(path, _)| path == "content/project.json") else {
        return Ok(vec![]);
    };
    let payload: Value = serde_json::from_slice(bytes)?;
    let mut errors = vec![];
    for (id, material) in payload["scene"]["shader_materials"].as_object().into_iter().flatten() {
        errors.extend(unone_shader::check(id, &serde_json::from_value(material.clone())?).err());
    }
    Ok(errors)
}

/// A native export stops at the first of them.
pub(crate) fn native_shader_gate(files: &[(String, Vec<u8>)]) -> Result<()> {
    if let Some(error) = native_shader_errors(files)?.first() {
        bail!(coded!("HOST_SHADER_UNSUPPORTED", "{error}\nFix the material for native players, or export --target web"));
    }
    Ok(())
}

pub(super) fn push_unique_content_file(files: &mut Vec<(String, Vec<u8>)>, path: String, bytes: Vec<u8>) -> Result<()> {
    if let Some((_, existing)) = files.iter().find(|(existing_path, _)| existing_path == &path) {
        ensure!(existing == &bytes, coded!("PLAYER_CONTENT_CONFLICT", "{path} is referenced with different bytes"));
        return Ok(());
    }
    files.push((path, bytes));
    Ok(())
}

#[cfg(test)]
mod content_file_tests {
    use super::{push_unique_content_file, share_data_sources};

    #[test]
    fn shared_data_sources_keep_logical_ids_loaders_and_distinct_bytes() {
        let decl = |name: &str, loader: &str| unone_engine::DataAssetDecl {
            id: name.into(),
            source: format!("{name}.bin"),
            loader: loader.into(),
            on_demand: false,
        };
        let mut assets = vec![decl("a", "bytes"), decl("b", "text"), decl("c", "bytes")];
        let files = vec![("content/c.bin".into(), vec![0, 2]), ("content/b.bin".into(), vec![0, 1]), ("content/a.bin".into(), vec![0, 1])];
        share_data_sources(&mut assets, &files).unwrap();
        assert_eq!(assets[0], decl("a", "bytes"));
        assert_eq!(assets[1], unone_engine::DataAssetDecl { source: "a.bin".into(), ..decl("b", "text") });
        assert_eq!(assets[2], decl("c", "bytes"));
    }

    #[test]
    fn identical_references_are_deduplicated() {
        let mut files = Vec::new();
        push_unique_content_file(&mut files, "content/shared.png".into(), vec![1, 2, 3]).unwrap();
        push_unique_content_file(&mut files, "content/shared.png".into(), vec![1, 2, 3]).unwrap();
        assert_eq!(files.len(), 1);
    }

    #[test]
    fn conflicting_references_are_rejected() {
        let mut files = Vec::new();
        push_unique_content_file(&mut files, "content/shared.png".into(), vec![1, 2, 3]).unwrap();
        let error = push_unique_content_file(&mut files, "content/shared.png".into(), vec![9]);
        assert!(error.is_err());
        assert_eq!(files.len(), 1);
    }
}
