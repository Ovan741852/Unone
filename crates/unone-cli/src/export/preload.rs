//! The player page names every file startup needs, so the browser asks for them at once.
//! Without this it learns of each module only from the one that imports it: a round trip per
//! level of the graph, and the engine binary waited for the whole of it.
use anyhow::{Context, Result};

use super::replace_required;
use crate::hosts::{PresentationSettings, RendererMode, RuntimeBackend};

const PLAYER: &str = "web/player/main.js";
const ADAPTER: &str = "web/renderer/three.js";
/// Every renderer, a project's own too, imports it by a URL the player builds, so the module graph does not show it.
const THREE: &str = "web/vendor/three/three.player.min.js";
/// A production export's compiled scripts, fetched before Core starts.
const SCRIPTS: [&str; 2] = ["content/script.luaubc", "content/script-modules.luaubc"];
/// The simulation's Worker, where the game runs in one.
const WORKER: &str = "web/shared/runtime-worker.js";
const PLAYER_TAG: &str = "<script type=\"module\" src=\"web/player/main.js\">";

/// Tells whatever serves the page that the game loads its own pictures: nobody has to fetch them all ahead.
const ON_DEMAND: &str = "<meta name=\"asset-loading\" content=\"on-demand\">";
/// `load_all_first`: the game needs every file before it starts. The startup screen reads it too.
const EVERYTHING: &str = "<meta name=\"asset-loading\" content=\"everything\">";

/// The page that asks for the first packs at once, and the files those packs bring.
fn early_packs(index: String, packs: Option<&serde_json::Value>) -> Result<(String, std::collections::HashSet<String>)> {
    let mut packed = std::collections::HashSet::new();
    let Some(index_data) = packs else { return Ok((index, packed)) };
    let start = index_data["packs"].as_array().unwrap().iter().find(|p| p["path"] == "packs/start.bin");
    let early = if let Some(start) = start {
        for entry in start["files"].as_array().unwrap() {
            packed.insert(format!("content/{}", href(entry[0].as_str().unwrap())));
        }
        "'content/packs.json','content/packs/start.bin',"
    } else {
        "'content/packs.json',"
    };
    Ok((replace_required(index, "/*UNONE_PACKS*/", early)?, packed))
}

/// The modules the player imports before the first picture.
fn modules(files: &[(String, Vec<u8>)], presentation: &PresentationSettings) -> Result<Vec<String>> {
    let ships = |path: &str| files.iter().any(|(name, _)| name == path);
    let mut modules = crate::web_dependencies::static_graph(files, PLAYER)?;
    // The player asks for the adapter once it has something to draw on (renderer/open-surface.js).
    if presentation.renderer_mode == RendererMode::Official && ships(ADAPTER) {
        for path in std::iter::once(ADAPTER.to_owned()).chain(crate::web_dependencies::static_graph(files, ADAPTER)?) {
            if !modules.contains(&path) {
                modules.push(path);
            }
        }
    }
    if ships(THREE) {
        modules.push(THREE.to_owned());
    }
    // A project's own renderer: the player imports its entry once it has read the presentation.
    if presentation.renderer_mode == RendererMode::Custom {
        let own = presentation.renderer_files.iter().map(|path| format!("content/{path}"));
        modules.extend(own.filter(|path| (path.ends_with(".mjs") || path.ends_with(".js")) && ships(path)));
    }
    Ok(modules)
}

pub(super) fn add_startup_preloads(
    index: String,
    files: &[(String, Vec<u8>)],
    presentation: &PresentationSettings,
    runtime: (&str, &str),
    packs: Option<&serde_json::Value>,
) -> Result<String> {
    let (index, packed) = early_packs(index, packs)?;
    let ships = |path: &str| files.iter().any(|(name, _)| name == path);
    let mut links = if presentation.load_all_first { EVERYTHING } else { ON_DEMAND }.to_owned();
    // The page compiles the engine, and hands it to the Worker where the game runs in one.
    links += &format!("<link rel=\"preload\" as=\"fetch\" crossorigin href=\"runtime/{}\">", runtime.1);
    // A page in a sandboxed frame reads these scripts itself and hands them over (web/shared/open-worker.mjs).
    if presentation.runtime_backend == RuntimeBackend::Main {
        links += &format!("<link rel=\"preload\" as=\"script\" href=\"runtime/{}\">", runtime.0);
    } else {
        for path in [&format!("runtime/{}", runtime.0), WORKER] {
            links += &format!("<link rel=\"preload\" as=\"fetch\" crossorigin href=\"{path}\">");
        }
    }
    for path in SCRIPTS.into_iter().filter(|path| ships(path) && !packed.contains(*path)) {
        links += &format!("<link rel=\"preload\" as=\"fetch\" crossorigin href=\"{path}\">");
    }
    for path in start_data(files)?.into_iter().filter(|path| !packed.contains(path)) {
        links += &format!("<link rel=\"preload\" as=\"fetch\" crossorigin href=\"{path}\">");
    }
    for path in modules(files, presentation)? {
        links += &format!("<link rel=\"modulepreload\" href=\"{path}\">");
    }
    for path in start_images(files, presentation.image_start.as_deref().unwrap_or_default())? {
        if packed.contains(&path) {
            continue;
        }
        // The player fetches a KTX2 file as data; a preload of another kind would be downloaded twice.
        let kind = if path.to_ascii_lowercase().ends_with(".ktx2") { "fetch\" crossorigin" } else { "image\"" };
        links += &format!("<link rel=\"preload\" as=\"{kind} href=\"{path}\">");
    }
    replace_required(index, PLAYER_TAG, &format!("{links}{PLAYER_TAG}"))
}

/// The data files and fonts that `Game.start` and the first text wait for: the player would ask for them only after it
/// has read the project, one round trip later, and a host that prepares the page behind a cover would not have them.
fn start_data(files: &[(String, Vec<u8>)]) -> Result<Vec<String>> {
    let read = |path: &str| -> Result<serde_json::Value> {
        let found = files.iter().find(|(name, _)| name == path);
        Ok(found.map(|(_, bytes)| serde_json::from_slice(bytes)).transpose()?.unwrap_or_default())
    };
    let (project, presentation) = (read("content/project.json")?, read("content/presentation.json")?);
    let listed = project["data_assets"].as_array().into_iter().chain(presentation["ui"]["fonts"].as_array()).flatten();
    let mut paths: Vec<String> = vec![];
    for source in listed.filter(|entry| entry["on_demand"] != true).filter_map(|entry| entry["source"].as_str()) {
        let path = format!("content/{}", href(source));
        if files.iter().any(|(name, _)| name.strip_prefix("content/") == Some(source)) && !paths.contains(&path) {
            paths.push(path);
        }
    }
    Ok(paths)
}

/// A path inside the export as an attribute of its page.
fn href(source: &str) -> String {
    let escaped = source.replace('%', "%25").replace(' ', "%20").replace('#', "%23").replace('?', "%3F");
    escaped.replace('&', "&amp;").replace('"', "&quot;")
}

/// Where the pictures of `image_start` are in the export, in the order given.
fn start_images(files: &[(String, Vec<u8>)], ids: &[String]) -> Result<Vec<String>> {
    if ids.is_empty() {
        return Ok(vec![]);
    }
    let (_, bytes) = files.iter().find(|(name, _)| name == "content/assets.json").context("IMAGE_START_NO_ASSETS")?;
    let manifest: serde_json::Value = serde_json::from_slice(bytes)?;
    let assets = manifest["assets"].as_array().context("IMAGE_START_NO_ASSETS")?;
    let place = |id: &String| {
        let asset = assets.iter().find(|asset| asset["id"] == id.as_str() && asset["kind"] == "texture2d");
        let source = asset.and_then(|asset| asset["source"].as_str());
        let source = source.with_context(|| format!("IMAGE_START_UNKNOWN: {id} is no picture of assets.json"))?;
        Ok(format!("content/{}", href(source)))
    };
    ids.iter().map(place).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files() -> Vec<(String, Vec<u8>)> {
        [
            (PLAYER, "import './a.mjs';const later=()=>import('./lazy.mjs');"),
            ("web/player/a.mjs", "export * from '../shared/b.mjs?build=1';import './main.js';"),
            ("web/player/lazy.mjs", ""),
            ("web/shared/b.mjs", "new Worker(new URL('./worker.js',import.meta.url));"),
            ("web/shared/worker.js", ""),
            (THREE, ""),
            ("content/own.mjs", ""),
            ("content/own.css", ""),
            (SCRIPTS[0], ""),
            ("content/assets.json", "{\"assets\":[{\"id\":\"a\",\"kind\":\"texture2d\",\"source\":\"art/a b.webp\"},{\"id\":\"s\",\"kind\":\"audio\",\"source\":\"s.mp3\"}]}"),
        ]
        .map(|(path, text)| (path.to_owned(), text.as_bytes().to_vec()))
        .to_vec()
    }

    fn hrefs(presentation: &str) -> Vec<String> {
        let settings = serde_json::from_str(presentation).unwrap();
        let page = add_startup_preloads(PLAYER_TAG.into(), &files(), &settings, ("p.js", "p.wasm"), None).unwrap();
        assert!(page.starts_with(ON_DEMAND) && page.ends_with(PLAYER_TAG));
        page.split("href=\"").skip(1).map(|rest| rest.split('"').next().unwrap().to_owned()).collect()
    }

    #[test]
    fn the_page_preloads_what_startup_imports_and_nothing_it_may_never_load() {
        let modules = ["web/player/a.mjs", "web/shared/b.mjs?build=1", THREE];
        assert_eq!(hrefs("{}"), [vec!["runtime/p.wasm", "runtime/p.js", SCRIPTS[0]], modules.to_vec()].concat());
        for backend in ["{\"runtime_backend\":\"worker\"}", "{\"runtime_backend\":\"auto\"}"] {
            assert_eq!(hrefs(backend), [vec!["runtime/p.wasm", "runtime/p.js", WORKER, SCRIPTS[0]], modules.to_vec()].concat());
        }
        let custom = "{\"renderer_mode\":\"custom\",\"renderer_module\":\"own.mjs\",\"renderer_files\":[\"own.mjs\",\"own.css\"]}";
        assert_eq!(hrefs(custom)[3..], ["web/player/a.mjs", "web/shared/b.mjs?build=1", THREE, "content/own.mjs"]);
    }

    #[test]
    fn the_page_asks_for_the_data_and_fonts_the_start_waits_for() {
        let mut blocks = files();
        for (path, text) in [
            (
                "content/project.json",
                r#"{"data_assets":[{"id":"d","source":"data/a b.bin"},{"id":"later","source":"l.bin","on_demand":true},{"id":"twice","source":"data/a b.bin"}]}"#,
            ),
            (
                "content/presentation.json",
                r#"{"ui":{"fonts":[{"source":"fonts/ui.ttf"},{"source":"fonts/big.ttf","on_demand":true},{"source":"fonts/not-shipped.ttf"}]}}"#,
            ),
            ("content/data/a b.bin", ""),
            ("content/l.bin", ""),
            ("content/fonts/ui.ttf", ""),
            ("content/fonts/big.ttf", ""),
        ] {
            blocks.push((path.to_owned(), text.as_bytes().to_vec()));
        }
        assert_eq!(start_data(&blocks).unwrap(), ["content/data/a%20b.bin", "content/fonts/ui.ttf"]);
        let page =
            add_startup_preloads(PLAYER_TAG.into(), &blocks, &serde_json::from_str("{}").unwrap(), ("p.js", "p.wasm"), None).unwrap();
        assert!(page.contains(r#"<link rel="preload" as="fetch" crossorigin href="content/data/a%20b.bin">"#), "{page}");
    }

    #[test]
    fn the_page_says_how_the_game_loads() {
        let page = |presentation: &str| {
            let settings = serde_json::from_str(presentation).unwrap();
            add_startup_preloads(PLAYER_TAG.into(), &files(), &settings, ("p.js", "p.wasm"), None).unwrap()
        };
        assert!(page("{}").starts_with(ON_DEMAND));
        assert!(page("{\"load_all_first\":true}").starts_with(EVERYTHING));
    }

    #[test]
    fn the_page_asks_for_the_pictures_of_the_first_screens_and_refuses_unknown_ones() {
        assert_eq!(hrefs("{\"image_start\":[\"a\"]}").last().unwrap(), "content/art/a%20b.webp");
        let mut blocks = files();
        blocks.iter_mut().filter(|(name, _)| name == "content/assets.json").for_each(|(_, bytes)| {
            *bytes = br#"{"assets":[{"id":"a","kind":"texture2d","source":"fx.ktx2"}]}"#.to_vec();
        });
        let presentation = serde_json::from_str(r#"{"image_start":["a"]}"#).unwrap();
        let page = add_startup_preloads(PLAYER_TAG.into(), &blocks, &presentation, ("r.js", "r.wasm"), None).unwrap();
        assert!(page.contains("<link rel=\"preload\" as=\"fetch\" crossorigin href=\"content/fx.ktx2\">"), "{page}");
        for id in ["gone", "s"] {
            assert!(start_images(&files(), &[id.to_owned()]).unwrap_err().to_string().contains("IMAGE_START_UNKNOWN"));
        }
    }
}
