//! `game sdk pack`: the portable SDK, with the CLI, the guides and official
//! packages compiled into it, the web templates and the release runtimes.
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

use super::{File, Manifest, NAME, Runtime, descriptor_packages, hash, host, inspect, runtime_files, safe, template_files};

pub fn pack(source: &Path, runtimes: &[PathBuf], analyzer: Option<&Path>, output: &Path) -> Result<Value> {
    ensure!(!cfg!(debug_assertions), "SDK_CLI_NOT_RELEASE: build cargo build --release -p unone-cli first");
    ensure!(!output.exists(), "SDK_OUTPUT_EXISTS: choose a new directory");
    ensure!(!runtimes.is_empty(), "SDK_RUNTIME_REQUIRED");
    let cli = format!("bin/game{}", std::env::consts::EXE_SUFFIX);
    let mut files = sdk_files(source, &cli)?;
    // The CLI looks for the analyzer beside itself under this name.
    let analyzer_name = format!("bin/luau-analyze{}", std::env::consts::EXE_SUFFIX);
    if let Some(path) = analyzer {
        files.push((analyzer_name, fs::read(path).with_context(|| format!("SDK_ANALYZER: {}", path.display()))?));
    }
    let entries = packed_runtimes(runtimes, &mut files)?;
    if entries.iter().any(|entry| entry.target == "web") {
        crate::export::join_scripts(&mut files)?;
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let mut unique = BTreeSet::new();
    for (name, _) in &files {
        ensure!(unique.insert(name.to_lowercase()), "SDK_DUPLICATE_PATH");
    }
    let manifest = Manifest {
        version: 1,
        engine_version: env!("CARGO_PKG_VERSION").into(),
        host: host(),
        cli,
        templates: "templates".into(),
        runtimes: entries,
        files: files.iter().map(|(p, b)| File { path: p.clone(), bytes: b.len() as u64, sha256: hash(b) }).collect(),
    };
    write_sdk(output, files, &manifest)
}

/// The CLI, the official packages and guides, llms.txt, the web templates
/// and the Android packager, at their SDK paths.
fn sdk_files(source: &Path, cli: &str) -> Result<Vec<(String, Vec<u8>)>> {
    let mut files = Vec::<(String, Vec<u8>)>::new();
    files.push((cli.to_string(), fs::read(std::env::current_exe()?)?));
    // Official package sources come from this CLI's compiled contract, never
    // from a possibly unrelated checkout passed as the Web template source.
    for (path, source) in unone_engine::runtime_package_files() {
        files.push((path.to_string(), runtime_package_payload(path, source)?));
    }
    for (path, source) in authoring_files() {
        // The example source owns only markers and fixture code. Ship the exact
        // canonical types compiled into this CLI without a hand-maintained copy.
        let bytes = if path == "examples/spatial-diagnostics/main.luau" {
            let begin = source.find("-- BEGIN UNONE API TYPES").unwrap();
            let end = source.find("-- END UNONE API TYPES").unwrap() + "-- END UNONE API TYPES".len();
            format!("{}{}{}", &source[..begin], unone_engine::api_typings_block(), &source[end..]).into_bytes()
        } else {
            source.as_bytes().to_vec()
        };
        files.push((path.to_string(), bytes));
    }
    // An index for AI agents, generated from the guides above.
    files.push(("llms.txt".into(), llms_txt().into_bytes()));
    for name in template_files() {
        files.push((format!("templates/web/{name}"), fs::read(safe(source, &format!("web/{name}"))?)?));
    }
    files.push(("scripts/pack-native-android.ps1".into(), fs::read(safe(source, "scripts/pack-native-android.ps1")?)?));
    Ok(files)
}

/// Copy each release player runtime in, hash-checked, as one manifest entry.
fn packed_runtimes(runtimes: &[PathBuf], files: &mut Vec<(String, Vec<u8>)>) -> Result<Vec<Runtime>> {
    let mut entries = Vec::new();
    for (i, dir) in runtimes.iter().enumerate() {
        let bytes = fs::read(dir.join("runtime.json"))?;
        let r: Value = serde_json::from_slice(&bytes)?;
        ensure!(r["profile"] == "release" && r["dev_tools"] == false && r["preview_tools"].is_boolean(), "SDK_RUNTIME_NOT_RELEASE_PLAYER");
        let variant = if r["preview_tools"] == true { "development" } else { "production" };
        let target = r.get("target").and_then(Value::as_str).unwrap_or("web");
        let id = format!("{target}-{variant}-{i}");
        let path = format!("runtimes/{id}");
        let mut size = 0;
        for (name, expected) in runtime_files(&r)? {
            let data = fs::read(safe(dir, &name)?)?;
            ensure!(hash(&data) == expected, "SDK_RUNTIME_HASH_MISMATCH");
            size += data.len() as u64;
            files.push((format!("{path}/{name}"), data));
        }
        entries.push(Runtime {
            id,
            target: target.into(),
            variant: variant.into(),
            path: path.clone(),
            compiled_systems: serde_json::from_value(r["compiled_systems"].clone())?,
            runtime_packages: descriptor_packages(&r)?,
            bytes: size,
        });
        files.push((format!("{path}/runtime.json"), bytes));
    }
    Ok(entries)
}

/// Write the files and sdk.json, then inspect the result; a failed write
/// removes the output again.
fn write_sdk(output: &Path, files: Vec<(String, Vec<u8>)>, manifest: &Manifest) -> Result<Value> {
    fs::create_dir_all(output)?;
    let result = (|| -> Result<Value> {
        for (name, bytes) in files {
            let path = output.join(name);
            fs::create_dir_all(path.parent().unwrap())?;
            fs::write(path, bytes)?;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for file in manifest.files.iter().filter(|file| file.path.starts_with("bin/")) {
                fs::set_permissions(output.join(&file.path), fs::Permissions::from_mode(0o755))?;
            }
        }
        fs::write(output.join(NAME), serde_json::to_vec_pretty(&manifest)?)?;
        inspect(Some(output))
    })();
    if result.is_err() {
        fs::remove_dir_all(output)?;
    }
    result
}

/// Publish structural schemas from this binary's Rust contract, just like its
/// canonical Luau types. Embedded authoring docs may be stale after a type edit;
/// a different checkout must not replace or roll back the packaged contract.
fn runtime_package_payload(path: &str, source: &str) -> Result<Vec<u8>> {
    let Some(name) = path.strip_prefix("docs/").and_then(|p| p.strip_suffix(".schema.json")) else {
        return Ok(source.as_bytes().to_vec());
    };
    let schema = unone_engine::contract_schema(name)
        .with_context(|| format!("SDK_SCHEMA_UNKNOWN: {name}; package schemas require a compiled contract"))?;
    Ok(format!("{}\n", serde_json::to_string_pretty(&schema)?).into_bytes())
}

#[cfg(test)]
mod schema_pack_tests {
    use super::*;

    #[test]
    fn ui_doc_comes_from_compiled_contract_even_if_embedded_doc_is_stale() {
        let bytes = runtime_package_payload("docs/ui.schema.json", r#"{"stale":true}"#).unwrap();
        let value: Value = serde_json::from_slice(&bytes).unwrap();
        assert!(value["$defs"]["UiStyle"]["properties"].get("text_shadow").is_some());
        assert!(value["$defs"].get("UiTextShadow").is_some());
        assert_eq!(value, unone_engine::contract_schema("ui").unwrap());
    }

    #[test]
    fn project_doc_uses_its_current_compiled_contract() {
        let bytes = runtime_package_payload("docs/project.schema.json", r#"{"stale":true}"#).unwrap();
        let value: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value.get("$id"), unone_engine::contract_schema("project").unwrap().get("$id"));
    }

    #[test]
    fn unrecognized_schema_cannot_silently_publish_stale_data() {
        assert!(runtime_package_payload("docs/not_a_contract.schema.json", "{}").is_err());
    }

    #[test]
    fn ordinary_package_bytes_remain_exact() {
        assert_eq!(runtime_package_payload("docs/ui-components.md", "exact\n").unwrap(), b"exact\n");
    }
}

/// `llms.txt` for the SDK root (llmstxt.org): what an AI author should run
/// before writing code, and every bundled guide with its first sentence.
/// Generated from the same compiled docs the SDK ships, so it never drifts.
pub(crate) fn llms_txt() -> String {
    fn summary(source: &str) -> (String, String) {
        let mut lines = source.lines();
        let title = lines.by_ref().find_map(|line| line.strip_prefix("# ")).unwrap_or("Guide").trim().to_string();
        let paragraph: Vec<&str> = lines
            .skip_while(|line| line.trim().is_empty())
            .take_while(|line| !line.trim().is_empty() && !line.starts_with('#') && !line.starts_with("```") && !line.starts_with('|'))
            .collect();
        let text = paragraph.join(" ");
        // Keep link text, drop link targets, and stop at the first sentence.
        let mut plain = String::new();
        let mut rest = text.as_str();
        while let Some(open) = rest.find("](") {
            plain.push_str(&rest[..open]);
            rest = rest[open..].find(')').map_or("", |close| &rest[open + close + 1..]);
        }
        plain.push_str(rest);
        let plain = plain.replace('[', "");
        let sentence = plain.split_inclusive(". ").next().unwrap_or("").trim().to_string();
        (title, sentence)
    }
    let mut out = String::from(
        "# Unone SDK\n\n> An AI-first game engine: game code in Luau, a deterministic Rust core, and official Web and native players. Use the tools below instead of guessing APIs.\n\n\
         Before writing code:\n\n\
         - `game find \"<need>\"`: existing engine APIs, render passes, systems, official packages, `game` commands, guides, local plugins and marketplace plugins, in the order to prefer them.\n\
         - `game api search \"<meaning>\"`, then `game api describe <name>`: the exact API, its errors and an example.\n\
         - `game systems list`: which engine systems this project runs.\n\
         - `game verify`: types, assets, tests and declared performance targets in one verdict.\n\
         - `game ui check`: overlapping UI on the screens listed in `ui_previews`. Run it after changing a screen; `game verify` does not.\n\
         - `game export platform --target web --development --output <new folder>`: a playable page with the finished player in this SDK; serve it with `scripts/serve-player.py`.\n\
         - `window.unoneDeveloper.request({method:'status'})` in that page: whether the game runs, and why it stopped if not. docs/development-player.md lists the rest: pause, step, screenshot, the game's own test tools.\n\
         - `game ui import-html --help`: import an HTML/CSS view as native Unone layout, textures and input actions.\n\
         - `game export bundles --help`: create content-addressed, uncompressed archives for installing a native player. The Web player does not read them; to shrink a Web download see docs/web-download-size.md.\n\
         - `game export diff --help`: compare two export.json inventories by SHA-256 and size.\n\
         - `game project modules scenes words sounds canvas`: put shared Luau modules beside the entry script and keep them up to date. docs/shared-modules.md lists them.\n\
         - For embedded iOS startup, see the `unone_player_start_installed` contract in docs/player-export.md.\n\
         - `node scripts/audit-web-bundle.mjs --export <export>`: inspect bundle sizes, overlapping groups and duplicate content.\n\
         - `node scripts/measure-web-export.mjs --export <export> --scenario <scenario.json> --output <report.json>`: trace loaded and released groups across real player transitions with bundle_trace.\n\n## Guides\n\n",
    );
    let packages = unone_engine::runtime_package_files();
    let guides = authoring_files().into_iter().chain(packages).filter(|(path, _)| path.ends_with(".md"));
    let mut seen = BTreeSet::new();
    for (path, source) in guides {
        if seen.insert(path) {
            let (title, sentence) = summary(source);
            out.push_str(&format!("- [{title}]({path}): {sentence}\n"));
        }
    }
    out
}

// Keep the public entry guide and its preview/validation tools together. They
// come from the CLI's compiled authoring contract, like the package guides, so a
// different template checkout cannot silently replace the documented tools.
/// The bundled guides, as `game find` searches them.
pub(crate) fn guides() -> impl Iterator<Item = (&'static str, &'static str)> {
    authoring_files().into_iter().filter(|(path, _)| path.starts_with("docs/") && path.ends_with(".md"))
}

fn authoring_files() -> [(&'static str, &'static str); 87] {
    [
        ("README.md", include_str!("../../../../docs/sdk-readme.md")),
        ("docs/script-modules.md", include_str!("../../../../docs/script-modules.md")),
        ("docs/development-player.md", include_str!("../../../../docs/development-player.md")),
        ("docs/geometry3d.md", include_str!("../../../../docs/geometry3d.md")),
        ("docs/timed-fx.md", include_str!("../../../../docs/timed-fx.md")),
        ("docs/tween.md", include_str!("../../../../docs/tween.md")),
        ("docs/shader-materials.md", include_str!("../../../../docs/shader-materials.md")),
        ("docs/profiling.md", include_str!("../../../../docs/profiling.md")),
        ("docs/web-download-size.md", include_str!("../../../../docs/web-download-size.md")),
        ("docs/ktx2-textures.md", include_str!("../../../../docs/ktx2-textures.md")),
        ("docs/asset-workflow.md", include_str!("../../../../docs/asset-workflow.md")),
        ("docs/import-pipeline.md", include_str!("../../../../docs/import-pipeline.md")),
        ("docs/project-prepare.md", include_str!("../../../../docs/project-prepare.md")),
        ("docs/player-export.md", include_str!("../../../../docs/player-export.md")),
        ("docs/native-particles.md", include_str!("../../../../docs/native-particles.md")),
        ("docs/ai-workflow.md", include_str!("../../../../docs/ai-workflow.md")),
        ("docs/spatial-batches.md", include_str!("../../../../docs/spatial-batches.md")),
        ("docs/immutable-bytes.md", include_str!("../../../../docs/immutable-bytes.md")),
        ("docs/data-assets.md", include_str!("../../../../docs/data-assets.md")),
        ("docs/render-pipeline.md", include_str!("../../../../docs/render-pipeline.md")),
        ("docs/find.md", include_str!("../../../../docs/find.md")),
        ("docs/lighting.md", include_str!("../../../../docs/lighting.md")),
        ("docs/input-gamepad.md", include_str!("../../../../docs/input-gamepad.md")),
        ("docs/materials.md", include_str!("../../../../docs/materials.md")),
        ("docs/projected-geometry.md", include_str!("../../../../docs/projected-geometry.md")),
        ("docs/projected-raster.md", include_str!("../../../../docs/projected-raster.md")),
        ("docs/projected-frame.md", include_str!("../../../../docs/projected-frame.md")),
        ("docs/host-time.md", include_str!("../../../../docs/host-time.md")),
        ("docs/put-away.md", include_str!("../../../../docs/put-away.md")),
        ("docs/texture-cache.md", include_str!("../../../../docs/texture-cache.md")),
        ("docs/ui-preview-fixtures.md", include_str!("../../../../docs/ui-preview-fixtures.md")),
        ("docs/ui-cursor.md", include_str!("../../../../docs/ui-cursor.md")),
        ("docs/ui-text-input.md", include_str!("../../../../docs/ui-text-input.md")),
        ("docs/ui-text-atlas.md", include_str!("../../../../docs/ui-text-atlas.md")),
        ("docs/ui-presentation-input.md", include_str!("../../../../docs/ui-presentation-input.md")),
        ("docs/ordered-physical-input.md", include_str!("../../../../docs/ordered-physical-input.md")),
        ("docs/rollback.md", include_str!("../../../../docs/rollback.md")),
        ("docs/scenes.schema.json", include_str!("../../../../docs/scenes.schema.json")),
        ("docs/scenes.md", include_str!("../../../../docs/scenes.md")),
        ("docs/shared-modules.md", include_str!("../../../../docs/shared-modules.md")),
        ("modules/bursts.luau", include_str!("../../../../modules/bursts.luau")),
        ("modules/canvas.luau", include_str!("../../../../modules/canvas.luau")),
        ("modules/page.luau", include_str!("../../../../modules/page.luau")),
        ("modules/pointer.luau", include_str!("../../../../modules/pointer.luau")),
        ("modules/pulse.luau", include_str!("../../../../modules/pulse.luau")),
        ("modules/scenes.luau", include_str!("../../../../modules/scenes.luau")),
        ("modules/sound.luau", include_str!("../../../../modules/sound.luau")),
        ("modules/sound-rules.luau", include_str!("../../../../modules/sound-rules.luau")),
        ("modules/sounds.luau", include_str!("../../../../modules/sounds.luau")),
        ("docs/sounds.md", include_str!("../../../../docs/sounds.md")),
        ("modules/words.luau", include_str!("../../../../modules/words.luau")),
        ("modules/world.luau", include_str!("../../../../modules/world.luau")),
        ("docs/web-image-assets.md", include_str!("../../../../docs/web-image-assets.md")),
        ("scripts/serve-player.py", include_str!("../../../../scripts/serve-player.py")),
        ("scripts/verify-ui-example-browser.mjs", include_str!("../../../../scripts/verify-ui-example-browser.mjs")),
        ("scripts/audit-ui-fonts.py", include_str!("../../../../scripts/audit-ui-fonts.py")),
        ("scripts/audit-web-bundle.mjs", include_str!("../../../../scripts/audit-web-bundle.mjs")),
        ("scripts/web-export-files.mjs", include_str!("../../../../scripts/web-export-files.mjs")),
        ("scripts/compare-web-replay.mjs", include_str!("../../../../scripts/compare-web-replay.mjs")),
        ("scripts/immutable-bytes-emitted-runtime.mjs", include_str!("../../../../scripts/immutable-bytes-emitted-runtime.mjs")),
        ("scripts/refresh-official-web.mjs", include_str!("../../../../scripts/refresh-official-web.mjs")),
        ("scripts/web-export-host.mjs", include_str!("../../../../scripts/web-export-host.mjs")),
        ("scripts/web-export-content.mjs", include_str!("../../../../scripts/web-export-content.mjs")),
        ("scripts/web-export-validate-worker.mjs", include_str!("../../../../scripts/web-export-validate-worker.mjs")),
        ("scripts/measure-web-export.mjs", include_str!("../../../../scripts/measure-web-export.mjs")),
        ("scripts/measure-web-options.mjs", include_str!("../../../../scripts/measure-web-options.mjs")),
        ("scripts/measure-web-browser.mjs", include_str!("../../../../scripts/measure-web-browser.mjs")),
        ("scripts/measure-web-report.mjs", include_str!("../../../../scripts/measure-web-report.mjs")),
        ("scripts/first-pictures.mjs", include_str!("../../../../scripts/first-pictures.mjs")),
        ("scripts/play-report.mjs", include_str!("../../../../scripts/play-report.mjs")),
        ("scripts/measure-web-scenario.mjs", include_str!("../../../../scripts/measure-web-scenario.mjs")),
        ("scripts/measure-web-frames.mjs", include_str!("../../../../scripts/measure-web-frames.mjs")),
        ("scripts/web-bundle-trace.mjs", include_str!("../../../../scripts/web-bundle-trace.mjs")),
        // Publishes player.image-assets.json into a Web export; it verifies
        // itself and the asset template against this SDK's sdk.json.
        ("scripts/prepare-web-image-assets.mjs", include_str!("../../../../scripts/prepare-web-image-assets.mjs")),
        ("examples/spatial-diagnostics/README.md", include_str!("../../../../examples/spatial-diagnostics/README.md")),
        ("examples/spatial-diagnostics/project.unone.json", include_str!("../../../../examples/spatial-diagnostics/project.unone.json")),
        ("examples/spatial-diagnostics/scene.json", include_str!("../../../../examples/spatial-diagnostics/scene.json")),
        ("examples/spatial-diagnostics/main.luau", include_str!("../../../../examples/spatial-diagnostics/main.luau")),
        ("tools/benchmark-spatial.mjs", include_str!("../../../../scripts/benchmark-spatial.mjs")),
        ("tools/html-view/cli.mjs", include_str!("../../../../tools/html-view/cli.mjs")),
        ("tools/html-view/capture.mjs", include_str!("../../../../tools/html-view/capture.mjs")),
        ("tools/html-view/dom.mjs", include_str!("../../../../tools/html-view/dom.mjs")),
        ("tools/html-view/package.json", include_str!("../../../../tools/html-view/package.json")),
        ("tools/html-view/test.mjs", include_str!("../../../../tools/html-view/test.mjs")),
        ("tools/html-view/README.md", include_str!("../../../../tools/html-view/README.md")),
        ("tools/html-view/example/home.html", include_str!("../../../../tools/html-view/example/home.html")),
        ("tools/html-view/example/actions.json", include_str!("../../../../tools/html-view/example/actions.json")),
    ]
}

#[cfg(test)]
mod llms_tests {
    #[test]
    fn text_atlas_readme_link_has_a_bundled_guide() {
        let files = super::authoring_files();
        let readme = files.iter().find(|(path, _)| *path == "README.md").unwrap().1;
        assert!(readme.contains("](docs/ui-text-atlas.md)"));
        let guide = files.iter().find(|(path, _)| *path == "docs/ui-text-atlas.md").unwrap().1;
        assert!(guide.contains("ui_text_atlas_size") && guide.contains("dedicated_text_bytes_estimate"));
        assert!(super::llms_txt().contains("](docs/ui-text-atlas.md)"));
    }
    #[test]
    fn llms_txt_lists_the_tools_and_every_bundled_guide_once() {
        let text = super::llms_txt();
        assert!(text.starts_with("# Unone SDK\n\n> "));
        assert!(text.contains("`game find \"<need>\"`") && text.contains("`game api search"));
        assert!(
            text.contains("`game export platform --target web --development") && text.contains("request({method:'status'})"),
            "how to see the game"
        );
        for (path, _) in super::authoring_files().into_iter().filter(|(path, _)| path.ends_with(".md")) {
            assert_eq!(text.matches(&format!("]({path})")).count(), 1, "{path}");
        }
        let lighting = text.lines().find(|line| line.contains("](docs/lighting.md)")).unwrap();
        assert!(lighting.starts_with("- [Lighting](docs/lighting.md): A scene can light its 3D content"), "{lighting}");
        let summary = &lighting[lighting.find("): ").unwrap() + 3..];
        assert!(!summary.contains("]("), "link targets are dropped from summaries: {summary}");
    }
}
