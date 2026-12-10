//! The importer cache: each run's outputs by run key, so an unchanged run is not repeated.
use crate::ImportValue;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;

// The cache keeps each product's data beside a description of its type.
pub(super) fn cache_store(dir: &Path, outputs: &BTreeMap<String, ImportValue>) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let mut meta = serde_json::Map::new();
    for (port, value) in outputs {
        let (kind, data) = match value {
            ImportValue::Bytes(bytes) => (json!({"type": "bytes"}), bytes.clone()),
            ImportValue::Image { width, height, rgba } => (json!({"type": "image", "width": width, "height": height}), rgba.clone()),
            ImportValue::Json(value) => (json!({"type": "json"}), value.to_string().into_bytes()),
        };
        std::fs::write(dir.join(format!("{port}.bin")), data)?;
        meta.insert(port.clone(), kind);
    }
    std::fs::write(dir.join("meta.json"), Value::Object(meta).to_string())
}
pub(super) fn cache_load(dir: &Path) -> Option<BTreeMap<String, ImportValue>> {
    let meta: BTreeMap<String, Value> = serde_json::from_slice(&std::fs::read(dir.join("meta.json")).ok()?).ok()?;
    let mut outputs = BTreeMap::new();
    for (port, kind) in meta {
        let data = std::fs::read(dir.join(format!("{port}.bin"))).ok()?;
        outputs.insert(
            port,
            match kind["type"].as_str()? {
                "bytes" => ImportValue::Bytes(data),
                "image" => {
                    ImportValue::Image { width: kind["width"].as_u64()? as u32, height: kind["height"].as_u64()? as u32, rgba: data }
                }
                "json" => ImportValue::Json(serde_json::from_slice(&data).ok()?),
                _ => return None,
            },
        );
    }
    Some(outputs)
}
