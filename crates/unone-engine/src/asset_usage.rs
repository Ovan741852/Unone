//! Read-only, bounded source evidence. Never executes scripts or proves dead assets.
use crate::{
    asset::load_declared_manifest,
    bundle::digest_bytes,
    diagnostics::{Diagnostic, EngineResult},
    project::{ProjectConfig, ProjectPaths, resolve_project_path},
};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    path::Path,
};

mod files;
mod lexer;
mod luau;

use files::{read_source, source_paths};
#[cfg(test)]
use lexer::{decode_string, tokens};
use luau::scan_luau;

const MAX_FILES: usize = 512;
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_TOTAL_BYTES: usize = 16 * 1024 * 1024;
const MAX_REFERENCES: usize = 20_000;
const EXCLUDED: &[&str] = &[
    ".git",
    ".agents",
    "dist",
    "target",
    "node_modules",
    "tests",
    "test",
    "bundles",
    "assets",
];

#[derive(Debug, Clone, Serialize)]
pub struct AssetUsageIndex {
    pub version: u32,
    pub project_root: String,
    pub assets: BTreeMap<String, String>,
    pub source_files: Vec<AssetUsageFile>,
    pub references: Vec<AssetUsageReference>,
    pub unresolved: Vec<AssetUsageReference>,
    pub scope: AssetUsageScope,
}
#[derive(Debug, Clone, Serialize)]
pub struct AssetUsageFile {
    pub path: String,
    pub role: String,
    pub sha256: String,
}
#[derive(Debug, Clone, Serialize)]
pub struct AssetUsageReference {
    pub asset_ids: Vec<String>,
    pub path: String,
    pub line: usize,
    pub column: usize,
    pub kind: String,
    pub evidence: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub json_pointer: Option<String>,
}
#[derive(Debug, Clone, Serialize)]
pub struct AssetUsageScope {
    pub scan_complete: bool,
    pub runtime_complete: bool,
    pub excluded_directories: Vec<String>,
    pub issues: Vec<String>,
    pub limitations: Vec<String>,
}

impl AssetUsageIndex {
    /// Same-file aliases are included: changing a texture affects all IDs backed by it.
    pub fn select(mut self, query: &str) -> EngineResult<Self> {
        let sources: BTreeSet<_> = self
            .assets
            .iter()
            .filter(|(id, source)| id.as_str() == query || source.as_str() == query)
            .map(|(_, source)| source.clone())
            .collect();
        if sources.is_empty() {
            return EngineResult::failure(Diagnostic::error(
                "ASSET_USAGE_NOT_DECLARED",
                "Unknown asset id or source",
                format!("'{query}' is not a declared asset id or primary source path."),
            ));
        }
        self.assets.retain(|_, source| sources.contains(source));
        for reference in &mut self.references {
            reference
                .asset_ids
                .retain(|id| self.assets.contains_key(id));
        }
        self.references
            .retain(|reference| !reference.asset_ids.is_empty());
        EngineResult::success(self)
    }
}

pub fn asset_usages(root: impl AsRef<Path>, query: Option<&str>) -> EngineResult<AssetUsageIndex> {
    let (config, paths) = match ProjectPaths::discover(root) {
        Ok(value) => value,
        Err(error) => return EngineResult::failure(*error),
    };
    let manifest = match load_declared_manifest(&paths) {
        Ok(value) => value,
        Err(error) => return EngineResult::failure(*error),
    };
    let root = match fs::canonicalize(&paths.root) {
        Ok(value) => value,
        Err(error) => {
            return EngineResult::failure(Diagnostic::error(
                "PROJECT_ROOT_INVALID",
                "Cannot resolve project",
                error.to_string(),
            ));
        }
    };
    let assets = manifest.assets.into_iter().map(|asset| (asset.id, asset.source)).collect();
    let mut index = empty_index(&root, assets);
    let mut total: usize = 0;
    for path in source_paths(&root, &config, &mut index.scope) {
        if index.source_files.len() >= MAX_FILES {
            issue(&mut index.scope, "File limit reached".into());
            break;
        }
        let Some(text) = read_source(&root, &path, total, &mut index.scope) else {
            continue;
        };
        total += text.len();
        index.source_files.push(AssetUsageFile {
            role: if path == config.entry_script {
                "entry"
            } else {
                "authoring_candidate"
            }
            .into(),
            path: path.clone(),
            sha256: digest_bytes(text.as_bytes()),
        });
        if path.ends_with(".json") {
            match serde_json::from_str::<serde_json::Value>(&text) {
                Ok(value) => scan_json(&value, "", &path, &mut index),
                Err(error) => issue(&mut index.scope, format!("{path}: {error}")),
            }
        } else {
            scan_luau(&text, &path, &mut index);
        }
    }
    if let Some(query) = query {
        index.select(query)
    } else {
        EngineResult::success(index)
    }
}

/// An index of the declared assets with no evidence yet, saying what the scan
/// covers.
fn empty_index(root: &Path, assets: BTreeMap<String, String>) -> AssetUsageIndex {
    AssetUsageIndex {
        version: 1, project_root: root.display().to_string(),
        assets,
        source_files: Vec::new(), references: Vec::new(), unresolved: Vec::new(),
        scope: AssetUsageScope {
            scan_complete: true, runtime_complete: false,
            excluded_directories: EXCLUDED.iter().map(|value| value.to_string()).collect(), issues: Vec::new(),
            limitations: vec![
                "Scans project Luau/Lua, scene.json/*.scene.json and ui.json/*.ui.json sources, excluding hidden/generated/dependency/test/asset directories; configured entry, job and main scene files are always inspected.".into(),
                "asset_field is syntactic source evidence, not proof a page executes. literal/template_prefix/source_path/template_call are candidates; comments are excluded. Template calls are one-hop lexical named-helper dependencies, not resolved bindings or a reachability proof.".into(),
                "Dynamic expressions, interpolation, aliases and external sources cannot be exhaustively resolved. unresolved sites are project-wide, not evidence that a particular asset is used.".into(),
                "Entry and authoring sources are reported separately; bundled copies may repeat evidence. Only currently published runtime nodes can confirm live use; unvisited pages and virtualized items are not live evidence.".into(),
                "Zero references NEVER proves safe deletion. Exported source hashes describe that export, not subsequent local edits. Limits: 512 files, 2 MiB/file, 16 MiB total, 20000 evidence sites.".into(),
            ],
        },
    }
}

fn issue(scope: &mut AssetUsageScope, message: String) {
    scope.scan_complete = false;
    if scope.issues.len() < 100 {
        scope.issues.push(message);
    }
}
fn add(index: &mut AssetUsageIndex, reference: AssetUsageReference) {
    if index.references.len() + index.unresolved.len() >= MAX_REFERENCES {
        issue(&mut index.scope, "Evidence limit reached".into());
        return;
    }
    if reference.asset_ids.is_empty() {
        index.unresolved.push(reference);
    } else {
        index.references.push(reference);
    }
}
fn scan_json(value: &serde_json::Value, pointer: &str, path: &str, index: &mut AssetUsageIndex) {
    match value {
        serde_json::Value::Object(object) => {
            for (key, value) in object {
                let next = format!("{pointer}/{}", key.replace('~', "~0").replace('/', "~1"));
                if key == "asset"
                    && let Some(id) = value.as_str()
                    && index.assets.contains_key(id)
                {
                    add(
                        index,
                        AssetUsageReference {
                            asset_ids: vec![id.into()],
                            path: path.into(),
                            line: 0,
                            column: 0,
                            kind: "asset_field".into(),
                            evidence: format!(
                                "{}: {id}",
                                object
                                    .get("id")
                                    .and_then(|value| value.as_str())
                                    .unwrap_or("asset")
                            ),
                            via: None,
                            json_pointer: Some(next.clone()),
                        },
                    );
                }
                scan_json(value, &next, path, index);
            }
        }
        serde_json::Value::Array(values) => {
            for (i, value) in values.iter().enumerate() {
                scan_json(value, &format!("{pointer}/{i}"), path, index);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn source_evidence_is_bounded_readonly_and_never_claims_runtime_completeness() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("ui")).unwrap();
        fs::create_dir(dir.path().join("dist")).unwrap();
        fs::write(dir.path().join("project.unone.json"), r#"{"name":"fixture","entry_script":"main.luau","asset_manifest":"assets.json","main_scene":"scene.json"}"#).unwrap();
        fs::write(dir.path().join("assets.json"), r#"{"version":1,"assets":[{"id":"texture://ui_button-v3","source":"button.png","kind":"texture2d","bundle":"content"},{"id":"texture://alias","source":"button.png","kind":"texture2d","bundle":"content"},{"id":"texture://ui_button-v3-tl","source":"tl.png","kind":"texture2d","bundle":"content"}]}"#).unwrap();
        let script = "-- 'texture://alias'\n--[=[ asset='texture://alias' ]=]\nlocal n={asset=\"texture://ui_button-v3\"}\nlocal other=[=[texture://alias]=]\nlocal a={asset=choose()}\nlocal b='button-v3'\nlocal c=\"texture://\\097lias\"\nlocal d=`texture://{name}`";
        fs::write(dir.path().join("main.luau"), script).unwrap();
        fs::write(dir.path().join("ui/other.luau"), "img('node', 'button-v3', 0)\nlocal function button(id)\nif id then\nreturn {asset='texture://ui_button-v3'}\nend\nend\nbutton('choice_start')").unwrap();
        fs::write(dir.path().join("dist/old.luau"), "'texture://alias'").unwrap();
        fs::write(
            dir.path().join("scene.json"),
            r#"{"entities":[{"id":"sprite","sprite":{"asset":"texture://alias"}}]}"#,
        )
        .unwrap();
        let report = asset_usages(dir.path(), Some("button.png")).value.unwrap();
        assert!(report.scope.scan_complete, "{:?}", report.scope.issues);
        assert!(!report.scope.runtime_complete);
        assert_eq!(report.assets.len(), 2);
        assert!(
            report
                .references
                .iter()
                .any(|r| r.path == "ui/other.luau" && r.line == 1 && r.kind == "template_prefix")
        );
        assert!(report.references.iter().any(|r| r.path == "ui/other.luau"
            && r.line == 7
            && r.kind == "template_call"
            && r.via.as_deref() == Some("button")));
        assert!(
            report
                .references
                .iter()
                .any(|r| r.json_pointer.as_deref() == Some("/entities/0/sprite/asset"))
        );
        assert!(
            !report
                .references
                .iter()
                .any(|r| r.line == 1 && r.path == "main.luau")
        );
        assert!(report.unresolved.iter().any(|r| r.line == 5));
        assert!(report.unresolved.iter().any(|r| r.line == 8));
        assert!(
            !report
                .source_files
                .iter()
                .any(|r| r.path.starts_with("dist/"))
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("main.luau")).unwrap(),
            script
        );
        assert!(!asset_usages(dir.path(), Some("missing")).ok);
        fs::write(dir.path().join("ui/broken.luau"), "--[=[unclosed").unwrap();
        assert!(
            !asset_usages(dir.path(), None)
                .value
                .unwrap()
                .scope
                .scan_complete
        );
    }
    #[test]
    fn lexer_handles_comments_strings_and_escape_boundaries() {
        let values =
            tokens("--\"ignored\"\n[==[a\nb]==] '\\x61\\u{62}\\099' --[[ignored]]\n '中文'")
                .unwrap();
        assert_eq!(
            values
                .iter()
                .map(|token| token.value.as_str())
                .collect::<Vec<_>>(),
            vec!["a\nb", "abc", "中文"]
        );
        assert!(tokens("'unclosed").is_err());
        assert!(tokens("`unclosed").is_err());
        assert_eq!(decode_string("\\xE4\\184\\173").unwrap(), "中");
        assert_eq!(decode_string("\\z \n label").unwrap(), "label");
        assert_eq!(tokens("[[\n\nvalue]]").unwrap()[0].value, "\nvalue");
    }
}
