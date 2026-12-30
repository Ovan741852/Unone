//! What a runtime is given of the declared assets: the data assets with their
//! bytes, and the pictures it may name.

use std::collections::BTreeMap;

use crate::{
    asset_manifest::{AssetSpec, load_declared_manifest},
    data_assets::DataAssetDecl,
    diagnostics::Diagnostic,
    project_paths::ProjectPaths,
    project_paths::resolve_project_path,
    sprite_resources::AssetCatalogEntry,
};

/// Data asset declarations and the bytes of each eagerly read one, by id.
type ProjectDataAssets = (Vec<DataAssetDecl>, BTreeMap<String, Vec<u8>>);

/// Declarations and bytes for a project on disk, read from its asset manifest.
pub(crate) fn read_data_assets(paths: &ProjectPaths) -> Result<ProjectDataAssets, Box<Diagnostic>> {
    if paths.asset_manifest.is_none() {
        return Ok(Default::default());
    }
    let manifest = load_declared_manifest(paths)?;
    let mut decls = Vec::new();
    let mut bytes = BTreeMap::new();
    for asset in manifest.assets.iter().filter(|asset| asset.kind == "data") {
        let decl = data_asset_decl(asset);
        if decl.on_demand {
            decls.push(decl);
            continue;
        }
        let path = resolve_project_path(&paths.root, &asset.source)?;
        let data = std::fs::read(&path).map_err(|e| {
            Box::new(Diagnostic::error(
                "ASSET_DATA_READ_FAILED",
                "Invalid data asset",
                format!("Data asset '{}': {}: {e}", asset.id, path.display()),
            ))
        })?;
        bytes.insert(asset.id.clone(), data);
        decls.push(decl);
    }
    Ok((decls, bytes))
}

/// The declaration a manifest entry of kind "data" produces.
pub fn data_asset_decl(asset: &AssetSpec) -> DataAssetDecl {
    DataAssetDecl {
        id: asset.id.clone(),
        source: asset.source.clone(),
        loader: asset.encoding.as_ref().map_or_else(|| "bytes".to_string(), |e| e.decoder.clone()),
        on_demand: asset.encoding.as_ref().is_some_and(|e| e.on_demand),
    }
}

pub(crate) fn read_catalog(paths: &ProjectPaths) -> Result<Vec<AssetCatalogEntry>, Box<Diagnostic>> {
    if paths.asset_manifest.is_none() {
        return Ok(Vec::new());
    }
    Ok(load_declared_manifest(paths)?
        .assets
        .into_iter()
        .filter(|asset| asset.kind == "texture2d")
        .map(|asset| AssetCatalogEntry { id: asset.id, kind: asset.kind })
        .collect())
}
