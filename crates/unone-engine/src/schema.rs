//! Generated structural contracts. Runtime validators remain authoritative for
//! constraints involving values, file contents, cross-references and host capabilities.
use serde_json::Value;

pub const SCHEMA_NAMES: &[&str] = &[
    "ui", "project", "scene", "scenes", "test", "asset", "bundle", "particle", "shader", "mesh", "heightfield", "heightfield-patch",
    "input", "host-project", "developer", "preview-request", "debug-control", "debug-tab", "body3d", "ray3d", "cast3d", "overlap3d",
    "joint3d",
];

pub fn contract_schema(name: &str) -> Option<Value> {
    // The scene loading declaration is validated by the bundled JS compiler.
    if name == "scenes" {
        return Some(serde_json::from_str(include_str!("../../../docs/scenes.schema.json")).expect("scene loading schema"));
    }
    let schema = match name {
        "ui" => schemars::schema_for!(crate::ui::RawUiTree),
        "project" => schemars::schema_for!(crate::ProjectConfig),
        "scene" => schemars::schema_for!(crate::SceneFile),
        "test" => schemars::schema_for!(crate::TestSpec),
        "mesh" => schemars::schema_for!(crate::MeshAsset),
        "heightfield" => schemars::schema_for!(crate::HeightfieldDefinition),
        "heightfield-patch" => schemars::schema_for!(crate::HeightfieldPatch),
        "particle" => schemars::schema_for!(crate::ParticleDefinition),
        "shader" => schemars::schema_for!(crate::ShaderMaterialDefinition),
        "bundle" => schemars::schema_for!(crate::BundleManifest),
        "asset" => schemars::schema_for!(crate::AssetManifest),
        "input" => schemars::schema_for!(crate::InputFrame),
        "host-project" => schemars::schema_for!(crate::HostProject),
        "developer" => schemars::schema_for!(crate::DeveloperRequest),
        "preview-request" => schemars::schema_for!(crate::PreviewRequest),
        "debug-control" => schemars::schema_for!(crate::DebugControl),
        "debug-tab" => schemars::schema_for!(crate::DebugTab),
        "body3d" => schemars::schema_for!(crate::rigid3d::Body3D),
        "ray3d" => schemars::schema_for!(crate::rigid3d::Ray3D),
        "cast3d" => schemars::schema_for!(crate::rigid3d::Cast3D),
        "overlap3d" => schemars::schema_for!(crate::rigid3d::Overlap3D),
        "joint3d" => schemars::schema_for!(crate::rigid3d::Joint3D),
        _ => return None,
    };
    let mut value = serde_json::to_value(schema).expect("schema serializes");
    if name == "developer" {
        value["type"] = serde_json::json!("object");
    }
    if name == "ui" {
        patch_ui_schema(&mut value);
    }
    value["$id"] = serde_json::json!(format!("https://unone.dev/schema/{name}.schema.json"));
    value["$comment"] = serde_json::json!(
        "Generated from Rust deserialization types by game schema. Do not edit. Runtime semantic validators additionally check ranges, references, formats and capabilities."
    );
    Some(value)
}

/// The request type CLI and MCP share.
pub fn developer_request_schema() -> Value {
    contract_schema("developer").expect("developer schema is registered")
}

/// What the `ui` contract states beyond its Rust types: no null fields, the
/// contract limits, and the value ranges the parser checks.
fn patch_ui_schema(value: &mut Value) {
    deny_null(value);
    let contract = crate::ui::ui_contract();
    value["x-unone-ui-contract"] = serde_json::to_value(contract).unwrap();
    value["$defs"]["UiBudget"]["properties"]["max_nodes"]["minimum"] = serde_json::json!(1);
    value["$defs"]["UiBudget"]["properties"]["max_nodes"]["maximum"] = serde_json::json!(contract.host_max_nodes);
    value["properties"]["children"]["maxItems"] = serde_json::json!(contract.host_max_nodes);
    value["$defs"]["RawUiNode"]["properties"]["quads"]["minItems"] = serde_json::json!(1);
    value["$defs"]["RawUiNode"]["properties"]["quads"]["maxItems"] = serde_json::json!(contract.host_max_nodes - 1);
    value["$defs"]["RawUiNode"]["properties"]["pixel_snap"]["default"] = serde_json::json!(false);
    value["$defs"]["RawUiNode"]["properties"]["decorative_overlay"]["default"] = serde_json::json!(false);
    value["$defs"]["UiImageQuad"]["properties"]["asset"]["minLength"] = serde_json::json!(1);
    value["$defs"]["UiImageQuad"]["properties"]["opacity"]["minimum"] = serde_json::json!(0);
    value["$defs"]["UiImageQuad"]["properties"]["opacity"]["maximum"] = serde_json::json!(1);
    value["$defs"]["UiImageQuad"]["properties"]["tint"]["items"]["minimum"] = serde_json::json!(0);
    value["$defs"]["UiImageQuad"]["properties"]["tint"]["items"]["maximum"] = serde_json::json!(1);
    value["$defs"]["UiImageQuad"]["properties"]["tint"]["minItems"] = serde_json::json!(3);
    value["$defs"]["UiImageQuad"]["properties"]["tint"]["maxItems"] = serde_json::json!(3);
    for field in ["font_size", "border_width", "border_radius"] {
        value["$defs"]["UiStyle"]["properties"][field]["maximum"] = serde_json::json!(100);
        let bound = if field == "font_size" { "exclusiveMinimum" } else { "minimum" };
        value["$defs"]["UiStyle"]["properties"][field][bound] = serde_json::json!(0);
    }
    for (field, minimum, maximum) in
        [("font_weight", 100.0, 900.0), ("line_height", 0.5, 4.0), ("letter_spacing", -10.0, 10.0), ("opacity", 0.0, 1.0)]
    {
        value["$defs"]["UiStyle"]["properties"][field]["minimum"] = serde_json::json!(minimum);
        value["$defs"]["UiStyle"]["properties"][field]["maximum"] = serde_json::json!(maximum);
    }
    for field in ["left", "top", "right", "bottom"] {
        value["$defs"]["UiInsets"]["properties"][field]["minimum"] = serde_json::json!(0);
        value["$defs"]["UiInsets"]["properties"][field]["maximum"] = serde_json::json!(100);
    }
    for field in ["color", "background", "border_color"] {
        value["$defs"]["UiStyle"]["properties"][field]["items"]["minimum"] = serde_json::json!(0);
        value["$defs"]["UiStyle"]["properties"][field]["items"]["maximum"] = serde_json::json!(1);
    }
    value["$defs"]["UiStyle"]["properties"]["font_family"]["minLength"] = serde_json::json!(1);
    value["$defs"]["UiStyle"]["properties"]["font_family"]["maxLength"] = serde_json::json!(256);
    for field in ["offset_x", "offset_y"] {
        value["$defs"]["UiTextShadow"]["properties"][field]["minimum"] = serde_json::json!(-100);
        value["$defs"]["UiTextShadow"]["properties"][field]["maximum"] = serde_json::json!(100);
    }
    value["$defs"]["UiTextShadow"]["properties"]["color"]["items"]["minimum"] = serde_json::json!(0);
    value["$defs"]["UiTextShadow"]["properties"]["color"]["items"]["maximum"] = serde_json::json!(1);
}

/// The `ui` contract refuses a field set to null (`UI_FIELD_NULL`): a field
/// left out is unset. schemars writes an `Option` as nullable with a null
/// default, so take null back out of every type, `anyOf` and default.
fn deny_null(value: &mut Value) {
    match value {
        Value::Object(map) => {
            if map.get("default").is_some_and(Value::is_null) {
                map.remove("default");
            }
            if let Some(Value::Array(types)) = map.get_mut("type") {
                types.retain(|kind| kind != "null");
                if let [only] = types.as_slice() {
                    let only = only.clone();
                    map.insert("type".into(), only);
                }
            }
            let null = serde_json::json!({"type": "null"});
            if let Some(Value::Array(choices)) = map.get_mut("anyOf") {
                choices.retain(|choice| *choice != null);
                if let [Value::Object(only)] = choices.as_slice() {
                    let only = only.clone();
                    map.remove("anyOf");
                    map.extend(only);
                }
            }
            map.values_mut().for_each(deny_null);
        }
        Value::Array(items) => items.iter_mut().for_each(deny_null),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn checked_in_schemas_match_runtime_types() {
        let docs = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs");
        for name in super::SCHEMA_NAMES {
            let path = docs.join(format!("{name}.schema.json"));
            let text = std::fs::read_to_string(&path).unwrap_or_else(|_| panic!("Generate {} with game schema", path.display()));
            let saved: serde_json::Value = serde_json::from_str(&text).unwrap();
            assert_eq!(saved, super::contract_schema(name).unwrap(), "Stale {name} schema; regenerate with game schema");
        }
    }
}
