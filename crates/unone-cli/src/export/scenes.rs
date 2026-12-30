//! Compile the declaration before player ingestion. Use the publisher's actual
//! validator, including its plan limits, even when exporting for native.
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, HashMap},
    fs,
    io::Write,
    path::Path,
    process::Command,
};

use super::{content::push_unique_content_file, inside};

const FILE: &str = "player.scenes.json";
const ID: &str = "data://unone/scenes";

#[derive(serde::Deserialize)]
pub(crate) struct Scenes {
    plan: String,
    declaration: Value,
    image_start: Vec<String>,
    image_order: Vec<String>,
    report: Value,
    advice: Value,
    packs: Option<Vec<Pack>>,
}

#[derive(serde::Deserialize)]
struct Pack {
    name: String,
    files: Vec<String>,
    #[serde(default)]
    later: bool,
    bundle: Option<String>,
    #[serde(default)]
    background: bool,
    #[serde(default)]
    fetch: Vec<String>,
}

impl Scenes {
    pub fn presentation(&self, settings: &mut crate::hosts::PresentationSettings) {
        // A plan can require more than 512 pictures.
        settings.image_start = Some(self.image_start.clone());
        settings.image_order = Some(self.image_order.clone());
    }

    pub fn report(self, report: &mut Value) {
        report["scenes"] = self.report;
        report["scene_advice"] = self.advice;
        report["first_pictures"] = json!({"status":"skipped","reason":"player.scenes.json declares the first pictures"});
    }

    pub(super) fn web_defaults(&self, settings: &mut crate::hosts::PresentationSettings) {
        if self.packs.is_some() {
            settings.image_ahead.get_or_insert_with(|| "order".into());
            settings.image_keep_bytes.get_or_insert(32 << 20);
        }
    }

    pub(super) fn pack(&self, files: &mut Vec<(String, Vec<u8>)>) -> Result<Option<Value>> {
        let Some(plan) = &self.packs else { return Ok(None) };
        let sources: HashMap<_, _> = files.iter().filter_map(|(path, bytes)| Some((path.strip_prefix("content/")?, bytes))).collect();
        let project: Value = serde_json::from_slice(sources["project.json"])?;
        let mut output = Vec::new();
        let mut packs = Vec::new();
        for pack in plan {
            let mut paths = Vec::new();
            if pack.name == "start" {
                paths
                    .extend(["script_bytecode", "script_module_bytecode"].map(|key| project[key]["source"].as_str()).into_iter().flatten());
            }
            paths.extend(pack.files.iter().map(String::as_str));
            if paths.len() < 2 && pack.bundle.is_none() {
                continue;
            }
            let path = format!("packs/{}.bin", pack.name);
            let mut entries = Vec::new();
            let mut bytes = Vec::new();
            for source in paths {
                let data = sources.get(source).with_context(|| format!("missing pack source {source}"))?;
                entries.push((source, bytes.len(), data.len()));
                bytes.extend_from_slice(data);
            }
            let mut row = json!({"path":path,"bytes":bytes.len(),"files":entries});
            if let Some(bundle) = &pack.bundle {
                row["bundle"] = json!(bundle);
            }
            if pack.background {
                row["background"] = json!(true);
            }
            if !pack.fetch.is_empty() {
                row["fetch"] = json!(pack.fetch);
            }
            if pack.later {
                row["later"] = json!(true);
            }
            packs.push(row);
            output.push((format!("content/{path}"), bytes));
        }
        if packs.is_empty() {
            return Ok(None);
        }
        let index = json!({"version":1,"packs":packs});
        output.push(("content/packs.json".into(), serde_json::to_vec(&index)?));
        for (path, bytes) in output {
            push_unique_content_file(files, path, bytes)?;
        }
        Ok(Some(index))
    }
}

/// Puts the scene compiler and what it imports into `root`, and nothing of the project's.
fn write_compiler(root: &Path) -> Result<()> {
    fs::create_dir_all(root.join("web/shared"))?;
    fs::create_dir(root.join("scripts"))?;
    fs::write(root.join("package.json"), r#"{"type":"module"}"#)?;
    fs::write(root.join("web/shared/asset-encoding.js"), include_bytes!("../../../../web/shared/asset-encoding.js"))?;
    fs::write(root.join("web/shared/image-dimensions.mjs"), include_bytes!("../../../../web/shared/image-dimensions.mjs"))?;
    fs::write(root.join("scripts/scene-bundles.mjs"), include_bytes!("../../../../scripts/scene-bundles.mjs"))?;
    Ok(())
}

/// Writes the first bytes of every picture into `root/headers`: the size of each content file, and where its bytes are.
fn write_headers(root: &Path, rows: &[Value], files: &[(String, Vec<u8>)]) -> Result<serde_json::Map<String, Value>> {
    let pictures: BTreeSet<_> = rows.iter().filter(|a| a["kind"] == "texture2d").filter_map(|a| a["source"].as_str()).collect();
    let mut headers = fs::File::create(root.join("headers"))?;
    let mut index = serde_json::Map::new();
    let mut offset = 0;
    for (path, bytes) in files {
        let Some(source) = path.strip_prefix("content/") else { continue };
        let length = if pictures.contains(source) { bytes.len().min(64 * 1024) } else { 0 };
        headers.write_all(&bytes[..length])?;
        index.insert(source.into(), json!({"bytes":bytes.len(),"offset":offset,"length":length}));
        offset += length;
    }
    Ok(index)
}

fn run_compiler(root: &Path, input: &Value) -> Result<Scenes> {
    let file = fs::File::create(root.join("input.json"))?;
    serde_json::to_writer(file, input)?;
    let output = Command::new("node")
        .current_dir(root)
        .args([
            "--input-type=module",
            "-e",
            "import {compile} from './scripts/scene-bundles.mjs'; try{compile()}catch(e){console.error(e.message);process.exitCode=1}",
        ])
        .output()
        .context("player.scenes.json needs Node.js on PATH")?;
    ensure!(output.status.success(), "SCENES_INVALID: {}", String::from_utf8_lossy(&output.stderr).trim());
    Ok(serde_json::from_slice(&output.stdout)?)
}

/// Data a scene waits for is fetched on demand; other data the scenes manage is not.
fn mark_on_demand(rows: &mut [Value], decl: &Value) {
    let deferred: BTreeSet<_> = decl["deferred"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    let managed: BTreeSet<_> = decl["data"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    for asset in rows.iter_mut().filter(|a| a["kind"] == "data") {
        let id = asset["id"].as_str().unwrap();
        if deferred.contains(id) {
            if asset["encoding"].is_null() {
                asset["encoding"] = json!({"decoder":"bytes","format":"raw","mime":"application/octet-stream"});
            }
            asset["encoding"]["on_demand"] = json!(true);
        } else if managed.contains(id)
            && let Some(enc) = asset["encoding"].as_object_mut()
        {
            enc.remove("on_demand");
        }
    }
}

pub(super) fn compile(project: &Path, assets: &mut Value, files: &mut Vec<(String, Vec<u8>)>) -> Result<Option<Scenes>> {
    let rows = assets["assets"].as_array().unwrap();
    ensure!(!rows.iter().any(|a| a["id"] == ID), "{ID} is reserved for {FILE}");
    if !project.join(FILE).try_exists()? {
        return Ok(None);
    }
    ensure!(
        !project.join(unone_engine::IMAGE_PLAN_FILE).try_exists()?,
        "Keep player.scenes.json and remove player.image-assets.json. The scenes generate the plan."
    );
    let input: Value = serde_json::from_slice(&fs::read(inside(project, FILE)?)?).context(FILE)?;
    // Never run project JavaScript or reopen assets by a path supplied to Node.
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    write_compiler(root)?;
    let mut index = write_headers(root, rows, files)?;
    if input["packs"] != false {
        let (mut data, _) = super::content::manifest_declarations(assets)?;
        super::content::share_data_sources(&mut data, files)?;
        for (asset, shared) in rows.iter().filter(|a| a["kind"] == "data").zip(data) {
            index[asset["source"].as_str().unwrap()]["shared"] = json!(shared.source);
        }
    }
    let scenes = run_compiler(root, &json!({"input":input,"manifest":assets,"files":index}))?;
    let decl = &scenes.declaration;
    let rows = assets["assets"].as_array_mut().unwrap();
    mark_on_demand(rows, decl);
    rows.push(json!({"id":ID,"source":"scenes.json","kind":"data","bundle":"content","files":[],
        "encoding":{"format":"json","mime":"application/json","decoder":"json"}}));
    push_unique_content_file(files, "content/scenes.json".into(), serde_json::to_vec(decl)?)?;
    push_unique_content_file(files, "content/image-assets.json".into(), scenes.plan.as_bytes().to_vec())?;
    Ok(Some(scenes))
}

pub(super) fn selectors(scenes: &Scenes, payload: &mut Value) -> Result<()> {
    let plan: Value = serde_json::from_str(&scenes.plan)?;
    payload["image_groups"] = json!(plan["groups"].as_object().unwrap().keys().collect::<Vec<_>>());
    payload["image_streams"] = plan["streamable"].clone();
    Ok(())
}
