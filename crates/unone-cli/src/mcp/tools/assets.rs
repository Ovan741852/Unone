//! Declared assets and the bundles that publish them.
use std::path::Path;

use serde_json::{Value, json};
use unone_engine::{
    AssetSpec, BundleManager, Diagnostic, EngineResult, asset_usages, describe_asset,
    init_asset_manifest, inspect_assets, inspect_assets_strict, pack_project, read_asset,
};

use super::{Hints, ToolHandler, ToolSpec, object_schema};
use crate::mcp::arguments::{
    ToolReply, optional_bool, optional_string, optional_string_array, required_string, tool_result,
};

pub(super) static INSPECT: ToolSpec = ToolSpec {
    name: "unone_asset_inspect",
    title: "Inspect asset references",
    description: "Compare main-scene asset references with the game-owned asset manifest, source files, and declared bundle ids. Static inspection does not discover assets selected dynamically by Luau. Set strict=true for a failing handoff/release gate; use unone_asset_describe for one asset's authoring, active, and publication workflow.",
    input_schema: || {
        object_schema(json!({
            "properties": {
                "strict": {"type": "boolean", "default": false, "description": "Turn unresolved static references and missing files into ok=false."}
            }
        }))
    },
    hints: Hints::READ_ONLY,
    handler: ToolHandler::Project(inspect),
};

pub(super) static DESCRIBE: ToolSpec = ToolSpec {
    name: "unone_asset_describe",
    title: "Describe one asset workflow",
    description: "Read one asset's authoring files, legacy static main-scene references, project-wide usages evidence, native-local publication freshness and next actions. usages distinguishes syntactic references, literal/template candidates and unresolved dynamic sites; it never proves runtime completeness or safe deletion. Read-only; no scripts executed.",
    input_schema: || {
        object_schema(json!({
            "properties": {
                "id": {"type": "string", "description": "Declared asset id, for example asset://characters/hero."}
            },
            "required": ["id"]
        }))
    },
    hints: Hints::READ_ONLY,
    handler: ToolHandler::Project(describe),
};

pub(super) static USAGES: ToolSpec = ToolSpec {
    name: "unone_asset_usages",
    title: "Find asset usages across project sources",
    description: "Read-only bounded Luau/Lua and JSON source index with files, line/column or JSON pointer, source hashes, syntactic asset fields, literal/template candidates, same-file aliases and project-wide unresolved dynamic sites. Optional id accepts a declared asset id or primary source path; omit for the complete index. Generated/dependency/test directories are excluded and the scan scope/issues are explicit. No script execution, no reachability proof, no safe-delete inference.",
    input_schema: || {
        object_schema(
            json!({"properties":{"id":{"type":"string","minLength":1,"description":"Declared asset id or primary source path. Omit for all assets."}}}),
        )
    },
    hints: Hints::READ_ONLY,
    handler: ToolHandler::Project(usages),
};

pub(super) static READ: ToolSpec = ToolSpec {
    name: "unone_asset_read",
    title: "Read a declared asset",
    description: "Resolve one declared asset id from the project's active bundle generation and report its verified size and sha256. The engine verifies bundle and archive entry integrity only; decoding, texture upload, download policy and cache quota stay in each host. Provide output to also write the verified bytes to a file.",
    input_schema: || {
        object_schema(json!({
            "properties": {
                "file": {"type": "string", "description": "Read one declared companion file (from the asset's files list) instead of the asset source."},
                "id": {"type": "string", "description": "Declared asset id, for example asset://characters/hero."},
                "output": {"type": "string", "description": "Optional path that receives the verified asset bytes."}
            },
            "required": ["id"]
        }))
    },
    hints: Hints::WRITES,
    handler: ToolHandler::Project(read),
};

pub(super) static INIT: ToolSpec = ToolSpec {
    name: "unone_asset_init",
    title: "Initialize asset manifest",
    description: "Create an empty version-1 asset manifest or add one explicit asset declaration. This writes only inside the current game project; it never creates or guesses source files.",
    input_schema: || {
        object_schema(json!({
            "properties": {
                "output": {"type": "string", "description": "Optional manifest path relative to the project root."},
                "files": {"type": "array", "items": {"type": "string"}, "description": "Companion project-relative sources this asset cannot be used without, such as a Spine atlas and its texture pages."},
                "id": {"type": "string", "description": "Stable asset id; provide with source to append a declaration."},
                "source": {"type": "string", "description": "Project-relative source path; provide with id."},
                "kind": {"type": "string", "enum": unone_engine::SUPPORTED_ASSET_KINDS, "default": "texture2d"},
                "bundle": {"type": "string", "default": "content"}
            }
        }))
    },
    hints: Hints::WRITES,
    handler: ToolHandler::Project(init),
};

pub(super) static BUNDLE_PACK: ToolSpec = ToolSpec {
    name: "unone_bundle_pack",
    title: "Pack project bundles",
    description: "Generate the minimal project/script/scene bundle manifest, update project.unone.json, and return content hashes and the manifest version.",
    input_schema: || {
        object_schema(json!({
            "properties": {
                "output": {"type": "string", "description": "Optional manifest path relative to the project root."}
            }
        }))
    },
    hints: Hints::WRITES,
    handler: ToolHandler::Project(bundle_pack),
};

pub(super) static BUNDLE_INSPECT: ToolSpec = ToolSpec {
    name: "unone_bundle_inspect",
    title: "Inspect bundle state",
    description: "Read manifest, source/cache verification, available content, active generation, and active bundle hashes.",
    input_schema: || object_schema(json!({})),
    hints: Hints::READ_ONLY,
    handler: ToolHandler::Project(bundle_inspect),
};

pub(super) static BUNDLE_INSTALL: ToolSpec = ToolSpec {
    name: "unone_bundle_install",
    title: "Install and activate bundle",
    description: "Verify either one requested bundle id or all manifest bundles and their dependencies, then activate one new generation. Use id alone or with all=false, or use all=true without id; omit both and id with all=true are semantic errors. A failed verify leaves the previous active generation intact.",
    input_schema: || {
        object_schema(json!({
            "oneOf": [
                {
                    "required": ["id"],
                    "properties": {"all": {"const": false}}
                },
                {
                    "required": ["all"],
                    "properties": {"all": {"const": true}},
                    "not": {"required": ["id"]}
                }
            ],
            "properties": {
                "id": {"type": "string", "description": "Bundle id from the project manifest; choose this or all=true."},
                "all": {"type": "boolean", "description": "Set true to select every bundle; omit it or set false when selecting id."}
            },
            "additionalProperties": false
        }))
    },
    hints: Hints::WRITES,
    handler: ToolHandler::Project(bundle_install),
};

fn inspect(project: &Path, arguments: &Value) -> ToolReply {
    let strict = optional_bool(arguments, "strict", false)?;
    Ok(tool_result(if strict {
        inspect_assets_strict(project)
    } else {
        inspect_assets(project)
    }))
}

fn describe(project: &Path, arguments: &Value) -> ToolReply {
    let id = required_string(arguments, "id")?;
    Ok(tool_result(describe_asset(project, &id)))
}

fn usages(project: &Path, arguments: &Value) -> ToolReply {
    let id = optional_string(arguments, "id")?;
    Ok(tool_result(asset_usages(project, id.as_deref())))
}

fn read(project: &Path, arguments: &Value) -> ToolReply {
    let id = required_string(arguments, "id")?;
    let output = optional_string(arguments, "output")?;
    let file = optional_string(arguments, "file")?;
    Ok(tool_result(read_asset(
        project,
        &id,
        file.as_deref(),
        output.as_deref().map(Path::new),
    )))
}

fn init(project: &Path, arguments: &Value) -> ToolReply {
    let output = optional_string(arguments, "output")?;
    let id = optional_string(arguments, "id")?;
    let source = optional_string(arguments, "source")?;
    let kind = optional_string(arguments, "kind")?.unwrap_or_else(|| "texture2d".to_string());
    let bundle = optional_string(arguments, "bundle")?.unwrap_or_else(|| "content".to_string());
    let files = optional_string_array(arguments, "files")?;
    let new_asset = match (id, source) {
        (None, None) => None,
        (Some(id), Some(source)) => Some(AssetSpec {
            id,
            source,
            kind,
            bundle,
            files,
            encoding: None,
            import: None,
        }),
        _ => {
            return Err(Box::new(Diagnostic::error(
                "ASSET_INIT_ARGUMENT_INVALID",
                "asset init requires id and source together",
                "Adding an asset declaration requires both id and source; without either, asset init only creates an empty manifest.",
            )));
        }
    };
    Ok(tool_result(init_asset_manifest(
        project,
        output.as_deref().map(Path::new),
        new_asset,
    )))
}

fn bundle_pack(project: &Path, arguments: &Value) -> ToolReply {
    let output = optional_string(arguments, "output")?;
    Ok(tool_result(pack_project(
        project,
        output.as_deref().map(Path::new),
    )))
}

fn bundle_inspect(project: &Path, _arguments: &Value) -> ToolReply {
    Ok(match BundleManager::from_project(project) {
        Ok(manager) => tool_result(manager.inspect()),
        Err(diagnostic) => tool_result(EngineResult::<Value>::failure(*diagnostic)),
    })
}

fn bundle_install(project: &Path, arguments: &Value) -> ToolReply {
    let (id, all) = bundle_install_arguments(arguments)?;
    Ok(match BundleManager::from_project(project) {
        Ok(manager) => tool_result(manager.install_selected(id.as_deref(), all)),
        Err(diagnostic) => tool_result(EngineResult::<Value>::failure(*diagnostic)),
    })
}

pub(in crate::mcp) fn bundle_install_arguments(
    arguments: &Value,
) -> Result<(Option<String>, bool), Box<Diagnostic>> {
    let id = optional_string(arguments, "id")?;
    let all = optional_bool(arguments, "all", false)?;
    Ok((id, all))
}
