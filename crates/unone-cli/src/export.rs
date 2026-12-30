//! `game export --target web`: the runtime, the game's content, the player
//! templates its systems use and the presentation, sealed into one
//! content-addressed generation.
mod content;
mod first_pictures;
mod preload;
mod presentation;
mod scenes;
mod templates;

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    rc::Rc,
};

pub(crate) use content::{content, native_shader_errors, native_shader_gate, precompile_scripts, safe_area_unread};
use preload::add_startup_preloads;
use presentation::apply_startup_screen;
pub(crate) use presentation::{append_presentation, resolve_error_policy};
pub(crate) use templates::{KTX2_FILES, WEB_FILES, join_scripts, joined_files};
use templates::{minified_library, patch_player_template, patch_renderer_template, template_unused};

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn inside(root: &Path, relative: &str) -> Result<PathBuf> {
    ensure!(!Path::new(relative).is_absolute() && !relative.split(['/', '\\']).any(|p| p == ".."), "unsafe content path: {relative}");
    let path = root.join(relative).canonicalize().with_context(|| format!("missing content: {relative}"))?;
    ensure!(path.starts_with(root.canonicalize()?), "content escapes project: {relative}");
    Ok(path)
}

fn replace_required(text: String, old: &str, new: &str) -> Result<String> {
    ensure!(text.matches(old).count() == 1, coded!("PLAYER_MODULE_CONTRACT_CHANGED", "expected exactly one {old}"));
    Ok(text.replacen(old, new, 1))
}

#[derive(Clone, Copy, Default)]
pub struct WebOptions {
    pub measure: bool,
    pub single_files: bool,
}

pub fn web(project: &Path, output: &Path, runtime: Option<&Path>, development: bool, options: WebOptions) -> Result<Value> {
    ensure!(!output.exists(), "output already exists: {}", output.display());
    let root = crate::sdk::template_root(None)?;
    let sdk = crate::sdk::root(None).ok();
    web_export(
        project,
        output,
        runtime,
        development,
        &root,
        options.measure.then_some(sdk.as_deref().unwrap_or(&root)),
        options.single_files,
    )
}

/// The runtime `export web` packs when none is named: the one `build-web-live.ps1 -Player -Project` writes.
pub fn default_runtime(project: &Path, development: bool) -> PathBuf {
    project.join(if development { "dist/player-development-runtime" } else { "dist/player-runtime" })
}

#[cfg(test)]
pub fn web_with_templates(project: &Path, output: &Path, runtime: Option<&Path>, development: bool, repo: &Path) -> Result<Value> {
    web_export(project, output, runtime, development, repo, None, false)
}

pub fn web_export(
    project: &Path,
    output: &Path,
    runtime: Option<&Path>,
    development: bool,
    repo: &Path,
    tools: Option<&Path>,
    single_files: bool,
) -> Result<Value> {
    ensure!(!output.exists(), "output already exists: {}", output.display());
    let runtime = runtime.map(Path::to_path_buf).unwrap_or_else(|| default_runtime(project, development));
    let manifest = read_runtime_manifest(project, &runtime, development)?;
    // Select compatibility before reading/executing authored game content or
    // creating output, just as portable SDK selection does. A source exporter
    // must not pair a new package declaration with a stale cached runtime.
    let (package_config, _) = unone_engine::ProjectPaths::discover(project)
        .map_err(|error| unone_engine::CodedError::with_text(error.code, error.explanation))?;
    validate_runtime_packages(&package_config.runtime_packages, &manifest)?;
    let mut export = WebExport { project, repo, development, manifest: &manifest, files: Vec::new() };
    export.push_runtime_binaries(&runtime)?;
    let (game, game_text) = export.push_game_content()?;
    let compiled = export.compiled_systems(&game.settings)?;
    let player = export.push_presentation(&game.assets, game_text, game.scenes.as_ref())?;
    export.files.push(("runtime/runtime.json".into(), serde_json::to_vec(&manifest)?));
    let ktx2 = uses_ktx2(&game.assets);
    let packs = match &game.scenes {
        Some(scenes) => scenes.pack(&mut export.files)?,
        None => None,
    };
    let joined = !single_files && repo.join("joined").is_dir();
    export.push_player_templates(&game.settings, compiled, ktx2, packs.is_some(), joined)?;
    if development {
        export.push_developer_files(&game.config, joined)?;
    }
    if uses_effekseer(&game.settings, &game.assets) {
        export.push_effekseer_vendor()?;
    }
    if ktx2 {
        // The joined entry already contains the first module, the transcoder host.
        export.push_web_files(if joined { &KTX2_FILES[1..] } else { KTX2_FILES })?;
    }
    let mut index = export.player_index(&player.presentation, &game.config.name, packs.as_ref())?;
    let module_dependencies = crate::web_dependencies::validate(&export.files)?;
    let pictures = if game.scenes.is_some() {
        index = replace_required(index, "<head>", r#"<head><meta name="unone-image-assets" content="content/image-assets.json">"#)?;
        None
    } else {
        tools.filter(|_| !development).and_then(|root| first_pictures::choose(root, &mut export, &game, &player.presentation, &mut index))
    };
    let generation = seal_web_generation(export.files, &index)?;
    let mut report = web_export_report(game, player, compiled, &generation, module_dependencies, development)?;
    if let Some(index) = packs {
        let mut totals = std::collections::BTreeMap::new();
        for row in index["packs"].as_array().unwrap() {
            for name in row["fetch"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                let (files, bytes) = totals.entry(name).or_insert((0usize, 0u64));
                *files += row["files"].as_array().unwrap().len();
                *bytes += row["bytes"].as_u64().unwrap();
            }
        }
        for (name, (files, bytes)) in totals {
            report["fetch"][name] = json!({"files":files, "bytes":bytes, "kb":bytes as f64 / 1024.0});
        }
        report["packs"] = index["packs"].clone();
    }
    // All validation and reads finish first. Remove only our newly created tree on write failure.
    write_web_export(output, &generation, &report)?;
    if let Some(result) = pictures {
        report["first_pictures"] = result;
    }
    if project.join(unone_engine::IMAGE_PLAN_FILE).is_file() {
        // For this command's caller, not for export.json: publishing the plan would leave it untrue there.
        report["unpublished_image_plan"] = json!(format!(
            "node <sdk>/scripts/prepare-web-image-assets.mjs --project \"{}\" --input-export \"{}\" --output <new directory>",
            project.display(),
            output.display()
        ));
    }
    Ok(report)
}

/// Reads the runtime descriptor and requires a release build of the requested variant.
fn read_runtime_manifest(project: &Path, runtime: &Path, development: bool) -> Result<Value> {
    let manifest: Value = serde_json::from_slice(&fs::read(runtime.join("runtime.json")).with_context(|| format!("Build this project runtime first: powershell -File scripts/build-web-live.ps1 -Player -Project \"{}\"{}; or pass --runtime <directory>", project.display(), if development { " -Development" } else { "" }))?)?;
    ensure!(
        manifest["profile"] == "release"
            && manifest["dev_tools"] == false
            && manifest["preview_tools"].as_bool().unwrap_or(false) == development,
        "runtime variant mismatch; build -Player (production) or -Player -Development (development)"
    );
    Ok(manifest)
}

/// The inputs every stage of one web export reads, and the file list they build up together.
struct WebExport<'a> {
    project: &'a Path,
    repo: &'a Path,
    development: bool,
    manifest: &'a Value,
    files: Vec<(String, Vec<u8>)>,
}

/// What the export read from the game's own files, kept for later stages and the report.
struct GameContent {
    config: unone_engine::ProjectConfig,
    settings: unone_engine::SystemSettings,
    assets: Value,
    script_sources: Option<Value>,
    safe_area_unread: bool,
    native_shader_errors: Vec<String>,
    scenes: Option<scenes::Scenes>,
}

/// The presentation this export ships, with the error policy and font subset it settled on.
struct PlayerPresentation {
    presentation: crate::hosts::PresentationSettings,
    error_policy: unone_engine::ErrorPolicy,
    font_subset: Option<Value>,
}

impl<'a> WebExport<'a> {
    /// Ships the runtime's script and wasm only when their names and hashes match the descriptor.
    fn push_runtime_binaries(&mut self, runtime: &Path) -> Result<()> {
        for (field, hash) in [("javascript", "javascript_sha256"), ("wasm", "wasm_sha256")] {
            let name = self.manifest[field].as_str().context("runtime filename missing")?;
            ensure!(Path::new(name).components().count() == 1, "invalid runtime filename");
            let bytes = fs::read(inside(runtime, name)?)?;
            ensure!(digest(&bytes) == self.manifest[hash], "runtime hash mismatch: {name}");
            if field == "wasm" {
                ensure_player_wasm(&bytes, self.development)?;
            }
            self.files.push((format!("runtime/{name}"), bytes));
        }
        Ok(())
    }

    /// Packages the game's content and, for production, its scripts as bytecode.
    /// Also returns the game's text when the font subset needs it.
    fn push_game_content(&mut self) -> Result<(GameContent, Option<crate::font_subset::GameText>)> {
        let (config, settings, assets, content, scenes) = content(self.project)?;
        ensure_on_demand_data_exports(&assets, self.manifest)?;
        // Validate the configuration actually serialized into this export as well,
        // in case authoring files changed after the early compatibility preflight.
        validate_runtime_packages(&config.runtime_packages, self.manifest)?;
        self.files.extend(content);
        // Font subsets cover the text this export ships, read before scripts become bytecode.
        let subset_requested = crate::hosts::load_presentation(self.project)?.is_some_and(|p| p.ui.subset_enabled());
        let game_text = if subset_requested { Some(crate::font_subset::collect_text(&self.files)?) } else { None };
        let safe_area_unread = safe_area_unread(&self.files);
        let native_shader_errors = native_shader_errors(&self.files)?;
        // Production players load the entry script and its modules precompiled with
        // their exact compiler settings; development players keep source for hot reload.
        let script_sources = if self.development {
            None
        } else {
            let native_codegen = self.manifest["cargo_features"].as_array().is_some_and(|f| f.iter().any(|v| v == "native-codegen"));
            Some(precompile_scripts(&mut self.files, native_codegen)?)
        };
        Ok((GameContent { config, settings, assets, script_sources, safe_area_unread, native_shader_errors, scenes }, game_text))
    }

    /// The systems compiled into the runtime, which must include every system the game enables.
    fn compiled_systems(&self, settings: &unone_engine::SystemSettings) -> Result<&'a [Value]> {
        let manifest: &'a Value = self.manifest;
        let compiled = manifest["compiled_systems"].as_array().with_context(|| {
            coded!(
                "RUNTIME_CAPABILITIES_MISSING",
                "rebuild the runtime with scripts/build-web-live.ps1 -Player -Project <project-directory>"
            )
        })?;
        for id in settings.enabled_ids() {
            ensure!(
                compiled.iter().any(|entry| entry.as_str() == Some(&id)),
                coded!(
                    "SYSTEM_NOT_COMPILED",
                    "runtime does not contain {id}; rebuild with scripts/build-web-live.ps1 -Player -Project {} and pass its directory using --runtime",
                    self.project.display()
                )
            );
        }
        Ok(compiled)
    }

    /// Packages the presentation with the error policy this variant runs, then the
    /// font subset for the game's text.
    fn push_presentation(
        &mut self,
        assets: &Value,
        game_text: Option<crate::font_subset::GameText>,
        scenes: Option<&scenes::Scenes>,
    ) -> Result<PlayerPresentation> {
        let mut presentation = append_presentation(self.project, &mut self.files)?;
        if let Some(scenes) = scenes {
            scenes.presentation(&mut presentation);
            scenes.web_defaults(&mut presentation);
        }
        presentation.windows_gpu_memory = None;
        let error_policy = resolve_error_policy(&mut presentation, &mut self.files, self.development)?;
        let font_subset = match game_text {
            Some(text) => crate::font_subset::apply(self.project, &presentation.ui, assets, text, &mut self.files, self.development)?,
            None => None,
        };
        Ok(PlayerPresentation { presentation, error_policy, font_subset })
    }

    /// Ships the player and renderer modules the enabled systems use, each patched for them.
    fn push_player_templates(
        &mut self,
        settings: &unone_engine::SystemSettings,
        compiled: &[Value],
        ktx2: bool,
        packs: bool,
        joined: bool,
    ) -> Result<()> {
        if joined {
            templates::joined(self.repo, settings, self.development, ktx2, packs, &mut self.files)?;
        }
        for &path in WEB_FILES {
            if joined
                && !path.starts_with("vendor/")
                && !matches!(path, "player/host.js" | "shared/spatial.wgsl" | "shared/spatial-gpu.mjs")
            {
                continue;
            }
            if (!packs && path == "shared/content-packs.mjs") || template_unused(path, settings, compiled, self.development) {
                continue;
            }
            let source = self.repo.join("web").join(path);
            let mut bytes = fs::read(&source).with_context(|| {
                coded!(
                    "PLAYER_TEMPLATE_MISSING",
                    "{}; CLI and host templates must come from the same SDK/source revision",
                    source.display()
                )
            })?;
            if path == "renderer/open-surface.js" {
                bytes = minified_library(bytes)?;
            }
            if path == "renderer/three.js" {
                bytes = patch_renderer_template(bytes, settings)?;
            }
            if path == "player/main.js" {
                bytes = patch_player_template(bytes, settings, self.development, ktx2, packs)?;
            }
            self.files.push((format!("web/{path}"), bytes));
        }
        Ok(())
    }

    /// Development players also ship the asset usage index and the developer panel.
    fn push_developer_files(&mut self, config: &unone_engine::ProjectConfig, joined: bool) -> Result<()> {
        self.files.push(("content/asset-usages.json".into(), serde_json::to_vec(&development_asset_usage_index(self.project, config)?)?));
        for path in ["main.js", "api.js", "asset-usages.js", "image-advice.js", "panel.js", "panel.css"] {
            if joined && path.ends_with(".js") {
                continue;
            }
            self.files.push((format!("web/developer/{path}"), fs::read(self.repo.join("web/developer").join(path))?));
        }
        Ok(())
    }

    fn push_web_files(&mut self, paths: &[&str]) -> Result<()> {
        for path in paths {
            self.files.push((format!("web/{path}"), fs::read(self.repo.join("web").join(path))?));
        }
        Ok(())
    }

    fn push_effekseer_vendor(&mut self) -> Result<()> {
        for name in ["effekseer.js", "effekseer.wasm", "LICENSE"] {
            let path = format!("vendor/effekseer/{name}");
            self.files.push((format!("web/{path}"), fs::read(self.repo.join("web").join(path))?));
        }
        Ok(())
    }

    /// The player page, pointed at this runtime's script and showing the project's startup screen.
    fn player_index(&self, presentation: &crate::hosts::PresentationSettings, name: &str, packs: Option<&Value>) -> Result<String> {
        let index = fs::read_to_string(self.repo.join("web/player/index.html"))?
            .replace("__RUNTIME_JS__", self.manifest["javascript"].as_str().unwrap());
        let runtime = (self.manifest["javascript"].as_str().unwrap(), self.manifest["wasm"].as_str().unwrap());
        let index = add_startup_preloads(index, &self.files, presentation, runtime, packs)?;
        apply_startup_screen(index, presentation.startup.as_ref(), name)
    }
}

/// The wasm must be a real module without development sections or exports; a
/// production one must also lack the developer operation export.
fn ensure_player_wasm(bytes: &[u8], development: bool) -> Result<()> {
    ensure!(bytes.starts_with(b"\0asm\x01\0\0\0"), "invalid wasm header");
    for forbidden in [".debug_info", "unone_web_reload_script", "unone_web_bundle_begin"] {
        ensure!(
            !bytes.windows(forbidden.len()).any(|v| v == forbidden.as_bytes()),
            "player contains development section/export: {forbidden}"
        );
    }
    if !development {
        ensure!(
            !bytes.windows("unone_web_developer_request".len()).any(|v| v == b"unone_web_developer_request"),
            "production runtime contains developer operation export"
        );
    }
    Ok(())
}

/// A game with on-demand data assets needs a runtime that exports the data request ABI.
fn ensure_on_demand_data_exports(assets: &Value, manifest: &Value) -> Result<()> {
    if assets["assets"]
        .as_array()
        .is_some_and(|rows| rows.iter().any(|asset| asset["kind"] == "data" && asset["encoding"]["on_demand"] == true))
    {
        for name in ["data_requests", "deferred_reserve"] {
            ensure!(
                manifest["exports"].as_array().is_some_and(|exports| exports.iter().any(|e| e.as_str() == Some(name))),
                coded!("DATA_ASSET_RUNTIME_ABI_MISSING", "rebuild the web player with support for on-demand data ({name})")
            );
        }
    }
    Ok(())
}

/// Effekseer's vendor files ship when the system is enabled or any asset is an Effekseer effect.
fn uses_effekseer(settings: &unone_engine::SystemSettings, assets: &Value) -> bool {
    settings.is_enabled("effekseer") || assets["assets"].as_array().unwrap().iter().any(|a| a["kind"] == "effekseer")
}

/// The Basis transcoder (about 600 KB) ships only when an asset is a KTX2 texture.
fn uses_ktx2(assets: &Value) -> bool {
    assets["assets"].as_array().unwrap().iter().any(|asset| {
        asset["encoding"]["format"] == "ktx2"
            || asset["source"].as_str().is_some_and(|source| source.to_ascii_lowercase().ends_with(".ktx2"))
    })
}

fn web_export_report(
    game: GameContent,
    player: PlayerPresentation,
    compiled: &[Value],
    generation: &WebGeneration,
    module_dependencies: usize,
    development: bool,
) -> Result<Value> {
    let (config, settings, presentation) = (&game.config, &game.settings, &player.presentation);
    let mut report = json!({"version":1,"project":config.name,"release_root":generation.root,"module_dependencies_checked":module_dependencies,"cache_policy":{"index.html":"no-cache, must-revalidate","releases/":"public, max-age=31536000, immutable","deployment":"publish complete generation before index; retain old generations for open clients","legacy_aliases":"unversioned files retained for existing CLI inspection tools; browser entry uses only release_root"},"enabled_systems":settings.enabled_ids(),"compiled_systems":compiled,"profile":"release","variant":if development {"development"} else {"production"},"dev_tools":false,"preview_tools":development,"renderer_mode":presentation.renderer_mode,"renderer_module":presentation.renderer_module,"renderer":if presentation.renderer_mode == crate::hosts::RendererMode::Official {"three-webgl"} else {"custom-module"},"total_bytes":generation.files.iter().map(|(_, content)| content.bytes.len()).sum::<usize>(),"files":generation.inventory()});
    report["error_policy"] = serde_json::to_value(player.error_policy)?;
    if let Some(scenes) = game.scenes {
        scenes.report(&mut report);
    }
    if let Some(sources) = game.script_sources {
        report["script_sources"] = sources;
    }
    if game.safe_area_unread {
        report["safe_area_unread"] = json!(true);
    }
    if !game.native_shader_errors.is_empty() {
        report["native_shader_errors"] = json!(game.native_shader_errors);
    }
    if let Some(font_subset) = player.font_subset {
        report["font_subset"] = font_subset;
    }
    Ok(report)
}

pub(crate) fn scene_warnings(report: &Value) -> impl Iterator<Item = unone_engine::Diagnostic> + '_ {
    report["scenes"].as_object().into_iter().flat_map(|all| all.values()).filter_map(|scene| {
        let warning = scene["warning"].as_str()?;
        Some(unone_engine::Diagnostic::warning("SCENE_OVER_BUDGET", "Scene exceeds the picture budget", warning.to_owned()))
    })
}

/// What the scene declaration alone suggests. Notes, not faults: the game decides.
pub(crate) fn scene_advice(report: &Value) -> impl Iterator<Item = unone_engine::Diagnostic> + '_ {
    report["scene_advice"].as_array().into_iter().flatten().filter_map(|row| {
        let text = row["text"].as_str()?;
        let mut note = unone_engine::Diagnostic::warning("SCENE_ADVICE", "A suggestion for player.scenes.json", text.to_owned());
        note.severity = unone_engine::DiagnosticSeverity::Info;
        note.facts = row.clone();
        Some(note)
    })
}

/// A web export ignores the image plan until a separate step publishes it; say so, with the command.
pub(crate) fn image_plan_warning(report: &Value) -> Option<unone_engine::Diagnostic> {
    let command = report["unpublished_image_plan"].as_str()?;
    let mut warning = unone_engine::Diagnostic::warning(
        "IMAGE_PLAN_NOT_PUBLISHED",
        "The image plan is not in this export yet",
        format!(
            "This export has no player.image-assets.json: its startup groups are not loaded first, api.assets.groups does nothing and its status is `unsupported`. Publish the plan as the last step, after any change to the exported files: {command}"
        ),
    );
    warning.suggested_actions.push(unone_engine::ActionSuggestion {
        action: "publish_image_plan".to_string(),
        description: "Write a new export that contains the image plan.".to_string(),
        command: Some(command.to_string()),
    });
    Some(warning)
}

/// Buttons under a notch are found on a phone, long after the export: say it here, with the way out.
pub(crate) fn safe_area_warning(report: &Value) -> Option<unone_engine::Diagnostic> {
    (report["safe_area_unread"] == true).then(|| {
        unone_engine::Diagnostic::warning(
            "SAFE_AREA_UNREAD",
            "The UI never asks for the safe area",
            "This game fills any screen, and no script reads which part of it a phone's notch, round corners and home bar leave free: buttons and numbers near the edges can be covered. Lay out controls and words inside api.ui.getViewport().safeBounds (or map a rect with api.ui.fitSafeArea) and rebuild them when its revision changes; backgrounds stay on the whole stage. See docs/ui-responsive.md, \"Keep controls inside the safe area\". A game that wants one fixed shape with bars around it declares display.aspect = \"keep\" in project.unone.json.",
        )
    })
}

/// An App may play this same content with the native player, where a browser's GLSL can still fail: one warning for
/// each material, with the compiler's words.
pub(crate) fn native_shader_warnings(report: &Value) -> impl Iterator<Item = unone_engine::Diagnostic> + '_ {
    report["native_shader_errors"].as_array().into_iter().flatten().filter_map(|error| {
        Some(unone_engine::Diagnostic::warning(
            "HOST_SHADER_UNSUPPORTED",
            "Native players cannot build a shader material of this game",
            format!(
                "{}\nThis Web export is not affected, but an App that plays its content natively stops here. See docs/shader-materials.md, Native players.",
                error.as_str()?
            ),
        ))
    })
}

/// Writes the sealed generation and its report, removing the output tree again if any write fails.
fn write_web_export(output: &Path, generation: &WebGeneration, report: &Value) -> Result<()> {
    fs::create_dir_all(output)?;
    let write = (|| -> Result<()> {
        generation.write_files(output)?;
        fs::write(output.join("export.json"), serde_json::to_vec_pretty(report)?)?;
        Ok(())
    })();
    if write.is_err() {
        let _ = fs::remove_dir_all(output);
    }
    write
}

fn development_asset_usage_index(project: &Path, config: &unone_engine::ProjectConfig) -> Result<unone_engine::AssetUsageIndex> {
    if config.asset_manifest.is_some() {
        let usage = unone_engine::asset_usages(project, None);
        ensure!(usage.ok, coded!("ASSET_USAGE_INDEX_FAILED", "{:?}", usage.diagnostics));
        return usage.value.with_context(|| coded!("ASSET_USAGE_INDEX_FAILED", "successful scan returned no index"));
    }
    Ok(unone_engine::AssetUsageIndex {
        version: 1,
        project_root: fs::canonicalize(project)?.display().to_string(),
        assets: Default::default(), source_files: Vec::new(), references: Vec::new(), unresolved: Vec::new(),
        scope: unone_engine::AssetUsageScope {
            scan_complete: false, runtime_complete: false, excluded_directories: Vec::new(),
            issues: vec!["ASSET_MANIFEST_NOT_CONFIGURED: no declared asset inventory is available; source scanning was not performed.".into()],
            limitations: vec!["This is an empty development-tool index for a project without asset_manifest, not a completed source scan or proof that the game uses no assets.".into(),
                "Published runtime nodes can still provide live asset references. Zero source references never proves safe deletion.".into()],
        },
    })
}

/// Runtime descriptors are compatibility metadata. This gate does not execute
/// the selected WASM and cannot certify its implementation or visual output.
fn validate_runtime_packages(required: &std::collections::BTreeMap<String, String>, descriptor: &Value) -> Result<()> {
    let available = crate::sdk::descriptor_packages(descriptor).with_context(|| coded!("RUNTIME_PACKAGES_INVALID", "runtime.json runtime_packages must be a string-to-string object; rebuild or select a matching runtime and keep project declarations intact"))?;
    let missing = crate::sdk::package_version_gaps(required, &available);
    ensure!(
        missing.is_empty(),
        coded!(
            "RUNTIME_PACKAGE_UNAVAILABLE",
            "runtime.json package mismatches [{}]. Rebuild or select a runtime supporting every required exact package version and pass its directory using --runtime; keep project runtime_packages declarations intact",
            missing
                .iter()
                .map(|(name, gap)| format!("{name}: expected {}, found {}", gap.expected, gap.found.as_deref().unwrap_or("<missing>")))
                .collect::<Vec<_>>()
                .join(", ")
        )
    );
    Ok(())
}

struct WebFileContent {
    bytes: Vec<u8>,
    sha256: String,
}

impl WebFileContent {
    fn new(bytes: Vec<u8>) -> Self {
        let sha256 = digest(&bytes);
        Self { bytes, sha256 }
    }
}

struct WebGeneration {
    root: String,
    files: Vec<(String, Rc<WebFileContent>)>,
}

impl WebGeneration {
    fn inventory(&self) -> Vec<Value> {
        self.files.iter().map(|(path, content)| json!({"path": path, "bytes": content.bytes.len(), "sha256": content.sha256})).collect()
    }

    fn write_files(&self, output: &Path) -> Result<()> {
        for (path, content) in &self.files {
            // A legacy alias is independently writable after export.
            let destination = output.join(path);
            fs::create_dir_all(destination.parent().unwrap())?;
            fs::write(destination, &content.bytes)?;
        }
        Ok(())
    }
}

/// The generation and each legacy destination share their in-memory bytes and digest.
fn seal_web_generation(files: Vec<(String, Vec<u8>)>, index: &str) -> Result<WebGeneration> {
    ensure!(!index.contains("<base"), coded!("PLAYER_BASE_CONFLICT", "template must not supply a base element"));
    let mut files: Vec<_> = files.into_iter().map(|(path, bytes)| (path, Rc::new(WebFileContent::new(bytes)))).collect();
    // Identity includes every supplied row, even when equivalent destinations coalesce below.
    let mut inventory: Vec<_> = files.iter().map(|(path, content)| (path, &content.sha256)).collect();
    inventory.sort_unstable();
    let identity = serde_json::to_vec(&(index, inventory))?;
    let root = format!("releases/{}/", digest(&identity));
    let index = replace_required(index.to_owned(), "<head>", &format!("<head><base href=\"{root}\">"))?;

    let count = files.len();
    files.reserve(count + 1);
    for i in 0..count {
        let (path, content) = &files[i];
        files.push((format!("{root}{path}"), Rc::clone(content)));
    }
    files.push(("index.html".to_owned(), Rc::new(WebFileContent::new(index.into_bytes()))));
    files.sort_by(|a, b| a.0.cmp(&b.0));
    files.dedup_by(|a, b| a.0 == b.0 && a.1.bytes == b.1.bytes);
    let mut seen = std::collections::BTreeSet::new();
    for (path, _) in &files {
        ensure!(seen.insert(path.replace('\\', "/").to_lowercase()), "export destination collision: {path}");
    }
    Ok(WebGeneration { root, files })
}

#[cfg(test)]
mod tests {
    use super::*;
    use unone_engine::MeshAsset as StaticMesh;

    #[test]
    fn the_basis_transcoder_ships_only_with_a_ktx2_asset() {
        let png = json!({"id":"texture://a","kind":"texture2d","source":"a.png"});
        assert!(!uses_ktx2(&json!({"assets":[png.clone()]})));
        assert!(uses_ktx2(&json!({"assets":[png.clone(),{"id":"texture://b","kind":"texture2d","source":"art/B.KTX2"}]})));
        assert!(uses_ktx2(&json!({"assets":[{"id":"texture://c","kind":"texture2d","source":"c","encoding":{"format":"ktx2"}}]})));
        assert!(KTX2_FILES.iter().all(|path| !WEB_FILES.contains(path)));
        // Without KTX2 assets the player keeps no import of the transcoder module it does not ship.
        let main = fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web/player/main.js")).unwrap();
        let settings = unone_engine::SystemSettings::default();
        let without = String::from_utf8(patch_player_template(main.clone(), &settings, false, false, false).unwrap()).unwrap();
        assert!(without.contains("const KTX2_IMAGE_SUPPORT = null;") && !without.contains("ktx2-transcoder.mjs"));
        let with = String::from_utf8(patch_player_template(main, &settings, false, true, false).unwrap()).unwrap();
        assert!(with.contains("../shared/ktx2-transcoder.mjs"));
    }
    #[test]
    fn package_metadata_gate_uses_generic_exact_versions_and_validates_present_maps() {
        use std::collections::BTreeMap;
        let required = BTreeMap::from([("@example/reusable-controls".into(), "7.4.2".into())]);
        validate_runtime_packages(&required, &json!({"runtime_packages":{"@example/reusable-controls":"7.4.2","@other/library":"2.0.0"}}))
            .unwrap();
        for (descriptor, found) in [
            (json!({}), "<missing>"),
            (json!({"runtime_packages":{}}), "<missing>"),
            (json!({"runtime_packages":{"@example/reusable-controls":"7.4.1"}}), "7.4.1"),
        ] {
            let message = validate_runtime_packages(&required, &descriptor).unwrap_err().to_string();
            assert!(message.contains("RUNTIME_PACKAGE_UNAVAILABLE"));
            assert!(message.contains(&format!("@example/reusable-controls: expected 7.4.2, found {found}")));
            assert!(message.contains("keep project runtime_packages declarations intact"));
        }
        validate_runtime_packages(&BTreeMap::new(), &json!({})).unwrap();
        for descriptor in [
            json!({"runtime_packages":null}),
            json!({"runtime_packages":["@example/reusable-controls"]}),
            json!({"runtime_packages":{"@example/reusable-controls":7}}),
        ] {
            // Explicit malformed metadata is not a legacy descriptor, even if
            // this project happens not to request a package.
            let error = validate_runtime_packages(&BTreeMap::new(), &descriptor).unwrap_err();
            assert!(error.to_string().contains("RUNTIME_PACKAGES_INVALID"));
        }
    }

    fn package_export_fixture(directory: &Path) -> (PathBuf, PathBuf, Value) {
        let runtime = directory.join("runtime");
        fs::create_dir(&runtime).unwrap();
        let javascript = b"// packaging fixture; not an executable runtime";
        let wasm = b"\0asm\x01\0\0\0";
        fs::write(runtime.join("fixture.js"), javascript).unwrap();
        fs::write(runtime.join("fixture.wasm"), wasm).unwrap();
        let descriptor = json!({"profile":"release","dev_tools":false,"preview_tools":false,
            "javascript":"fixture.js","javascript_sha256":digest(javascript),
            "wasm":"fixture.wasm","wasm_sha256":digest(wasm),
            "compiled_systems":unone_engine::SystemSettings::default().enabled_ids()});
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        (runtime, repo, descriptor)
    }

    #[test]
    fn direct_web_export_rejects_package_mismatch_before_loading_game_or_creating_output() {
        let directory = tempfile::tempdir().unwrap();
        let (runtime, repo, mut descriptor) = package_export_fixture(directory.path());
        let required = json!({"@example/reusable-controls":"7.4.2"});
        let project = json!({"name":"package preflight","entry_script":"missing.luau","runtime_packages":required});
        let config = serde_json::to_vec_pretty(&project).unwrap();
        fs::write(directory.path().join("project.unone.json"), &config).unwrap();
        for (index, packages) in [None, Some(json!({"@example/reusable-controls":"7.4.1"})), Some(json!({"@example/reusable-controls":7}))]
            .into_iter()
            .enumerate()
        {
            descriptor.as_object_mut().unwrap().remove("runtime_packages");
            if let Some(packages) = packages {
                descriptor["runtime_packages"] = packages;
            }
            fs::write(runtime.join("runtime.json"), serde_json::to_vec(&descriptor).unwrap()).unwrap();
            let output = directory.path().join(format!("rejected-{index}"));
            let message = web_with_templates(directory.path(), &output, Some(&runtime), false, &repo).unwrap_err().to_string();
            assert!(message.contains(if index == 2 { "RUNTIME_PACKAGES_INVALID" } else { "RUNTIME_PACKAGE_UNAVAILABLE" }), "{message}");
            assert!(!output.exists());
            assert_eq!(fs::read(directory.path().join("project.unone.json")).unwrap(), config);
        }
    }

    #[test]
    fn direct_web_export_accepts_exact_metadata_and_legacy_projects_without_package_requirements() {
        let directory = tempfile::tempdir().unwrap();
        let (runtime, repo, mut descriptor) = package_export_fixture(directory.path());
        let packages = unone_engine::compiled_runtime_packages(&unone_engine::SystemSettings::default());
        assert!(!packages.is_empty());
        fs::write(
            directory.path().join("main.luau"),
            "local Game={}\nfunction Game.start(_api) end\nfunction Game.update(_api,_dt) end\nreturn Game\n",
        )
        .unwrap();
        let config_path = directory.path().join("project.unone.json");
        fs::write(
            &config_path,
            serde_json::to_vec(&json!({"name":"exact packages","entry_script":"main.luau","runtime_packages":packages})).unwrap(),
        )
        .unwrap();
        descriptor["runtime_packages"] = serde_json::to_value(&packages).unwrap();
        fs::write(runtime.join("runtime.json"), serde_json::to_vec(&descriptor).unwrap()).unwrap();
        let output = directory.path().join("exact");
        export_and_verify(directory.path(), &output, &runtime, false, &repo);
        let payload = serde_json::from_slice::<Value>(&fs::read(output.join("content/project.json")).unwrap()).unwrap();
        assert_eq!(payload["config"]["runtime_packages"], serde_json::to_value(&packages).unwrap());
        // A production export ships production bytecode instead of entry source.
        assert!(payload.get("script").is_none());
        // Stored zlib-compressed: hosts send it as it is, and core inflates it.
        let stored = fs::read(output.join("content").join(payload["script_bytecode"]["source"].as_str().unwrap())).unwrap();
        assert_eq!(payload["script_bytecode"]["encoding"], "zlib");
        let bytecode = miniz_oxide::inflate::decompress_to_vec_zlib(&stored).unwrap();
        assert!(stored.len() < bytecode.len());
        assert_eq!(payload["script_bytecode"]["byte_length"], bytecode.len());
        assert!(payload["script_bytecode"]["format"].as_str().unwrap().contains("/o2/t0/"));

        fs::write(&config_path, serde_json::to_vec(&json!({"name":"legacy project","entry_script":"main.luau"})).unwrap()).unwrap();
        descriptor.as_object_mut().unwrap().remove("runtime_packages");
        fs::write(runtime.join("runtime.json"), serde_json::to_vec(&descriptor).unwrap()).unwrap();
        let legacy_output = directory.path().join("legacy");
        export_and_verify(directory.path(), &legacy_output, &runtime, false, &repo);
        assert!(legacy_output.join("index.html").exists());
    }

    #[test]
    fn web_export_does_not_ship_a_shared_projects_windows_gpu_memory_profile() {
        let project = tempfile::tempdir().unwrap();
        let (runtime, repo, descriptor) = package_export_fixture(project.path());
        fs::write(runtime.join("runtime.json"), serde_json::to_vec(&descriptor).unwrap()).unwrap();
        fs::write(project.path().join("project.unone.json"), br#"{"name":"shared profile fixture","entry_script":"main.luau"}"#).unwrap();
        fs::write(project.path().join("main.luau"), "return {start=function()end,update=function()end}").unwrap();
        let default = project.path().join("default");
        export_and_verify(project.path(), &default, &runtime, false, &repo);
        fs::write(project.path().join("player.presentation.json"), br#"{"windows_gpu_memory":"memory_usage"}"#).unwrap();
        let shared = project.path().join("with-windows-profile");
        export_and_verify(project.path(), &shared, &runtime, false, &repo);
        assert_eq!(
            fs::read(default.join("content/presentation.json")).unwrap(),
            fs::read(shared.join("content/presentation.json")).unwrap()
        );
    }

    #[test]
    fn production_web_exports_ship_modules_as_bytecode_and_development_exports_keep_source() {
        let directory = tempfile::tempdir().unwrap();
        let (runtime, repo, mut descriptor) = package_export_fixture(directory.path());
        let scripts = directory.path().join("scripts");
        fs::create_dir_all(scripts.join("world")).unwrap();
        fs::write(scripts.join("main.luau"), "local a=require('./world/a')\nreturn {start=function()end,update=function()end,a=a}")
            .unwrap();
        fs::write(scripts.join("world/a.luau"), "return require('../shared')").unwrap();
        fs::write(scripts.join("shared.luau"), "return {n=1}").unwrap();
        fs::write(
            directory.path().join("project.unone.json"),
            serde_json::to_vec(&json!({"name":"modules","entry_script":"scripts/main.luau"})).unwrap(),
        )
        .unwrap();
        fs::write(runtime.join("runtime.json"), serde_json::to_vec(&descriptor).unwrap()).unwrap();
        let output = directory.path().join("production");
        export_and_verify(directory.path(), &output, &runtime, false, &repo);
        let payload = serde_json::from_slice::<Value>(&fs::read(output.join("content/project.json")).unwrap()).unwrap();
        assert!(payload.get("script_modules").is_none());
        let decl = &payload["script_module_bytecode"];
        assert_eq!(decl["encoding"], "zlib");
        let bytes =
            miniz_oxide::inflate::decompress_to_vec_zlib(&fs::read(output.join("content").join(decl["source"].as_str().unwrap())).unwrap())
                .unwrap();
        assert_eq!(decl["byte_length"], bytes.len());
        assert_eq!(decl["format"], payload["script_bytecode"]["format"]);
        let lengths = decl["modules"].as_object().unwrap();
        assert_eq!(lengths.keys().map(String::as_str).collect::<Vec<_>>(), ["shared.luau", "world/a.luau"]);
        assert_eq!(lengths.values().map(|n| n.as_u64().unwrap()).sum::<u64>(), bytes.len() as u64);
        let report: Value = serde_json::from_slice(&fs::read(output.join("export.json")).unwrap()).unwrap();
        assert_eq!(report["script_sources"]["entry_sha256"], super::digest(&fs::read(scripts.join("main.luau")).unwrap()));
        assert_eq!(report["script_sources"]["modules"]["world/a.luau"], super::digest(b"return require('../shared')"));

        descriptor["preview_tools"] = json!(true);
        fs::write(runtime.join("runtime.json"), serde_json::to_vec(&descriptor).unwrap()).unwrap();
        let development = directory.path().join("development");
        export_and_verify(directory.path(), &development, &runtime, true, &repo);
        let payload = serde_json::from_slice::<Value>(&fs::read(development.join("content/project.json")).unwrap()).unwrap();
        assert!(payload.get("script_module_bytecode").is_none());
        assert_eq!(payload["script_modules"]["world/a.luau"], "return require('../shared')");
        let report: Value = serde_json::from_slice(&fs::read(development.join("export.json")).unwrap()).unwrap();
        assert!(report.get("script_sources").is_none(), "a source export carries the source itself");
    }

    #[test]
    fn an_export_says_when_its_ui_never_asks_for_the_safe_area() {
        let files = |display: Value, script: &str, module: &str| {
            let payload = json!({"config":{"display":display},"script":script,"script_modules":{"kit.luau":module}});
            vec![("content/project.json".to_string(), serde_json::to_vec(&payload).unwrap())]
        };
        let (draws, reads) = ("api.ui.setRoot(tree)", "local free=api.ui.getViewport().safeBounds");
        assert!(safe_area_unread(&files(Value::Null, draws, "return api.ui.getViewport().aspect")));
        assert!(safe_area_unread(&files(json!({"width":1280,"height":720,"aspect":"expand"}), "", draws)));
        assert!(!safe_area_unread(&files(Value::Null, draws, reads)), "a module may read it");
        assert!(!safe_area_unread(&files(Value::Null, "api.ui.setRoot({rect=api.ui.fitSafeArea(r)})", "")));
        assert!(!safe_area_unread(&files(json!({"width":1280,"height":720,"aspect":"keep"}), draws, "")), "bars keep it clear");
        assert!(!safe_area_unread(&files(Value::Null, "return {}", "")), "a game without a UI");

        let warning = safe_area_warning(&json!({"safe_area_unread":true})).unwrap();
        assert_eq!(warning.code, "SAFE_AREA_UNREAD");
        assert!(warning.explanation.contains("safeBounds") && warning.explanation.contains("fitSafeArea"));
        assert!(safe_area_warning(&json!({})).is_none());
    }

    #[test]
    fn precompiled_scripts_follow_the_runtimes_native_codegen() {
        let payload = json!({"config":{"name":"codegen","entry_script":"main.luau"},"script":"return {start=function()end,update=function()end}",
            "script_modules":{"a.luau":"return 1"}});
        for (codegen, level) in [(false, "/t0/"), (true, "/t1/")] {
            let mut files = vec![("content/project.json".to_string(), serde_json::to_vec(&payload).unwrap())];
            let sources = super::precompile_scripts(&mut files, codegen).unwrap();
            assert_eq!(
                sources,
                json!({"entry_sha256": super::digest(payload["script"].as_str().unwrap().as_bytes()),
                "modules": {"a.luau": super::digest(b"return 1")}}),
                "the publisher checks the project against these"
            );
            let compiled: Value = serde_json::from_slice(&files[0].1).unwrap();
            assert!(compiled["script_bytecode"]["format"].as_str().unwrap().contains(level));
            assert_eq!(compiled["script_module_bytecode"]["format"], compiled["script_bytecode"]["format"]);
            assert_eq!(
                files.iter().map(|(path, _)| path.as_str()).collect::<Vec<_>>(),
                ["content/project.json", "content/script.luaubc", "content/script-modules.luaubc"]
            );
        }
    }

    #[test]
    fn sdk_player_selects_only_the_matching_scripts_and_keeps_the_held_entry() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path();
        let (runtime, repo, mut descriptor) = package_export_fixture(project);
        fs::write(project.join("main.luau"), "return {start=function()end,update=function()end}").unwrap();
        fs::write(project.join("project.unone.json"), r#"{"name":"joined","entry_script":"main.luau","systems":{"ui":true,"audio":false,"save":false,"particle":false,"effekseer":false}}"#).unwrap();
        let templates = project.join("templates");
        for &path in WEB_FILES.iter().chain(["player/index.html", "developer/panel.css"].iter()) {
            let path = Path::new("web").join(path);
            fs::create_dir_all(templates.join(&path).parent().unwrap()).unwrap();
            fs::copy(repo.join(&path), templates.join(path)).unwrap();
        }
        for path in joined_files() {
            let file = templates.join("joined").join(&path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            let code = match path.as_str() {
                "player/main-1.js" => "import '../shared/common.js'; import('../renderer/three.js');",
                "player/main-9.js" => "import '../shared/common.js'; import '../developer/main.js';",
                "shared/common-1.js" => "import './core.js';",
                "renderer/three-1.js" => "export const renderer=1;",
                _ => "",
            };
            fs::write(file, code).unwrap();
        }
        for (name, development, single) in [("production", false, false), ("original", false, true), ("dev", true, false)] {
            descriptor["preview_tools"] = json!(development);
            fs::write(runtime.join("runtime.json"), descriptor.to_string()).unwrap();
            let output = project.join(name);
            let report = web_export(project, &output, Some(&runtime), development, &templates, None, single).unwrap();
            let index = fs::read_to_string(output.join("index.html")).unwrap();
            assert_eq!(index.matches(r#"<script type="module" src="web/player/main.js"></script>"#).count(), 1);
            assert!(index.contains("window.unoneContent") && index.contains("runtime/fixture.wasm"));
            let web = output.join(report["release_root"].as_str().unwrap()).join("web");
            assert_eq!(web.join("shared/canvas-ui.mjs").exists(), single);
            if single {
                continue;
            }
            assert!(web.join("shared/common-1.js.map").exists());
            assert!(fs::read_to_string(web.join("renderer/three.js")).unwrap().contains("renderer=1"));
            assert_eq!(web.join("developer/main.js").exists(), development);
            assert_eq!(index.matches("rel=\"modulepreload\"").count(), 4 + usize::from(development));
            assert!(!index.contains("spatial-gpu") && !index.contains("-worker.js"));
        }
    }

    #[test]
    fn actual_official_web_exports_have_complete_static_local_dependency_closure() {
        let dir = tempfile::tempdir().unwrap();
        let (runtime, repo, descriptor) = package_export_fixture(dir.path());
        fs::write(runtime.join("runtime.json"), serde_json::to_vec(&descriptor).unwrap()).unwrap();
        fs::write(dir.path().join("main.luau"), "return {start=function()end,update=function()end}").unwrap();
        for minimal in [false, true] {
            let systems =
                if minimal { json!({"ui":false,"particle":false,"effekseer":false,"audio":false,"save":false}) } else { json!({}) };
            fs::write(
                dir.path().join("project.unone.json"),
                serde_json::to_vec(&json!({"name":"dependency closure","entry_script":"main.luau","systems":systems})).unwrap(),
            )
            .unwrap();
            let output = dir.path().join(if minimal { "minimal" } else { "full" });
            let report = export_and_verify(dir.path(), &output, &runtime, false, &repo);
            assert_eq!(
                output.join("web/shared/ui-presentation.mjs").is_file(),
                !minimal,
                "UI-only presentation dependency follows the enabled UI inventory"
            );
            for name in ["ui-text-input.mjs", "ui-cursor.mjs", "ui-image-batch.mjs"] {
                assert_eq!(output.join("web/shared").join(name).is_file(), !minimal, "disabled UI cannot retain a dangling {name} module");
            }
            for name in [
                "player-completion.mjs",
                "player-performance-feed.mjs",
                "player-memory.mjs",
                "retained-image-generation.mjs",
                "ui-tree-publication.mjs",
                "world-field-publication.mjs",
                "world-tables.mjs",
                "entity-poses.mjs",
                "particle-rows.mjs",
                "picture-list.mjs",
            ] {
                assert!(
                    output.join("web/shared").join(name).is_file(),
                    "always-imported host dependency {name} survives the UI-disabled export"
                );
            }
            let player = fs::read_dir(output.join("web/player"))
                .unwrap()
                .map(|file| fs::read_to_string(file.unwrap().path()).unwrap())
                .collect::<String>();
            assert_eq!(player.contains("localStorage.setItem"), !minimal, "a save-disabled export neither persists nor restores saves");
            if minimal {
                let start = player.find("const createCanvasUi = () => ({").expect("the UI has a stand-in");
                let stand_in = player[start..].split("const loadPresentationFonts").next().unwrap();
                let calls: Vec<String> = [" tree.", "(tree.", "ui.tree."]
                    .iter()
                    .flat_map(|owner| player.split(owner).skip(1))
                    .map(|call| call.chars().take_while(|c| c.is_ascii_alphanumeric()).collect())
                    .collect();
                assert!(calls.iter().any(|name| name == "setDeferredFonts") && calls.iter().any(|name| name == "draw"), "{calls:?}");
                for name in calls {
                    assert!(stand_in.contains(&name), "the player calls ui.tree.{name}, which the disabled UI does not have");
                }
            }
            let renderer = fs::read_to_string(output.join("web/renderer/three.js")).unwrap();
            let world = fs::read_to_string(output.join("web/renderer/world-scene.js")).unwrap();
            assert!(
                world.contains("parts=[meshEntities,instances,particles,") && world.contains("part.contextLost(retire)"),
                "the world lets go of what its particles hold with every other part"
            );
            if minimal {
                assert!(
                    renderer.contains("const createParticleRenderer = () => ({draw(){}, clear(){}, contextLost(_retire){}, dispose(){}"),
                    "disabled particle renderer implements the same context-loss owner contract"
                );
            }
            for name in ["renderer/shader-materials.js", "renderer/instances3d.js", "renderer/bloom.js", "shared/heightfields.js"] {
                assert!(
                    fs::read_to_string(output.join("web").join(name)).unwrap().contains("contextLost(retire)"),
                    "always-included engine owner {name} implements the lifecycle consumer contract"
                );
            }
            let files = report["files"]
                .as_array()
                .unwrap()
                .iter()
                .map(|f| {
                    let path = f["path"].as_str().unwrap();
                    (path.into(), fs::read(output.join(path)).unwrap())
                })
                .collect::<Vec<_>>();
            crate::web_dependencies::validate(&files).unwrap();
        }
    }

    #[test]
    fn development_asset_usage_export_without_inventory_is_explicit_and_dependency_complete() {
        let dir = tempfile::tempdir().unwrap();
        let (runtime, repo, mut descriptor) = package_export_fixture(dir.path());
        descriptor["preview_tools"] = json!(true);
        fs::write(runtime.join("runtime.json"), serde_json::to_vec(&descriptor).unwrap()).unwrap();
        fs::write(dir.path().join("main.luau"), "return {start=function()end,update=function()end}").unwrap();
        fs::write(dir.path().join("project.unone.json"), br#"{"name":"no inventory","entry_script":"main.luau"}"#).unwrap();
        let output = dir.path().join("development");
        let report = export_and_verify(dir.path(), &output, &runtime, true, &repo);
        let index_bytes = fs::read(output.join("content/asset-usages.json")).unwrap();
        let index: Value = serde_json::from_slice(&index_bytes).unwrap();
        assert_eq!(index["version"], 1);
        assert_eq!(index["assets"], json!({}));
        for field in ["source_files", "references", "unresolved"] {
            assert_eq!(index[field], json!([]));
        }
        assert_eq!(index["scope"]["scan_complete"], false);
        assert_eq!(index["scope"]["runtime_complete"], false);
        assert!(index["scope"]["issues"][0].as_str().unwrap().contains("ASSET_MANIFEST_NOT_CONFIGURED"));
        let release = report["release_root"].as_str().unwrap();
        assert_eq!(fs::read(output.join(release).join("content/asset-usages.json")).unwrap(), index_bytes);
        let files = report["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| {
                let path = f["path"].as_str().unwrap();
                (path.into(), fs::read(output.join(path)).unwrap())
            })
            .collect::<Vec<_>>();
        assert!(crate::web_dependencies::validate(&files).unwrap() > 0);
        descriptor["preview_tools"] = json!(false);
        fs::write(runtime.join("runtime.json"), serde_json::to_vec(&descriptor).unwrap()).unwrap();
        let production = dir.path().join("production");
        export_and_verify(dir.path(), &production, &runtime, false, &repo);
        assert!(!production.join("content/asset-usages.json").exists());
        assert!(!production.join("web/developer").exists());
    }

    #[test]
    fn automatic_pictures_fall_back_before_sealing_and_an_authored_order_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path();
        let (runtime, repo, descriptor) = package_export_fixture(project);
        fs::write(runtime.join("runtime.json"), serde_json::to_vec(&descriptor).unwrap()).unwrap();
        fs::write(project.join("project.unone.json"), br#"{"name":"pictures","entry_script":"main.luau","asset_manifest":"assets.json"}"#)
            .unwrap();
        fs::write(project.join("main.luau"), "return {start=function()end,update=function()end}").unwrap();
        let assets: Vec<_> = ["a", "b"]
            .iter()
            .map(|id| {
                let source = format!("{id}.svg");
                fs::write(project.join(&source), br#"<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"/>"#).unwrap();
                json!({"id":format!("texture://{id}"),"kind":"texture2d","source":source,"bundle":"content"})
            })
            .collect();
        fs::write(project.join("assets.json"), json!({"version":1,"assets":assets}).to_string()).unwrap();
        let mut record = json!({"version":2,"adopted":true,"image_start":["gone","texture://a"],"image_order":["texture://b","gone"]});
        fs::write(project.join("player.first-pictures.json"), record.to_string()).unwrap();
        let path = project.join("player.presentation.json");
        let baseline = export_and_verify(project, &project.join("base"), &runtime, false, &repo);
        // Simulate a missing browser without opening one or changing the process PATH.
        fs::create_dir(project.join("scripts")).unwrap();
        fs::write(
            project.join("scripts/first-pictures.mjs"),
            r#"
            import {writeFileSync} from 'node:fs';
            writeFileSync(process.argv[2]+'/result.json',JSON.stringify({reason:'MEASURE_BROWSER_MISSING'}));
        "#,
        )
        .unwrap();
        let run = |name: &str, p: Value| {
            fs::write(&path, p.to_string()).unwrap();
            let output = project.join(name);
            let report = web_export(project, &output, Some(&runtime), false, &repo, Some(project), false).unwrap();
            assert_eq!(fs::read_to_string(&path).unwrap(), p.to_string());
            let inventory: Value = serde_json::from_slice(&fs::read(output.join("export.json")).unwrap()).unwrap();
            assert_eq!(inventory["total_bytes"], verify_written_inventory(&output, inventory["files"].as_array().unwrap()));
            assert!(inventory.get("first_pictures").is_none());
            let release = output.join(inventory["release_root"].as_str().unwrap());
            let bytes = fs::read(release.join("content/presentation.json")).unwrap();
            assert_eq!(bytes, fs::read(output.join("content/presentation.json")).unwrap());
            (report, fs::read_to_string(output.join("index.html")).unwrap(), serde_json::from_slice::<Value>(&bytes).unwrap())
        };
        assert_eq!(run("off", json!({"image_start_auto":false})).0, baseline);
        for list in [json!({"image_start":["texture://a"]}), json!({"image_order":[]})] {
            fs::write(&path, list.to_string()).unwrap();
            let refused = web_export(project, &project.join("own"), Some(&runtime), false, &repo, Some(project), false).unwrap_err();
            assert!(format!("{refused:#}").contains("LOAD_ORDER_REMOVED"), "{refused:#}");
        }
        let (report, page, p) = run("auto", json!({}));
        assert_eq!(report["first_pictures"]["status"], "skipped");
        assert_eq!(report["first_pictures"]["remembered"], true);
        let reason = report["first_pictures"]["reason"].as_str().unwrap();
        assert!(reason.contains("MEASURE_BROWSER_MISSING") || reason.contains("could not start Node.js"), "{reason}");
        assert_eq!(p["image_start"], json!(["texture://a"]));
        assert_eq!(p["image_order"], json!(["texture://b"]));
        assert!(page.contains(r#"as="image" href="content/a.svg""#));
        assert!(run("all", json!({"load_all_first":true,"image_keep_bytes":1024})).0.get("first_pictures").is_none());
        fs::write(project.join("player.first-pictures.json"), record.to_string().replace("true", "false")).unwrap();
        assert_eq!(run("rejected", json!({})).0["files"], baseline["files"]);
        record["version"] = json!(1);
        fs::write(project.join("player.first-pictures.json"), record.to_string()).unwrap();
        let (report, _, _) = run("old", json!({}));
        assert_eq!(report["first_pictures"]["remembered"], false);
        assert!(report["first_pictures"].get("proposed").is_none());
        assert_eq!(report["files"], baseline["files"]);
    }

    #[test]
    fn development_asset_usage_export_with_inventory_preserves_authoritative_scan() {
        let dir = tempfile::tempdir().unwrap();
        let (runtime, repo, mut descriptor) = package_export_fixture(dir.path());
        descriptor["preview_tools"] = json!(true);
        fs::write(runtime.join("runtime.json"), serde_json::to_vec(&descriptor).unwrap()).unwrap();
        fs::write(
            dir.path().join("main.luau"),
            "return {start=function(api) api.observation.set('art','texture://fixture') end,update=function()end}",
        )
        .unwrap();
        fs::write(
            dir.path().join("project.unone.json"),
            br#"{"name":"has inventory","entry_script":"main.luau","asset_manifest":"assets.json"}"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("assets.json"),
            br#"{"version":1,"assets":[{"id":"texture://fixture","source":"fixture.svg","kind":"texture2d","bundle":"content"}]}"#,
        )
        .unwrap();
        fs::write(dir.path().join("fixture.svg"), br#"<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"/>"#).unwrap();
        let expected = serde_json::to_value(unone_engine::asset_usages(dir.path(), None).value.unwrap()).unwrap();
        let output = dir.path().join("development");
        export_and_verify(dir.path(), &output, &runtime, true, &repo);
        let actual: Value = serde_json::from_slice(&fs::read(output.join("content/asset-usages.json")).unwrap()).unwrap();
        assert_eq!(actual, expected);
        assert_eq!(actual["scope"]["scan_complete"], true);
        assert_eq!(actual["assets"]["texture://fixture"], "fixture.svg");
        assert!(!actual["references"].as_array().unwrap().is_empty());
    }

    fn verify_written_inventory(output: &Path, inventory: &[Value]) -> usize {
        let mut total_bytes = 0;
        for row in inventory {
            let bytes = fs::read(output.join(row["path"].as_str().unwrap())).unwrap();
            assert_eq!(row["bytes"], bytes.len());
            assert_eq!(row["sha256"], digest(&bytes));
            total_bytes += bytes.len();
        }
        assert!(inventory.windows(2).all(|w| w[0]["path"].as_str() < w[1]["path"].as_str()));
        total_bytes
    }

    fn export_and_verify(project: &Path, output: &Path, runtime: &Path, development: bool, repo: &Path) -> Value {
        let report = web_with_templates(project, output, Some(runtime), development, repo).unwrap();
        let written: Value = serde_json::from_slice(&fs::read(output.join("export.json")).unwrap()).unwrap();
        assert_eq!(written, report);
        assert_eq!(written["total_bytes"], verify_written_inventory(output, written["files"].as_array().unwrap()));
        report
    }

    fn write_test_generation(files: Vec<(String, Vec<u8>)>, html: &str) -> (WebGeneration, tempfile::TempDir) {
        let generation = seal_web_generation(files, html).unwrap();
        let dir = tempfile::tempdir().unwrap();
        generation.write_files(dir.path()).unwrap();
        verify_written_inventory(dir.path(), &generation.inventory());
        (generation, dir)
    }

    #[test]
    fn web_generation_pins_all_resources_and_changes_on_any_input() {
        let input = vec![
            ("runtime/core.js".into(), b"js".to_vec()),
            ("runtime/core.wasm".into(), b"wasm".to_vec()),
            ("web/player/main.js".into(), b"host".to_vec()),
            ("content/project.json".into(), b"project".to_vec()),
        ];
        let html = "<html><head></head></html>";
        let (generation, dir) = write_test_generation(input.clone(), html);
        let root = &generation.root;
        assert_eq!(root, "releases/7e36e54bd4ab262ffe93b1eb8a37bd56ef1e10f3ff3a6ec885ac10e161c0b6dd/");
        assert!(fs::read_to_string(dir.path().join("index.html")).unwrap().contains(&format!("<base href=\"{root}\">")));
        assert_eq!(generation.files.len(), 2 * input.len() + 1);
        for (path, bytes) in &input {
            let find = |name: &str| &generation.files.iter().find(|(p, _)| p == name).unwrap().1;
            assert!(Rc::ptr_eq(find(path), find(&format!("{root}{path}"))));
            let alias = dir.path().join(path);
            let release = dir.path().join(root).join(path);
            assert_eq!(&fs::read(&alias).unwrap(), bytes);
            fs::write(alias, "mutable alias").unwrap();
            assert_eq!(&fs::read(release).unwrap(), bytes);
        }
        let mut reversed = input.clone();
        reversed.reverse();
        assert_eq!(&write_test_generation(reversed, html).0.root, root);
        for i in 0..input.len() {
            let mut changed = input.clone();
            changed[i].1.push(1);
            let (next, output) = write_test_generation(changed.clone(), html);
            assert_ne!(&next.root, root);
            for (path, bytes) in changed {
                assert_eq!(fs::read(output.path().join(&next.root).join(&path)).unwrap(), bytes);
                assert_eq!(fs::read(output.path().join(path)).unwrap(), bytes);
            }
        }
        assert_ne!(&write_test_generation(input.clone(), "<head>new</head>").0.root, root);
        assert!(seal_web_generation(input, "<head><base href='x'></head>").is_err());
    }

    #[test]
    fn web_generation_keeps_duplicate_identity_and_rejects_conflicting_destinations() {
        let file = ("assets/a".to_owned(), vec![1, 2, 3]);
        let html = "<head></head>";
        let (single, _dir) = write_test_generation(vec![file.clone()], html);
        let (duplicate, _dir) = write_test_generation(vec![file.clone(), file.clone()], html);
        assert_ne!(single.root, duplicate.root);
        assert_eq!(duplicate.inventory().len(), 3);
        for (collision, bytes) in [("assets/a", vec![4]), ("Assets/A", file.1.clone()), ("assets\\a", file.1.clone())] {
            assert!(seal_web_generation(vec![file.clone(), (collision.to_owned(), bytes)], html).is_err());
        }
    }
    #[test]
    fn scene_bundles_are_in_both_sealed_web_variants() {
        let dir = tempfile::tempdir().unwrap();
        let (runtime, repo, mut descriptor) = package_export_fixture(dir.path());
        let project = repo.join("examples/scenes");
        assert_eq!(fs::read(project.join("scripts/scenes.luau")).unwrap(), include_bytes!("../../../modules/scenes.luau"));
        descriptor["runtime_packages"] = json!({"@unone/ui":"0.6.0"});
        descriptor["exports"] = json!(["data_requests", "deferred_reserve"]);
        for development in [false, true] {
            descriptor["preview_tools"] = json!(development);
            fs::write(runtime.join("runtime.json"), descriptor.to_string()).unwrap();
            let out = dir.path().join(development.to_string());
            let report = export_and_verify(&project, &out, &runtime, development, &repo);
            assert_eq!(report["scenes"]["race"]["bytes"]["data"], 0);
            assert_eq!(report["fetch"]["routes"]["files"], 2);
            assert!(report["fetch"]["routes"]["kb"].as_f64().unwrap() > 0.0);
            assert_eq!(report["scenes"]["menu"]["decoded_bytes"], 640 * 360 * 4);
            assert!(report["first_pictures"]["reason"].as_str().unwrap().contains("player.scenes.json"));
            assert_eq!(report["scene_advice"], json!([]));
            assert!(image_plan_warning(&report).is_none());
            let page = fs::read_to_string(out.join("index.html")).unwrap();
            assert_eq!(page.matches(r#"name="unone-image-assets""#).count(), 1);
            assert_eq!(page.matches("'content/packs/start.bin',").count(), 1);
            assert_eq!(page.matches("'content/packs.json',").count(), 1);
            assert!(!page.contains("content/garage.png") && !page.contains("content/scenes.json") && !page.contains(".luaubc"));
            assert!(!page.contains("content/length.bin") && !page.contains("content/coast.png"));
            let release = out.join(report["release_root"].as_str().unwrap());
            assert_eq!(
                fs::read(release.join("content/image-assets.json")).unwrap(),
                include_bytes!("../../../tests/fixtures/scene-image-assets.json")
            );
            let read = |path: &str| serde_json::from_slice::<Value>(&fs::read(release.join(path)).unwrap()).unwrap();
            let p = read("content/project.json");
            assert_eq!(p["image_streams"], json!(["texture://coast"]));
            assert_eq!(p["image_groups"], json!(["coast", "garage", "routes"]));
            assert_eq!(p["data_assets"][1]["id"], "data://unone/scenes");
            let presentation = read("content/presentation.json");
            assert_eq!(presentation["image_start"], json!(["texture://garage"]));
            assert_eq!(presentation["image_order"], json!(["texture://garage"]));
            assert_eq!(presentation["image_keep_bytes"], 32 << 20);
            assert_eq!(presentation["image_ahead"], "order");
            let index = read("content/packs.json");
            assert_eq!(index["version"], 1);
            assert_eq!(index["packs"], report["packs"]);
            let mut start = if development { vec![] } else { vec!["script.luaubc", "script-modules.luaubc"] };
            start.extend(["scenes.json", "garage.png"]);
            let packs = index["packs"].as_array().unwrap();
            assert_eq!(packs.len(), 2);
            assert_eq!(packs[1]["background"], true);
            assert_eq!(packs[1]["fetch"], json!(["routes"]));
            for (row, (path, names)) in
                packs.iter().zip([("packs/start.bin", start), ("packs/routes.bin", vec!["coast.png", "length.bin"])])
            {
                assert_eq!(row["path"], path);
                let mut bytes = Vec::new();
                let mut entries = Vec::new();
                for name in names {
                    let file = fs::read(release.join("content").join(name)).unwrap();
                    entries.push((name, bytes.len(), file.len()));
                    bytes.extend(file);
                }
                assert_eq!(row["files"], json!(entries));
                assert_eq!(row["bytes"], bytes.len());
                assert_eq!(fs::read(release.join("content").join(path)).unwrap(), bytes);
            }
        }
    }

    #[test]
    fn scene_packs_can_be_disabled_and_respect_picture_settings() {
        let dir = tempfile::tempdir().unwrap();
        let (runtime, repo, descriptor) = package_export_fixture(dir.path());
        fs::write(runtime.join("runtime.json"), descriptor.to_string()).unwrap();
        let root = dir.path().join("scene");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("project.unone.json"), r#"{"name":"fixture","entry_script":"main.luau"}"#).unwrap();
        fs::write(root.join("main.luau"), "return {start=function()end,update=function()end}").unwrap();
        let run = |enabled: bool, settings: Value, name: &str| {
            let input = json!({"version":1,"packs":enabled,"bundles":{},"scenes":{"one":{"bundles":[]}},"start":"one"});
            fs::write(root.join("player.scenes.json"), input.to_string()).unwrap();
            fs::write(root.join("player.presentation.json"), settings.to_string()).unwrap();
            let out = dir.path().join(name);
            let report = export_and_verify(&root, &out, &runtime, false, &repo);
            let p: Value = serde_json::from_slice(&fs::read(out.join("content/presentation.json")).unwrap()).unwrap();
            let page = fs::read_to_string(out.join("index.html")).unwrap();
            assert_eq!(out.join("content/packs.json").exists(), enabled);
            assert_eq!(out.join("web/shared/content-packs.mjs").exists(), enabled);
            assert_eq!(report.get("packs").is_some(), enabled);
            assert_eq!(page.contains("content/script.luaubc") && page.contains("content/scenes.json"), !enabled);
            assert_eq!(page.contains("'content/packs.json',"), enabled);
            p
        };
        let off = run(false, json!({}), "off");
        assert!(off.get("image_keep_bytes").is_none() && off.get("image_ahead").is_none());
        let own = run(true, json!({"image_keep_bytes":8192,"image_ahead":"all"}), "own");
        assert_eq!(own["image_keep_bytes"], 8192);
        assert_eq!(own["image_ahead"], "all");
        assert_eq!(run(true, json!({"load_all_first":true}), "everything")["image_keep_bytes"], 32 << 20);
    }

    #[test]
    fn scenes_change_only_packaged_data_and_say_what_comes_first() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let write = |name: &str, value: Value| fs::write(root.join(name), value.to_string()).unwrap();
        write("project.unone.json", json!({"name":"test","entry_script":"main.luau","asset_manifest":"assets.json"}));
        fs::write(root.join("main.luau"), "return {start=function()end,update=function()end}").unwrap();
        let assets = json!({"assets":[
            {"kind":"data","id":"early","source":"a","encoding":{"format":"raw","mime":"application/octet-stream","decoder":"bytes","on_demand":true}},
            {"kind":"data","id":"later","source":"b"},{"kind":"data","id":"unused","source":"c"},
            {"kind":"data","id":"car","source":"d"},{"kind":"texture2d","id":"pic","source":"garage.png"}]});
        write("assets.json", assets.clone());
        for name in ["a", "b", "c", "d"] {
            fs::write(root.join(name), name).unwrap();
        }
        fs::write(root.join("garage.png"), include_bytes!("../../../examples/scenes/garage.png")).unwrap();
        write(
            "player.scenes.json",
            json!({"version":1,"start":"one","bundles":{"a":["early","pic"],"b":["early","later"]},
            "scenes":{"one":{"bundles":["a"]},"two":{"bundles":["b"]}},"loose":["car"],"budget":{"max_bytes":1}}),
        );
        let (_, _, manifest, files, scenes) = content(root).unwrap();
        assert_eq!(fs::read_to_string(root.join("assets.json")).unwrap(), assets.to_string());
        let payload: Value = serde_json::from_slice(&files.iter().find(|(p, _)| p == "content/project.json").unwrap().1).unwrap();
        for (i, late) in [false, true, false, true, false].into_iter().enumerate() {
            assert_eq!(manifest["assets"][i]["encoding"]["on_demand"] == true, late);
            if i < 4 {
                assert_eq!(payload["data_assets"][i]["on_demand"] == true, late);
            }
        }
        let mut presentation = crate::hosts::PresentationSettings::default();
        let scenes = scenes.unwrap();
        scenes.presentation(&mut presentation);
        assert_eq!(presentation.image_start.unwrap(), ["pic"]);
        assert_eq!(presentation.image_order.unwrap(), ["pic"]);
        let mut report = json!({});
        scenes.report(&mut report);
        assert_eq!(scene_warnings(&report).count(), 1);
        assert_eq!(scene_advice(&report).count(), 0);
        report["scene_advice"] = json!([{"kind":"in_no_scene","pictures":["pic"],"text":"alone"}]);
        let note = scene_advice(&report).next().unwrap();
        assert!(matches!(note.severity, unone_engine::DiagnosticSeverity::Info));
        assert_eq!((note.explanation.as_str(), &note.facts["pictures"][0]), ("alone", &json!("pic")));
        write("player.image-assets.json", json!({}));
        assert!(content(root).err().unwrap().to_string().contains("Keep player.scenes.json"));
        write("assets.json", json!({"assets":[{"id":"data://unone/scenes","kind":"data","source":"a"}]}));
        assert!(content(root).err().unwrap().to_string().contains("reserved"));
    }

    #[test]
    fn exports_carry_the_image_plans_group_names_and_refuse_an_unknown_one() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let script = "return {start=function(api) api.assets.imageGroups.preload('town') end,update=function(api) end}";
        fs::write(root.join("main.luau"), script).unwrap();
        fs::write(root.join("project.unone.json"), serde_json::to_vec(&json!({"name":"groups","entry_script":"main.luau"})).unwrap())
            .unwrap();
        let error = content(root).err().unwrap().to_string();
        assert!(error.contains("IMAGE_GROUP_UNKNOWN"), "{error}");
        fs::write(
            root.join("player.image-assets.json"),
            serde_json::to_vec(&json!({"version":1,"groups":{"town":[],"map":[]},"startup":[]})).unwrap(),
        )
        .unwrap();
        let (_, _, _, files, _) = content(root).unwrap();
        let project = &files.iter().find(|(path, _)| path == "content/project.json").unwrap().1;
        let payload: Value = serde_json::from_slice(project).unwrap();
        assert_eq!(payload["image_groups"], json!(["map", "town"]));
        assert!(payload.get("image_streams").is_none());
        assert!(payload.get("image_group_host").is_none(), "only a host that holds the images sets it");
    }

    #[test]
    fn exports_carry_individual_image_streams_separately_and_validate_the_texture_catalog() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let write = |name: &str, value: Value| fs::write(root.join(name), serde_json::to_vec(&value).unwrap()).unwrap();
        write("project.unone.json", json!({"name":"streams","entry_script":"main.luau","asset_manifest":"assets.json"}));
        fs::write(
            root.join("main.luau"),
            "return {start=function(api) api.assets.imagePreloads.preload('art') end,update=function(api) end}",
        )
        .unwrap();
        write("assets.json", json!({"version":1,"assets":[{"id":"art","kind":"texture2d","source":"art.png"}]}));
        fs::write(root.join("art.png"), b"image fixture").unwrap();
        write("player.image-assets.json", json!({"version":1,"groups":{},"streamable":["art"]}));
        let (_, _, _, files, _) = content(root).unwrap();
        let payload: Value = serde_json::from_slice(&files.iter().find(|(path, _)| path == "content/project.json").unwrap().1).unwrap();
        assert!(payload.get("image_groups").is_none());
        assert_eq!(payload["image_streams"], json!(["art"]));
        write("player.image-assets.json", json!({"version":1,"groups":{},"streamable":["typo"]}));
        assert!(content(root).err().unwrap().to_string().contains("must name a texture2d"));
    }

    #[test]
    fn web_exports_write_the_error_policy_their_variant_runs() {
        let dir = tempfile::tempdir().unwrap();
        let resolved = |declared: Option<Value>, development: bool| {
            match &declared {
                Some(policy) => {
                    fs::write(dir.path().join("player.presentation.json"), serde_json::to_vec(&json!({"error_policy":policy})).unwrap())
                        .unwrap()
                }
                None => {
                    let _ = fs::remove_file(dir.path().join("player.presentation.json"));
                }
            }
            let mut files = vec![];
            let mut presentation = append_presentation(dir.path(), &mut files).unwrap();
            let policy = resolve_error_policy(&mut presentation, &mut files, development).unwrap();
            let written: Value = serde_json::from_slice(&files.iter().find(|(p, _)| p == "content/presentation.json").unwrap().1).unwrap();
            assert_eq!(written["error_policy"], serde_json::to_value(policy).unwrap());
            written["error_policy"].clone()
        };
        let release = json!({"ui_capacity":"keep_previous","script_errors":"continue","max_consecutive_script_errors":60});
        let strict = json!({"ui_capacity":"fail","script_errors":"fail","max_consecutive_script_errors":60});
        assert_eq!(resolved(None, false), release, "a production player recovers unless the project says otherwise");
        assert_eq!(resolved(None, true), strict, "a development player fails fast like every CLI run");
        assert_eq!(
            resolved(Some(json!({"script_errors":"continue","max_consecutive_script_errors":5})), false),
            json!({"ui_capacity":"fail","script_errors":"continue","max_consecutive_script_errors":5})
        );
        assert_eq!(
            resolved(Some(json!({"ui_capacity":"keep_previous"})), true),
            strict,
            "a declaration never relaxes a development player"
        );
    }
    #[test]
    fn both_hosts_package_default_presentation_and_explicit_font() {
        let dir = tempfile::tempdir().unwrap();
        let mut files = vec![];
        append_presentation(dir.path(), &mut files).unwrap();
        assert_eq!(files[0].0, "content/presentation.json");
        fs::write(dir.path().join("font.ttf"), b"fixture-font-bytes").unwrap();
        fs::write(dir.path().join("player.presentation.json"), br#"{"ui":{"font_source":"font.ttf","font_family":"Fixture"}}"#).unwrap();
        files.clear();
        append_presentation(dir.path(), &mut files).unwrap();
        assert!(files.iter().any(|(p, b)| p == "content/font.ttf" && b == b"fixture-font-bytes"));
        fs::write(dir.path().join("player.presentation.json"), br#"{"ui":{"font_source":"font.ttf"}}"#).unwrap();
        assert!(append_presentation(dir.path(), &mut vec![]).err().unwrap().to_string().contains("UI_FONT_FAMILY_REQUIRED"));
    }
    #[test]
    fn startup_screen_packages_a_checked_logo_and_writes_it_into_the_player_page() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("brand")).unwrap();
        let png = b"\x89PNG\r\n\x1a\nrest-of-a-logo".to_vec();
        fs::write(dir.path().join("brand/logo.png"), &png).unwrap();
        let declare = |startup: Value| {
            fs::write(dir.path().join("player.presentation.json"), serde_json::to_vec(&json!({"startup":startup})).unwrap()).unwrap()
        };
        declare(json!({"logo":"brand/logo.png","background":"#F5F0E6"}));
        let mut files = vec![];
        let presentation = append_presentation(dir.path(), &mut files).unwrap();
        assert!(files.iter().any(|(path, bytes)| path == "content/brand/logo.png" && *bytes == png), "the export copies the declared logo");
        let written: Value =
            serde_json::from_slice(&files.iter().find(|(path, _)| path == "content/presentation.json").unwrap().1).unwrap();
        assert_eq!(
            written["startup"],
            json!({"logo":"brand/logo.png","background":"#F5F0E6"}),
            "the native player reads the startup screen from presentation.json"
        );
        let template = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web/player/index.html")).unwrap();
        let page = apply_startup_screen(template.clone(), presentation.startup.as_ref(), "Tea & \"Cakes\"").unwrap();
        assert!(page.contains(r#"<img class="unone-startup-logo" src="content/brand/logo.png" alt="Tea &amp; &quot;Cakes&quot;">"#));
        assert!(!page.contains("UNONE_STARTUP_LOGO") && !page.contains("aria-label=\"Unone\""), "the project logo replaces the Unone logo");
        assert!(
            page.contains("#unone-startup{--startup-bg:#f5f0e6;--startup-fg:#111827;--startup-accent:#0369a1;--startup-error:#b91c1c}"),
            "a light background gets dark text and darker bar/error colours"
        );
        assert_eq!(apply_startup_screen(template.clone(), None, "x").unwrap(), template, "undeclared keeps the Unone startup screen");
        let dark = crate::hosts::StartupScreen { background: Some("#0a0a20".into()), ..Default::default() };
        let page = apply_startup_screen(template.clone(), Some(&dark), "x").unwrap();
        assert!(
            page.contains("#unone-startup{--startup-bg:#0a0a20;--startup-fg:#f3f4f6}") && page.contains("aria-label=\"Unone\""),
            "a dark background keeps light text, the default colours and the Unone logo"
        );
        for (startup, file, code) in [
            (json!({"logo":"../logo.png"}), None, "STARTUP_LOGO_PATH_INVALID"),
            (json!({"logo":"brand/logo.gif"}), None, "STARTUP_LOGO_FORMAT_UNSUPPORTED"),
            (json!({"logo":"brand/fake.png"}), Some(b"GIF89a".to_vec()), "STARTUP_LOGO_FORMAT_UNSUPPORTED"),
            (json!({"logo":"brand/empty.svg"}), Some(Vec::new()), "STARTUP_LOGO_SIZE_INVALID"),
            (
                json!({"logo":"brand/huge.svg"}),
                Some([b"<svg>".as_slice(), &vec![b' '; crate::hosts::STARTUP_LOGO_MAX_BYTES][..]].concat()),
                "STARTUP_LOGO_SIZE_INVALID",
            ),
            (json!({"logo":"brand/absent.png"}), None, "STARTUP_LOGO_MISSING"),
            (json!({"background":"teal"}), None, "STARTUP_BACKGROUND_INVALID"),
            (json!({"background":"#12345"}), None, "STARTUP_BACKGROUND_INVALID"),
        ] {
            if let Some(bytes) = file {
                fs::write(dir.path().join(startup["logo"].as_str().unwrap()), bytes).unwrap();
            }
            declare(startup.clone());
            let error = format!("{:#}", append_presentation(dir.path(), &mut vec![]).err().unwrap());
            assert!(error.contains(code), "{startup}: {error}");
        }
        declare(json!({"logo":"brand/logo.png","title":"x"}));
        assert!(append_presentation(dir.path(), &mut vec![]).is_err(), "unknown startup fields fail");
        fs::write(dir.path().join("brand/mark.svg"), br#"<?xml version="1.0"?><svg xmlns="http://www.w3.org/2000/svg"/>"#).unwrap();
        declare(json!({"logo":"brand/mark.svg"}));
        append_presentation(dir.path(), &mut vec![]).unwrap();
    }
    #[test]
    fn shared_font_catalog_packages_faces_rejects_invalid_entries_and_hashes_bytes() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("fonts")).unwrap();
        fs::write(dir.path().join("fonts/regular.ttf"), b"regular-font").unwrap();
        fs::write(dir.path().join("fonts/bold.otf"), b"bold-font").unwrap();
        let catalog = json!({"ui":{"fonts":[
            {"family":"Fixture UI","source":"fonts/regular.ttf"},
            {"family":"Fixture UI","source":"fonts/bold.otf","weight":700}
        ]}});
        fs::write(dir.path().join("player.presentation.json"), serde_json::to_vec(&catalog).unwrap()).unwrap();
        let mut first = vec![];
        append_presentation(dir.path(), &mut first).unwrap();
        assert_eq!(first.iter().filter(|(path, _)| path.starts_with("content/fonts/")).count(), 2);
        assert!(first.iter().any(|(path, bytes)| path == "content/fonts/bold.otf" && bytes == b"bold-font"));
        let html = "<head><title>Font fixture</title></head>";
        let (first_generation, first_output) = write_test_generation(first, html);
        assert_eq!(fs::read(first_output.path().join(&first_generation.root).join("content/fonts/bold.otf")).unwrap(), b"bold-font");
        fs::write(dir.path().join("fonts/bold.otf"), b"updated-bold-font").unwrap();
        let mut second = vec![];
        append_presentation(dir.path(), &mut second).unwrap();
        let (second_generation, second_output) = write_test_generation(second, html);
        assert_ne!(first_generation.root, second_generation.root);
        assert_eq!(
            fs::read(second_output.path().join(&second_generation.root).join("content/fonts/bold.otf")).unwrap(),
            b"updated-bold-font"
        );
        for (ui, code) in [
            (
                json!({"fonts":[{"family":"Fixture","source":"fonts/regular.ttf"},{"family":"Fixture","source":"fonts/bold.otf"}]}),
                "UI_FONT_DUPLICATE",
            ),
            (json!({"fonts":[{"family":"Fixture","source":"fonts/regular.ttf","weight":99}]}), "UI_FONT_WEIGHT_INVALID"),
            (json!({"fonts":[{"family":"Fixture","source":"fonts/regular.woff2"}]}), "UI_FONT_FORMAT_UNSUPPORTED"),
            (json!({"fonts":[{"family":"Fixture","source":"../outside.ttf"}]}), "UI_FONT_PATH_INVALID"),
            (json!({"fonts":[{"family":"Fixture","source":"fonts%2fregular.ttf"}]}), "UI_FONT_PATH_INVALID"),
            (json!({"fonts":[{"family":"","source":"fonts/regular.ttf"}]}), "UI_FONT_FAMILY_INVALID"),
            (
                json!({"font_source":"fonts/regular.ttf","font_family":"Fixture","fonts":[{"family":"Fixture","source":"fonts/bold.otf"}]}),
                "UI_FONT_DUPLICATE",
            ),
        ] {
            fs::write(dir.path().join("player.presentation.json"), serde_json::to_vec(&json!({"ui":ui})).unwrap()).unwrap();
            assert!(append_presentation(dir.path(), &mut vec![]).err().unwrap().to_string().contains(code), "expected {code}");
        }
    }
    #[test]
    fn custom_renderer_packaging_is_explicit_safe_and_hashed_with_generation() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("host")).unwrap();
        fs::write(dir.path().join("host/render.mjs"), b"export const createRenderer = () => ({})").unwrap();
        let declaration = |files: Value| json!({"renderer_mode":"custom", "renderer_module":"host/render.mjs", "renderer_files":files});
        fs::write(dir.path().join("player.presentation.json"), serde_json::to_vec(&declaration(json!(["host/render.mjs"]))).unwrap())
            .unwrap();
        let mut files = vec![];
        let presentation = append_presentation(dir.path(), &mut files).unwrap();
        assert_eq!(presentation.renderer_mode, crate::hosts::RendererMode::Custom);
        assert!(files.iter().any(|(path, _)| path == "content/host/render.mjs"));
        let (generation, output) = write_test_generation(files, "<head></head>");
        let release = output.path().join(&generation.root).join("content/host/render.mjs");
        assert_eq!(fs::read(release).unwrap(), b"export const createRenderer = () => ({})");
        for invalid in [
            "../secret", "C:/secret", "/secret", "host\\render.mjs", "host//render.mjs", "host/./render.mjs", "host/%2e%2e/render.mjs",
            "render.mjs?query", "render.mjs#fragment",
        ] {
            fs::write(
                dir.path().join("player.presentation.json"),
                serde_json::to_vec(&declaration(json!(["host/render.mjs", invalid]))).unwrap(),
            )
            .unwrap();
            assert!(append_presentation(dir.path(), &mut vec![]).is_err(), "{invalid}");
        }
    }
    #[test]
    fn native_export_names_the_shader_material_that_native_players_cannot_build() {
        let files = |scene: Value| vec![("content/project.json".to_string(), serde_json::to_vec(&json!({"scene":scene})).unwrap())];
        native_shader_gate(&files(json!({}))).unwrap();
        native_shader_gate(&files(json!({"shader_materials":{}}))).unwrap();
        let glow = |body: &str| json!({"shader_materials":{"glow":{"fragment":format!("vec4 unoneShade(vec2 uv,vec4 color){{{body}}}")}}});
        native_shader_gate(&files(glow("return vec4(color.rgb*uv.x,color.a);"))).unwrap();
        let error = native_shader_gate(&files(glow("return colour;"))).unwrap_err().to_string();
        assert!(error.contains("HOST_SHADER_UNSUPPORTED") && error.contains("glow"), "{error}");

        assert!(native_shader_warnings(&json!({})).next().is_none());
        let report = json!({"native_shader_errors": native_shader_errors(&files(glow("return colour;"))).unwrap()});
        let warnings: Vec<_> = native_shader_warnings(&report).collect();
        assert_eq!((warnings.len(), warnings[0].code.as_str()), (1, "HOST_SHADER_UNSUPPORTED"));
        assert!(warnings[0].explanation.contains("glow"), "{:?}", warnings[0]);
    }
    #[test]
    fn mesh_contract_rejects_bad_topology_uvs_and_unknown_fields() {
        let valid = json!({"version":1,"positions":[0,0,0,1,0,0,0,1,0],"uvs":[0,0,1,0,0,1],"indices":[0,1,2],"texture":"texture://test"});
        serde_json::from_value::<StaticMesh>(valid.clone()).unwrap().validate().unwrap();
        for (field, value) in [("indices", json!([0, 1, 3])), ("uvs", json!([0, 1])), ("version", json!(2))] {
            let mut bad = valid.clone();
            bad[field] = value;
            assert!(serde_json::from_value::<StaticMesh>(bad).unwrap().validate().is_err());
        }
        let mut typo = valid;
        typo["postions"] = json!([]);
        assert!(serde_json::from_value::<StaticMesh>(typo).is_err());
    }
    #[test]
    fn rejects_parent_paths_and_existing_output() {
        let dir = tempfile::tempdir().unwrap();
        assert!(inside(dir.path(), "../secret").is_err());
        assert!(web(dir.path(), dir.path(), None, false, WebOptions::default()).unwrap_err().to_string().contains("already exists"));
    }
}
