//! The Luau modules an SDK carries for games (`modules/*.luau`). A project keeps the ones it uses in `unone/` beside its entry
//! script, where plain `require("./unone/name")` finds them in every player, tool and test. The files belong to the SDK:
//! `game project modules` puts them there, and every sync and prepare brings them up to the SDK in use. Beside `sounds` they write
//! a module of the project's own: how long each of its sounds plays.
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use anyhow::{Context, Result, anyhow, ensure};
use serde::Serialize;
use unone_engine::ProjectPaths;

use crate::sound_length;

/// Name and source of every shared module.
pub const MODULES: [(&str, &str); 11] = [
    ("bursts", include_str!("../../../modules/bursts.luau")),
    ("canvas", include_str!("../../../modules/canvas.luau")),
    ("page", include_str!("../../../modules/page.luau")),
    ("pointer", include_str!("../../../modules/pointer.luau")),
    ("pulse", include_str!("../../../modules/pulse.luau")),
    ("scenes", include_str!("../../../modules/scenes.luau")),
    ("sound", include_str!("../../../modules/sound.luau")),
    ("sound-rules", include_str!("../../../modules/sound-rules.luau")),
    ("sounds", include_str!("../../../modules/sounds.luau")),
    ("words", include_str!("../../../modules/words.luau")),
    ("world", include_str!("../../../modules/world.luau")),
];

/// The modules a project has, and what this call wrote.
#[derive(Debug, Clone, Default, Serialize)]
pub struct ModulesReport {
    pub folder: String,
    pub present: Vec<&'static str>,
    pub written: Vec<&'static str>,
    pub available: Vec<&'static str>,
    /// Sounds of the asset manifest whose file is not there or of no known kind.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unmeasured: Vec<String>,
}

fn header(name: &str) -> String {
    format!("-- From the Unone SDK (modules/{name}.luau). `game project prepare` keeps it up to date: do not change it here.\n")
}

/// Brings the modules the project has up to this SDK, and adds the `wanted` ones.
pub fn bring_up_to_date(project: &Path, wanted: &[String]) -> Result<ModulesReport> {
    let sources = BTreeMap::from(MODULES);
    for name in wanted {
        ensure!(sources.contains_key(name.as_str()), "No shared module {name}. There are: {}", MODULES.map(|(n, _)| n).join(", "));
    }
    let (_, paths) = ProjectPaths::discover(project).map_err(|e| anyhow!("{}: {}", e.code, e.explanation))?;
    let folder = paths.entry_script.parent().unwrap_or(project).join("unone");
    let mut report =
        ModulesReport { folder: folder.display().to_string(), available: MODULES.map(|(n, _)| n).into(), ..Default::default() };
    let sounds = wanted.iter().any(|w| w == "sounds") || folder.join("sounds.luau").is_file();
    for (name, source) in sources {
        let path = folder.join(format!("{name}.luau"));
        if !(path.is_file() || wanted.iter().any(|w| w == name) || (sounds && name == "sound-rules")) {
            continue;
        }
        report.present.push(name);
        // The type mode of a script is its first line.
        let (mode, rest) = source.split_once('\n').unwrap_or((source, ""));
        let text = format!("{}\n{}{rest}", mode.trim_end(), header(name)).replace("\r\n", "\n");
        if write(&path, &text)? {
            report.written.push(name);
        }
    }
    if sounds {
        let (text, unmeasured) = sound_lengths(&paths)?;
        report.unmeasured = unmeasured;
        if write(&folder.join("sound-lengths.luau"), &text)? {
            report.written.push("sound-lengths");
        }
    }
    Ok(report)
}

/// Whether the file said something else before. `text` has plain line ends, whoever built this SDK.
fn write(path: &Path, text: &str) -> Result<bool> {
    // A checkout may have changed the line endings; that alone is no reason to write.
    if fs::read_to_string(path).is_ok_and(|now| now.replace("\r\n", "\n") == text) {
        return Ok(false);
    }
    fs::create_dir_all(path.parent().unwrap_or(Path::new(".")))?;
    fs::write(path, text).with_context(|| format!("Writing {}", path.display()))?;
    Ok(true)
}

/// The module `sounds` reads: every sound of the asset manifest and its seconds. And the ids it could not measure.
fn sound_lengths(paths: &ProjectPaths) -> Result<(String, Vec<String>)> {
    let assets = match &paths.asset_manifest {
        Some(path) => {
            serde_json::from_slice::<unone_engine::AssetManifest>(&fs::read(path)?).with_context(|| path.display().to_string())?.assets
        }
        None => Vec::new(),
    };
    let (mut lengths, mut unmeasured) = (BTreeMap::new(), Vec::new());
    for asset in assets.into_iter().filter(|asset| asset.kind == "audio") {
        match fs::read(paths.root.join(&asset.source)).ok().and_then(|bytes| sound_length::seconds(&bytes)) {
            Some(seconds) => _ = lengths.insert(asset.id, seconds),
            None => unmeasured.push(asset.id),
        }
    }
    let mut text = String::from(
        "--!nonstrict\n-- From the Unone SDK: how long every sound of the asset manifest plays, in seconds. `game project prepare` measures them\n\
         -- again: do not change it here.\nreturn {\n",
    );
    for (id, seconds) in lengths {
        text.push_str(&format!("\t[{}] = {:.3},\n", serde_json::to_string(&id)?, seconds));
    }
    text.push_str("}\n");
    Ok((text, unmeasured))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_project_keeps_the_modules_it_asked_for_as_the_sdk_has_them() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("src")).unwrap();
        fs::write(dir.path().join("src/main.luau"), "return {}").unwrap();
        fs::write(dir.path().join("project.unone.json"), r#"{"name":"x","entry_script":"src/main.luau"}"#).unwrap();
        assert!(bring_up_to_date(dir.path(), &[]).unwrap().present.is_empty(), "nobody asked for one");
        assert!(!dir.path().join("src/unone").exists());
        let made = bring_up_to_date(dir.path(), &["pulse".into(), "words".into()]).unwrap();
        assert_eq!(made.written, ["pulse", "words"]);
        let file = dir.path().join("src/unone/words.luau");
        let text = fs::read_to_string(&file).unwrap();
        assert!(text.starts_with("--!nonstrict\n-- From the Unone SDK (modules/words.luau)."), "{}", &text[..80]);

        let other = if text.contains("\r\n") { text.replace("\r\n", "\n") } else { text.replace('\n', "\r\n") };
        fs::write(&file, other).unwrap();
        assert!(bring_up_to_date(dir.path(), &[]).unwrap().written.is_empty(), "line endings are the checkout's matter");
        fs::write(&file, "return {}").unwrap();
        assert_eq!(bring_up_to_date(dir.path(), &[]).unwrap().written, ["words"]);
        assert_eq!(fs::read_to_string(&file).unwrap(), text);
        assert!(bring_up_to_date(dir.path(), &["wordz".into()]).unwrap_err().to_string().contains("There are: bursts"));
    }

    #[test]
    fn sounds_come_with_their_rules_and_with_how_long_each_sound_of_the_project_plays() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("main.luau"), "return {}").unwrap();
        fs::write(dir.path().join("project.unone.json"), r#"{"name":"x","entry_script":"main.luau","asset_manifest":"assets.json"}"#)
            .unwrap();
        fs::write(
            dir.path().join("assets.json"),
            r#"{"assets":[{"id":"audio://tap","source":"tap.wav","kind":"audio"},{"id":"audio://gone","source":"gone.wav","kind":"audio"},
                {"id":"texture://a","source":"a.png","kind":"texture2d"}]}"#,
        )
        .unwrap();
        fs::write(dir.path().join("tap.wav"), crate::sound_length::tests::wav(8000, 2000)).unwrap();
        let made = bring_up_to_date(dir.path(), &["sounds".into()]).unwrap();
        assert_eq!(made.written, ["sound-rules", "sounds", "sound-lengths"]);
        assert_eq!(made.unmeasured, ["audio://gone"]);
        let file = dir.path().join("unone/sound-lengths.luau");
        assert!(fs::read_to_string(&file).unwrap().ends_with("return {\n\t[\"audio://tap\"] = 0.250,\n}\n"));

        assert!(bring_up_to_date(dir.path(), &[]).unwrap().written.is_empty());
        fs::write(dir.path().join("tap.wav"), crate::sound_length::tests::wav(8000, 4000)).unwrap();
        assert_eq!(bring_up_to_date(dir.path(), &[]).unwrap().written, ["sound-lengths"], "another take is another length");
    }
}
