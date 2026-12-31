//! The package's asset manifest as the renderer reads it.
use std::collections::{BTreeMap, HashMap};

use crate::Package;
use super::R;

/// content/assets.json's asset list.
pub(super) fn read_manifest(package: &Package) -> R<Vec<serde_json::Value>> {
    let mut manifest: serde_json::Value = serde_json::from_slice(&package.get("content/assets.json")?)
        .map_err(|e| e.to_string())?;
    match manifest.get_mut("assets").map(serde_json::Value::take) {
        Some(serde_json::Value::Array(assets)) => Ok(assets),
        _ => Err("ASSET_MANIFEST_INVALID".into()),
    }
}

// Index once without changing manifest iteration/upload order. The SDK rejects
// duplicate IDs; enforce the same contract here instead of choosing one entry.
pub(super) fn index_assets(assets: &[serde_json::Value]) -> R<HashMap<&str, &serde_json::Value>> {
    let mut index = HashMap::with_capacity(assets.len());
    for asset in assets {
        let id = asset["id"].as_str().ok_or("ASSET_ID_MISSING")?;
        if index.insert(id, asset).is_some() {
            return Err(format!("ASSET_MANIFEST_DUPLICATE_ID: {id}"));
        }
    }
    Ok(index)
}

pub(super) fn indexed_texture<'a>(index: &HashMap<&str, &'a serde_json::Value>, id: &str) -> R<&'a serde_json::Value> {
    index.get(id).copied()
        .filter(|asset| asset["kind"].as_str() == Some("texture2d"))
        .ok_or_else(|| "MESH_TEXTURE_MISSING".to_owned())
}

/// .hdr data assets by id, kept for lighting.environment and decoded on demand.
pub(super) fn environment_sources(assets: &[serde_json::Value], package: &Package) -> R<BTreeMap<String, Vec<u8>>> {
    let mut sources = BTreeMap::new();
    for asset in assets.iter().filter(|asset| asset["kind"] == "data") {
        if let (Some(id), Some(source)) = (asset["id"].as_str(), asset["source"].as_str())
            && source.to_ascii_lowercase().ends_with(".hdr")
        {
            sources.insert(id.to_string(), package.get(&format!("content/{source}"))?.to_vec());
        }
    }
    Ok(sources)
}

#[cfg(test)]
mod tests {
    use super::{index_assets, indexed_texture};

    #[test]
    fn asset_index_matches_linear_texture_lookup_without_reordering() {
        let assets = serde_json::json!([
            {"id":"mesh://quad","kind":"mesh3d","source":"quad.mesh.json"},
            {"id":"texture://atlas-b","kind":"texture2d","source":"b.png"},
            {"id":"audio://click","kind":"audio","source":"click.wav"},
            {"id":"texture://atlas-a","kind":"texture2d","source":"a.png"}
        ]);
        let assets = assets.as_array().unwrap();
        let before = assets.clone();
        let index = index_assets(assets).unwrap();
        for id in ["texture://atlas-a", "texture://atlas-b", "texture://atlas-a"] {
            let old = assets.iter().find(|asset| asset["id"] == id).unwrap();
            let new = indexed_texture(&index, id).unwrap();
            assert!(std::ptr::eq(old, new), "the exact descriptor is reused");
            assert_eq!(old["source"], new["source"]);
        }
        assert_eq!(*assets, before);
        assert_eq!(indexed_texture(&index, "texture://missing").unwrap_err(), "MESH_TEXTURE_MISSING");
        assert_eq!(indexed_texture(&index, "mesh://quad").unwrap_err(), "MESH_TEXTURE_MISSING");
    }

    #[test]
    fn asset_index_rejects_duplicate_ids_including_identical_and_cross_kind_entries() {
        for second in [
            serde_json::json!({"id":"texture://same","kind":"texture2d","source":"a.png"}),
            serde_json::json!({"id":"texture://same","kind":"texture2d","source":"b.png"}),
            serde_json::json!({"id":"texture://same","kind":"mesh3d","source":"b.mesh.json"}),
        ] {
            let assets = [serde_json::json!({"id":"texture://same","kind":"texture2d","source":"a.png"}), second];
            assert_eq!(index_assets(&assets).unwrap_err(), "ASSET_MANIFEST_DUPLICATE_ID: texture://same");
        }
        assert_eq!(index_assets(&[serde_json::json!({"kind":"texture2d","source":"a.png"})]).unwrap_err(), "ASSET_ID_MISSING");
    }

    /// CPU-only differential against an external verified export. The legacy
    /// linear reference is memoized per distinct texture ID; every mesh still
    /// compares its exact descriptor/source against the new registry result.
    #[test]
    fn external_asset_index_differential() {
        let Some(root) = std::env::var_os("UNONE_NATIVE_ASSET_LOOKUP_FIXTURE") else {
            eprintln!("UNONE_NATIVE_ASSET_LOOKUP_FIXTURE unset; external manifest not exercised");
            return;
        };
        let root = std::path::PathBuf::from(root);
        let manifest: serde_json::Value = serde_json::from_slice(
            &std::fs::read(root.join("content/assets.json")).expect("read external asset manifest")
        ).expect("external asset manifest JSON");
        let assets = manifest["assets"].as_array().expect("external asset array");
        assert!(!assets.is_empty());
        let index = index_assets(assets).expect("external IDs must follow SDK uniqueness");
        let mut old_textures = std::collections::HashMap::new();
        let mut meshes = 0usize;
        let mut old_comparisons = 0u64;
        let mut comparisons_on_misses = 0u64;
        for asset in assets {
            if asset["kind"] != "mesh3d" { continue; }
            let path = asset["source"].as_str().expect("mesh source");
            assert!(crate::safe_package_path(path), "external fixture mesh source must stay within content");
            let mesh: serde_json::Value = serde_json::from_slice(
                &std::fs::read(root.join("content").join(path)).expect("read external mesh")
            ).expect("external mesh JSON");
            let id = mesh["texture"].as_str().expect("mesh texture ID");
            let (old, position) = *old_textures.entry(id.to_owned()).or_insert_with(|| {
                let (position, old) = assets.iter().enumerate()
                    .find(|(_, candidate)| candidate["id"] == mesh["texture"])
                    .expect("legacy linear texture lookup");
                comparisons_on_misses += position as u64 + 1;
                (old, position as u64 + 1)
            });
            let new = indexed_texture(&index, id).expect("indexed texture lookup");
            assert!(std::ptr::eq(old, new), "mesh {} changed descriptor", asset["id"]);
            assert_eq!(old["source"], new["source"], "mesh {} changed source", asset["id"]);
            old_comparisons += position;
            meshes += 1;
        }
        assert!(meshes > 0);
        eprintln!("NATIVE_ASSET_INDEX_DIFFERENTIAL {}", serde_json::json!({
            "assets":assets.len(), "mesh_source_matches":meshes, "distinct_mesh_textures":old_textures.len(),
            "old_linear_comparisons":old_comparisons, "legacy_reference_comparisons":comparisons_on_misses,
            "geometry_or_source_modified":false, "gpu_exercised":false
        }));
    }
}
