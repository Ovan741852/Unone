//! The command tries the unsealed page. Only the exporter writes the generation the player gets.
use super::{GameContent, WebExport};
use crate::hosts::PresentationSettings;
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const VERSION: u64 = 2;
const RECORD: &str = "player.first-pictures.json";
const SCRIPT: &str = "scripts/first-pictures.mjs";

fn read(path: &Path) -> Result<Value> {
    ensure!(path.symlink_metadata()?.is_file() && path.metadata()?.len() <= 16 << 20, "invalid first pictures record");
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}

pub(super) fn choose(
    tools: &Path,
    export: &mut WebExport,
    game: &GameContent,
    presentation: &PresentationSettings,
    index: &mut String,
) -> Option<Value> {
    if presentation.image_start_auto == Some(false)
        || presentation.load_all_first
        || (presentation.image_start.is_some() && presentation.image_order.is_some())
    {
        return None;
    }
    let pictures: BTreeSet<_> =
        game.assets["assets"].as_array()?.iter().filter(|a| a["kind"] == "texture2d").filter_map(|a| a["id"].as_str()).collect();
    if pictures.is_empty() {
        return None;
    }
    let path = export.project.join(RECORD);
    let previous = read(&path).unwrap_or_default();
    eprintln!("Checking first pictures on three screens (a few seconds, up to 3 minutes with slow-line trials).");
    let mut result = match measure(tools, export, index, presentation, &previous) {
        Ok(value) if value.is_object() => value,
        Ok(_) => json!({"reason":"invalid first pictures result"}),
        Err(error) => json!({"reason": format!("{error:#}")}),
    };
    let record = if let Some(record) = result.as_object_mut()?.remove("record") {
        let save = || -> Result<()> {
            let file = tempfile::NamedTempFile::new_in(export.project)?;
            fs::write(file.path(), format!("{}\n", serde_json::to_string_pretty(&record)?))?;
            file.persist(&path)?;
            Ok(())
        };
        if record != previous
            && let Err(error) = save()
        {
            result["save_error"] = json!(error.to_string());
        }
        record
    } else {
        result["status"] = json!("skipped");
        result["remembered"] = json!(previous["version"] == VERSION && previous["adopted"] == true);
        previous
    };
    let mut counts = [0, 0];
    if record["version"] == VERSION && record["adopted"] == true {
        let list = |name: &str, max| -> Option<Vec<String>> {
            let mut seen = BTreeSet::new();
            let ids: Vec<_> = record[name]
                .as_array()?
                .iter()
                .filter_map(Value::as_str)
                .filter(|id| pictures.contains(id) && seen.insert(*id))
                .map(str::to_owned)
                .collect();
            (!ids.is_empty() && ids.len() <= max).then_some(ids)
        };
        let start = presentation.image_start.is_none().then(|| list("image_start", 512)).flatten();
        let order = presentation.image_order.is_none().then(|| list("image_order", 16384)).flatten();
        counts = [start.as_ref().map_or(0, Vec::len), order.as_ref().map_or(0, Vec::len)];
        if counts != [0, 0] {
            let apply = || -> Result<()> {
                let slot = export.files.iter().position(|(name, _)| name == "content/presentation.json").context("missing presentation")?;
                let mut candidate: PresentationSettings = serde_json::from_slice(&export.files[slot].1)?;
                candidate.image_start = candidate.image_start.or(start);
                candidate.image_order = candidate.image_order.or(order);
                let page = export.player_index(&candidate, &game.config.name, None)?;
                export.files[slot].1 = serde_json::to_vec(&candidate)?;
                *index = page;
                Ok(())
            };
            if let Err(error) = apply() {
                counts = [0, 0];
                result["reason"] = json!(error.to_string());
            }
        }
    }
    result["image_start"] = json!(counts[0]);
    result["image_order"] = json!(counts[1]);
    for key in ["before", "after", "adopted"] {
        if record["version"] == VERSION && !record[key].is_null() {
            result[key] = record[key].clone();
        }
    }
    if record["version"] == VERSION {
        result["proposed"] = json!({"image_start":record["image_start"].as_array().map_or(0,Vec::len),
            "image_order":record["image_order"].as_array().map_or(0,Vec::len)});
    }
    let status = result["reason"].as_str().or_else(|| result["status"].as_str()).unwrap_or("skipped");
    eprintln!("First pictures: {status}. Using {} early and {} next. \"image_start_auto\": false turns this off.", counts[0], counts[1]);
    Some(result)
}

fn measure(tools: &Path, export: &WebExport, index: &str, presentation: &PresentationSettings, previous: &Value) -> Result<Value> {
    let began = Instant::now();
    let script = tools.join(SCRIPT);
    ensure!(script.is_file(), "SDK has no {SCRIPT}");
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("page");
    let mut sizes = serde_json::Map::new();
    sizes.insert("index.html".to_string(), json!(index.len()));
    for (name, bytes) in &export.files {
        ensure!(Path::new(name).components().all(|c| matches!(c, std::path::Component::Normal(_))), "unsafe preview path");
        let path = root.join(name);
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(path, bytes)?;
        sizes.insert(name.clone(), json!(bytes.len()));
    }
    fs::write(root.join("index.html"), index)?;
    let input = json!({"previous": previous, "sizes": sizes, "start":presentation.image_start.is_none(),
        "order":presentation.image_order.is_none()});
    fs::write(temp.path().join("input.json"), serde_json::to_vec(&input)?)?;
    let result = temp.path().join("result.json");
    let mut child = Command::new("node")
        .arg(script)
        .arg(temp.path())
        .env("TEMP", temp.path())
        .env("TMP", temp.path())
        .env("TMPDIR", temp.path())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("could not start Node.js")?;
    loop {
        if let Some(status) = child.try_wait()? {
            return read(&result).with_context(|| format!("Node.js first pictures tool exited with {status}"));
        }
        if began.elapsed() >= Duration::from_secs(179) {
            let _ = child.kill();
            let _ = child.wait();
            bail!("first pictures exceeded three minutes");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}
