//! The player page names every file startup needs, so the browser asks for them at once.
//! Without this it learns of each module only from the one that imports it: a round trip per
//! level of the graph, and the engine binary waited for the whole of it.
use anyhow::Result;

use super::replace_required;
use crate::hosts::{PresentationSettings, RendererMode, RuntimeBackend};

const PLAYER: &str = "web/player/main.js";
/// Every renderer, a project's own too, imports it by a URL the player builds, so the module graph does not show it.
const THREE: &str = "web/vendor/three/three.player.min.js";
/// A production export's compiled scripts, fetched before Core starts.
const SCRIPTS: [&str; 2] = ["content/script.luaubc", "content/script-modules.luaubc"];
const PLAYER_TAG: &str = "<script type=\"module\" src=\"web/player/main.js\">";

pub(super) fn add_startup_preloads(
    index: String,
    files: &[(String, Vec<u8>)],
    presentation: &PresentationSettings,
    runtime: (&str, &str),
) -> Result<String> {
    let ships = |path: &str| files.iter().any(|(name, _)| name == path);
    let mut links = String::new();
    // A Worker fetches the engine by itself and cannot use what the page preloaded.
    if presentation.runtime_backend == RuntimeBackend::Main {
        links += &format!("<link rel=\"preload\" as=\"fetch\" crossorigin href=\"runtime/{}\">", runtime.1);
        links += &format!("<link rel=\"preload\" as=\"script\" href=\"runtime/{}\">", runtime.0);
    }
    for path in SCRIPTS.into_iter().filter(|path| ships(path)) {
        links += &format!("<link rel=\"preload\" as=\"fetch\" crossorigin href=\"{path}\">");
    }
    let mut modules = crate::web_dependencies::static_graph(files, PLAYER)?;
    if ships(THREE) {
        modules.push(THREE.to_owned());
    }
    // A project's own renderer: the player imports its entry once it has read the presentation.
    if presentation.renderer_mode == RendererMode::Custom {
        let own = presentation.renderer_files.iter().map(|path| format!("content/{path}"));
        modules.extend(own.filter(|path| (path.ends_with(".mjs") || path.ends_with(".js")) && ships(path)));
    }
    for path in modules {
        links += &format!("<link rel=\"modulepreload\" href=\"{path}\">");
    }
    replace_required(index, PLAYER_TAG, &format!("{links}{PLAYER_TAG}"))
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
        ]
        .map(|(path, text)| (path.to_owned(), text.as_bytes().to_vec()))
        .to_vec()
    }

    fn hrefs(presentation: &str) -> Vec<String> {
        let settings = serde_json::from_str(presentation).unwrap();
        let page = add_startup_preloads(PLAYER_TAG.into(), &files(), &settings, ("p.js", "p.wasm")).unwrap();
        assert!(page.ends_with(PLAYER_TAG));
        page.split("href=\"").skip(1).map(|rest| rest.split('"').next().unwrap().to_owned()).collect()
    }

    #[test]
    fn the_page_preloads_what_startup_imports_and_nothing_it_may_never_load() {
        let modules = ["web/player/a.mjs", "web/shared/b.mjs?build=1", THREE];
        assert_eq!(hrefs("{}"), [vec!["runtime/p.wasm", "runtime/p.js", SCRIPTS[0]], modules.to_vec()].concat());
        let custom = "{\"renderer_mode\":\"custom\",\"renderer_module\":\"own.mjs\",\"renderer_files\":[\"own.mjs\",\"own.css\"]}";
        assert_eq!(hrefs(custom)[3..], ["web/player/a.mjs", "web/shared/b.mjs?build=1", THREE, "content/own.mjs"]);
        assert_eq!(hrefs("{\"runtime_backend\":\"worker\"}"), [vec![SCRIPTS[0]], modules.to_vec()].concat());
    }
}
