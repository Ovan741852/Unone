pub(crate) const WEB_FILES: &[&str] = &[
        "player/main.js",
        "renderer/three.js",
        "renderer/webgl-desynchronized.js",
        "renderer/mesh.js",
        "renderer/projected.js",
        "renderer/ui-image-batch-prefix.js",
        "renderer/ui-gpu.js",
        "renderer/ui-text-atlas-policy.js",
        "renderer/mesh-entities.js",
        "renderer/geometry3d.js",
        "renderer/data-textures.js",
        "renderer/world-curvature.js",
        "renderer/projected-frame-shaders.js",
        "renderer/projected-frame-material.js",
        "renderer/projected-frame-draws.js",
        "renderer/projected-frame-target-query.js",
        "renderer/projected-frame-target.js",
        "renderer/projected-frame-pass.js",
        "renderer/projected-frame-profile.js",
        "renderer/projected-frame-gouraud-profile.js",
        "renderer/projected-frame-validator.js",
        "renderer/projected-frame-policy.js",
        "renderer/projected-frame-publication.js",
        "shared/projected-frame.mjs",
        "shared/projected-frame-material.mjs",
        "renderer/projected-raster.js",
        "renderer/projected-raster-target.js",
        "renderer/projected-raster-shaders.js",
        "renderer/projected-raster-policy.js",
        "renderer/projected-raster-capability.js",
        "renderer/startup-presentation-state.js",
        "renderer/projected-raster-validator.js",
        "renderer/projected-raster-profile.js",
        "renderer/projected-raster-profile-expected.js",
        "renderer/renderer-clear-lifecycle.js",
        "shared/startup-presentation.mjs",
        "shared/startup-screen.mjs",
        "shared/player-completion.mjs",
        "shared/player-performance-feed.mjs",
        "shared/player-memory.mjs",
        "shared/retained-image-generation.mjs",
        "shared/save-publication.mjs",
        "shared/player-seed.mjs",
        "shared/player-errors.mjs",
        "shared/ui-tree-publication.mjs",
        "shared/world-field-publication.mjs",
        "shared/entity-poses.mjs",
        "renderer/presentation3d.js",
        "shared/projected-geometry.js",
        "shared/projected-base64.js",
        "renderer/instances3d.js",
        "renderer/bloom.js",
        "renderer/bloom-timer.js",
        "renderer/lighting.js",
        "renderer/hdr.js",
        "renderer/effekseer.js",
        "renderer/particles.js",
        "renderer/vfx.js",
        "renderer/vfx-contract.js",
        "renderer/vfx-batch.js",
        "renderer/vfx-player.js",
        "renderer/vfx-native.js",
        "renderer/shader-materials.js",
        "renderer/link-loss.js",
        "renderer/sprite-cells.js",
        "renderer/sprite-resources.js",
        "renderer/sprite-presentation.js",
        "renderer/sprite-batches.js",
        "renderer/texture-cache-policy.js",
        "shared/ui-tree.js",
        "shared/canvas-ui.mjs",
        "shared/ui-text-input.mjs",
        "shared/ui-cursor.mjs",
        "shared/ui-style.mjs",
        "shared/ui-presentation.mjs",
        "shared/ui-image-batch.mjs",
        "shared/ui-scroll.mjs",
        "shared/ui-follow.mjs",
        "shared/ui-contract.mjs",
        "shared/ui-geometry.mjs",
        "shared/host-input.js",
        "shared/player-input.js",
        "shared/ordered-physical-events.mjs",
        "shared/ordered-physical-queue.mjs",
        "shared/ordered-physical-router.mjs",
        "shared/physical-input.js",
        "shared/network-host.mjs",
        "shared/webgpu-snapshot.js",
        "shared/heightfields.js",
        "shared/audio-playback.js",
        "shared/asset-encoding.js",
        "shared/image-dimensions.mjs",
        "shared/load-project.js",
        "shared/fixed-step-scheduler.mjs",
        "shared/async-scheduler.mjs",
        "shared/runtime-core.mjs",
        "shared/viewport-safe-area.mjs",
        "shared/sprite-resource-host.mjs",
        "shared/image-group-host.mjs",
        "shared/deferred-data-host.mjs",
        "shared/spatial-host.mjs",
        "shared/spatial-metrics.mjs",
        "shared/spatial-gpu.mjs",
        "shared/spatial.wgsl",
        "shared/runtime-backend.mjs",
        "shared/runtime-worker.js",
        "shared/job-pool.mjs",
        "shared/job-binary.mjs",
        "shared/job-worker.js",
        "shared/instance-transfer.mjs",
        "shared/presentation-interpolation.mjs",
        "shared/renderer-selection.mjs",
        "shared/presentation-policy.mjs",
        "shared/raster-diagnostics.mjs",
        "shared/profile-window.js",
        "vendor/three/three.player.min.js",
        "vendor/three/three.webgpu.js",
        "vendor/three/three.core.js",
        "vendor/three/LICENSE",
        "vendor/rapier/LICENSE",
    ];
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    rc::Rc,
};

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

use unone_engine::MeshAsset as StaticMesh;
fn inside(root: &Path, relative: &str) -> Result<PathBuf> {
    ensure!(
        !Path::new(relative).is_absolute() && !relative.split(['/', '\\']).any(|p| p == ".."),
        "unsafe content path: {relative}"
    );
    let path = root
        .join(relative)
        .canonicalize()
        .with_context(|| format!("missing content: {relative}"))?;
    ensure!(
        path.starts_with(root.canonicalize()?),
        "content escapes project: {relative}"
    );
    Ok(path)
}

fn replace_required(text: String, old: &str, new: &str) -> Result<String> {
    ensure!(
        text.matches(old).count() == 1,
        "PLAYER_MODULE_CONTRACT_CHANGED: expected exactly one {old}"
    );
    Ok(text.replacen(old, new, 1))
}

pub fn web(
    project: &Path,
    output: &Path,
    runtime: Option<&Path>,
    development: bool,
) -> Result<Value> {
    ensure!(!output.exists(), "output already exists: {}", output.display());
    let root = crate::sdk::template_root(None)?;
    web_with_templates(project, output, runtime, development, &root)
}

pub fn web_with_templates(project: &Path, output: &Path, runtime: Option<&Path>, development: bool, repo: &Path) -> Result<Value> {
    ensure!(
        !output.exists(),
        "output already exists: {}",
        output.display()
    );
    let runtime = runtime.map(Path::to_path_buf).unwrap_or_else(|| {
        project.join(if development {
            "dist/player-development-runtime"
        } else {
            "dist/player-runtime"
        })
    });
    let manifest = read_runtime_manifest(project, &runtime, development)?;
    // Select compatibility before reading/executing authored game content or
    // creating output, just as portable SDK selection does. A source exporter
    // must not pair a new package declaration with a stale cached runtime.
    let (package_config, _) = unone_engine::ProjectPaths::discover(project)
        .map_err(|error| anyhow::anyhow!(error.explanation))?;
    validate_runtime_packages(&package_config.runtime_packages, &manifest)?;
    let mut export = WebExport { project, repo, development, manifest: &manifest, files: Vec::new() };
    export.push_runtime_binaries(&runtime)?;
    let (game, game_text) = export.push_game_content()?;
    let compiled = export.compiled_systems(&game.settings)?;
    let player = export.push_presentation(&game.assets, game_text)?;
    export.files.push((
        "runtime/runtime.json".into(),
        serde_json::to_vec(&manifest)?,
    ));
    export.push_player_templates(&game.settings, compiled)?;
    if development {
        export.push_developer_files(&game.config)?;
    }
    if uses_effekseer(&game.settings, &game.assets) {
        export.push_effekseer_vendor()?;
    }
    let index = export.player_index(&player.presentation, &game.config.name)?;
    let module_dependencies=crate::web_dependencies::validate(&export.files)?;
    let generation = seal_web_generation(export.files, &index)?;
    let report = web_export_report(game, player, compiled, &generation, module_dependencies, development)?;
    // All validation and reads finish first. Remove only our newly created tree on write failure.
    write_web_export(output, &generation, &report)?;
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
            let name = self.manifest[field]
                .as_str()
                .context("runtime filename missing")?;
            ensure!(
                Path::new(name).components().count() == 1,
                "invalid runtime filename"
            );
            let bytes = fs::read(inside(runtime, name)?)?;
            ensure!(
                digest(&bytes) == self.manifest[hash],
                "runtime hash mismatch: {name}"
            );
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
        let (config, settings, assets, content) = content(self.project)?;
        ensure_on_demand_data_exports(&assets, self.manifest)?;
        // Validate the configuration actually serialized into this export as well,
        // in case authoring files changed after the early compatibility preflight.
        validate_runtime_packages(&config.runtime_packages, self.manifest)?;
        self.files.extend(content);
        // Font subsets cover the text this export ships, read before scripts become bytecode.
        let subset_requested = crate::hosts::load_presentation(self.project)?.is_some_and(|p| p.ui.subset_enabled());
        let game_text = if subset_requested { Some(crate::font_subset::collect_text(&self.files)?) } else { None };
        // Production players load the entry script and its modules precompiled with
        // their exact compiler settings; development players keep source for hot reload.
        let script_sources = if self.development { None } else {
            let native_codegen = self.manifest["cargo_features"].as_array().is_some_and(|f| f.iter().any(|v| v == "native-codegen"));
            Some(precompile_scripts(&mut self.files, native_codegen)?)
        };
        Ok((GameContent { config, settings, assets, script_sources }, game_text))
    }

    /// The systems compiled into the runtime, which must include every system the game enables.
    fn compiled_systems(&self, settings: &unone_engine::SystemSettings) -> Result<&'a [Value]> {
        let manifest: &'a Value = self.manifest;
        let compiled = manifest["compiled_systems"].as_array()
            .context("RUNTIME_CAPABILITIES_MISSING: rebuild the runtime with scripts/build-web-live.ps1 -Player -Project <project-directory>")?;
        for id in settings.enabled_ids() {
            ensure!(
                compiled.iter().any(|entry| entry.as_str() == Some(&id)),
                "SYSTEM_NOT_COMPILED: runtime does not contain {id}; rebuild with scripts/build-web-live.ps1 -Player -Project {} and pass its directory using --runtime",
                self.project.display()
            );
        }
        Ok(compiled)
    }

    /// Packages the presentation with the error policy this variant runs, then the
    /// font subset for the game's text.
    fn push_presentation(&mut self, assets: &Value, game_text: Option<crate::font_subset::GameText>) -> Result<PlayerPresentation> {
        let mut presentation = append_presentation(self.project, &mut self.files)?;
        presentation.windows_gpu_memory = None;
        let error_policy = resolve_error_policy(&mut presentation, &mut self.files, self.development)?;
        let font_subset = match game_text {
            Some(text) => crate::font_subset::apply(self.project, &presentation.ui, assets, text, &mut self.files, self.development)?,
            None => None,
        };
        Ok(PlayerPresentation { presentation, error_policy, font_subset })
    }

    /// Ships the player and renderer modules the enabled systems use, each patched for them.
    fn push_player_templates(&mut self, settings: &unone_engine::SystemSettings, compiled: &[Value]) -> Result<()> {
        for &path in WEB_FILES {
            if template_unused(path, settings, compiled, self.development) {
                continue;
            }
            let source=self.repo.join("web").join(path);
            let mut bytes = fs::read(&source).with_context(||format!("PLAYER_TEMPLATE_MISSING: {}; CLI and host templates must come from the same SDK/source revision",source.display()))?;
            if path == "renderer/three.js" {
                bytes = patch_renderer_template(bytes, settings)?;
            }
            if path == "player/main.js" {
                bytes = patch_player_template(bytes, settings, self.development)?;
            }
            self.files.push((format!("web/{path}"), bytes));
        }
        Ok(())
    }

    /// Development players also ship the asset usage index and the developer panel.
    fn push_developer_files(&mut self, config: &unone_engine::ProjectConfig) -> Result<()> {
        self.files.push(("content/asset-usages.json".into(), serde_json::to_vec(&development_asset_usage_index(self.project, config)?)?));
        for path in ["main.js", "api.js", "asset-usages.js", "panel.js", "panel.css"] {
            self.files.push((
                format!("web/developer/{path}"),
                fs::read(self.repo.join("web/developer").join(path))?,
            ));
        }
        Ok(())
    }

    fn push_effekseer_vendor(&mut self) -> Result<()> {
        for name in ["effekseer.js", "effekseer.wasm", "LICENSE"] {
            let path = format!("vendor/effekseer/{name}");
            self.files.push((
                format!("web/{path}"),
                fs::read(self.repo.join("web").join(path))?,
            ));
        }
        Ok(())
    }

    /// The player page, pointed at this runtime's script and showing the project's startup screen.
    fn player_index(&self, presentation: &crate::hosts::PresentationSettings, name: &str) -> Result<String> {
        let index = fs::read_to_string(self.repo.join("web/player/index.html"))?
            .replace("__RUNTIME_JS__", self.manifest["javascript"].as_str().unwrap());
        apply_startup_screen(index, presentation.startup.as_ref(), name)
    }
}

/// The wasm must be a real module without development sections or exports; a
/// production one must also lack the developer operation export.
fn ensure_player_wasm(bytes: &[u8], development: bool) -> Result<()> {
    ensure!(bytes.starts_with(b"\0asm\x01\0\0\0"), "invalid wasm header");
    for forbidden in [
        ".debug_info",
        "unone_web_reload_script",
        "unone_web_bundle_begin",
    ] {
        ensure!(
            !bytes
                .windows(forbidden.len())
                .any(|v| v == forbidden.as_bytes()),
            "player contains development section/export: {forbidden}"
        );
    }
    if !development {
        ensure!(
            !bytes
                .windows("unone_web_developer_request".len())
                .any(|v| v == b"unone_web_developer_request"),
            "production runtime contains developer operation export"
        );
    }
    Ok(())
}

/// A game with on-demand data assets needs a runtime that exports the data request ABI.
fn ensure_on_demand_data_exports(assets: &Value, manifest: &Value) -> Result<()> {
    if assets["assets"].as_array().is_some_and(|rows| rows.iter().any(|asset|
        asset["kind"] == "data" && asset["encoding"]["on_demand"] == true
    )) {
        for name in ["data_requests", "deferred_reserve"] {
            ensure!(
                manifest["exports"].as_array().is_some_and(|exports| exports.iter().any(|e| e.as_str() == Some(name))),
                "DATA_ASSET_RUNTIME_ABI_MISSING: rebuild the web player with support for on-demand data ({name})"
            );
        }
    }
    Ok(())
}

/// Template modules that only serve a disabled system, an uncompiled one, or development.
fn template_unused(path: &str, settings: &unone_engine::SystemSettings, compiled: &[Value], development: bool) -> bool {
    (path == "shared/profile-window.js" && !development)
        || (path == "shared/audio-playback.js" && !settings.is_enabled("audio"))
        || (path == "shared/ui-tree.js" && !settings.is_enabled("ui"))
        || (path == "shared/canvas-ui.mjs" && !settings.is_enabled("ui"))
        || (path == "shared/ui-text-input.mjs" && !settings.is_enabled("ui"))
        || (path == "shared/ui-cursor.mjs" && !settings.is_enabled("ui"))
        || (path == "shared/ui-style.mjs" && !settings.is_enabled("ui"))
        || (path == "shared/ui-presentation.mjs" && !settings.is_enabled("ui"))
        || (path == "shared/ui-image-batch.mjs" && !settings.is_enabled("ui"))
        || (path == "shared/ui-scroll.mjs" && !settings.is_enabled("ui"))
        || (path == "shared/ui-follow.mjs" && !settings.is_enabled("ui"))
        || (path == "shared/ui-contract.mjs" && !settings.is_enabled("ui"))
        || (path == "shared/ui-geometry.mjs" && !settings.is_enabled("ui"))
        || (path == "renderer/ui-gpu.js" && !settings.is_enabled("ui"))
        // VFX presentation statically imports particles even with simulation disabled.
        || (path == "renderer/effekseer.js" && !settings.is_enabled("effekseer"))
        || (path == "vendor/rapier/LICENSE" && !compiled.iter().any(|v| v == "physics3d"))
}

/// Stubs the renderer's imports of disabled systems and points it at the minified three.js build.
fn patch_renderer_template(bytes: Vec<u8>, settings: &unone_engine::SystemSettings) -> Result<Vec<u8>> {
    let mut text = String::from_utf8(bytes)?;
    if !settings.is_enabled("particle") {
        text = replace_required(
            text,
            "import { createParticleRenderer } from \"./particles.js?build=particle-fx-v1\";",
            "const createParticleRenderer = () => ({draw(){}, clear(){}, contextLost(_retire){}, dispose(){}, count:0,debugBatches:[],metrics:()=>({groups:0,capacity:0,instance_buffer_bytes:0,compactions:0})});",
        )?;
    }
    if !settings.is_enabled("effekseer") {
        text = replace_required(
            text,
            "import {createEffects} from './effekseer.js';",
            "const createEffects = async () => null;",
        )?;
    }
    if !settings.is_enabled("ui") {
        text = replace_required(text, "import {createGpuUi} from './ui-gpu.js';", "const createGpuUi = () => null;")?;
    }
    Ok(text
        .replace(
            "../vendor/three/three.module.js",
            "../vendor/three/three.player.min.js",
        )
        .into_bytes())
}

/// Stubs the player's imports of disabled systems and fills its profiling and
/// developer hooks for this variant.
fn patch_player_template(bytes: Vec<u8>, settings: &unone_engine::SystemSettings, development: bool) -> Result<Vec<u8>> {
    let mut text = String::from_utf8(bytes)?;
    if !settings.is_enabled("ui") {
        text = stub_player_ui(text)?;
    }
    if !settings.is_enabled("audio") {
        text = replace_required(
            text,
            "import {createAudioPlayback} from '../shared/audio-playback.js';",
            "const createAudioPlayback = async () => null;",
        )?;
    }
    if !settings.is_enabled("save") {
        text = replace_required(
            text,
            "const next=serializedSavePayload(snapshot);if(next!==saved){localStorage.setItem(key,next);saved=next;}",
            "",
        )?;
        text = replace_required(
            text,
            "try{saved=localStorage.getItem(key);project.restored_save=JSON.parse(saved??'null');}catch(error){throw new Error(`SAVE_READ_FAILED: ${error.message}`);}",
            "project.restored_save=null;",
        )?;
    }
    text = fill_profile_markers(text, development)?;
    Ok(fill_developer_markers(text, development).into_bytes())
}

fn stub_player_ui(text: String) -> Result<String> {
    let text = replace_required(
        text,
        "import {createCanvasUi,loadPresentationFonts} from '../shared/canvas-ui.mjs';",
        "const disabledUiCompleted = Object.freeze({status:'completed'}); const createCanvasUi = () => ({draw:()=>disabledUiCompleted,ready:async()=>{},pointer(){return false},hitTest(){return null},releaseAll(){},setFont(){},setAssetObserver(){},assetDiagnostics:()=>null,report:()=>({backend:'disabled',nodes:0,render_regions:0,assets:[],diagnostics:[]})}); const loadPresentationFonts = async () => {};",
    )?;
    let text = replace_required(text,
        "import {createUiTextInputHost} from '../shared/ui-text-input.mjs';",
        "const createUiTextInputHost = () => ({draw:s=>s,pointer:()=>false,routeKey:()=>false,setExternalInput(){},suspend(){},dispose(){}});")?;
    let text = replace_required(text,
        "import {createUiCursorHost,loadCursorImage} from '../shared/ui-cursor.mjs';",
        "const createUiCursorHost = () => ({update:()=>disabledUiCompleted,ready:async()=>{},dispose(){},report:()=>({kind:'default'})}); const loadCursorImage = async () => null;")?;
    let text = replace_required(text,
        "import {createUiScrollHost} from '../shared/ui-scroll.mjs';",
        "const createUiScrollHost = () => ({draw:s=>s,pointer:()=>false,routeKey:()=>false,routeWheel:()=>false,setExternalInput(){},cancel(){},dispose(){}});")?;
    replace_required(text,
        "import {createUiFollow} from '../shared/ui-follow.mjs';",
        "const createUiFollow = () => ({resolve:s=>s});")
}

/// Development players get the profile window's code at each marker; production players get nothing there.
fn fill_profile_markers(mut text: String, development: bool) -> Result<String> {
    for (marker, code) in [
        (
            "/* PROFILE_IMPORT */",
            "import {createProfileWindow} from '../shared/profile-window.js';",
        ),
        (
            "/* PROFILE_INIT */",
            "const profileWindow=createProfileWindow();",
        ),
        (
            "/* PROFILE_FRAME */",
            "profileWindow.frame(renderMs,{start_ms:began,frame:snapshot.world?.frame??snapshot.frame,paused:frozen});",
        ),
        ("/* PROFILE_INPUT */", "const inputEnd=performance.now();"),
        ("/* PROFILE_TICK_END */", "const tickEnd=performance.now();"),
        ("/* PROFILE_TICK */", ""),
        (
            "/* PROFILE_POST_TICK */",
            "const postEnd=performance.now();profileWindow.tick({frame:snapshot.world?.frame??snapshot.frame,start_ms:began,end_ms:postEnd,input_ms:inputEnd-began,wasm_tick_publish_ms:tickEnd-inputEnd,decode_ms:decodeEnd-tickEnd,post_tick_ms:postEnd-decodeEnd});",
        ),
        (
            "/* PROFILE_WAKE */",
            "onWake:span=>profileWindow.wake(span),",
        ),
        (
            "/* PROFILE_ERROR */",
            "profileWindow.stop({dropped_steps:scheduler?.totalDroppedSteps??0});",
        ),
    ] {
        text = replace_required(text, marker, if development { code } else { "" })?;
    }
    Ok(text)
}

/// Development players connect the developer panel at its markers; production players drop the markers.
fn fill_developer_markers(text: String, development: bool) -> String {
    if development {text.replace("/* DEVELOPER_IMPORT */", "import {createDeveloper} from '../developer/main.js';\nconst developer=createDeveloper();").replace("/* DEVELOPER_CONNECT */", "developer.connect({profileWindow,getSnapshot:()=>snapshot,acceptSnapshot,coreRequest,setTransport,restart,backendReport:()=>backend.report(),getStats:()=>({...lastStats,dropped_steps:scheduler?.totalDroppedSteps??0}),getBoot:()=>metrics,draw,tick:tickOnce,releaseInput:()=>input.releaseAll(),setPaused,getPaused:()=>frozen,setBloom:value=>renderer.setBloom(value),queueInput:frame=>{manualInput=frame;}});")} else {text.replace("/* DEVELOPER_IMPORT */", "").replace("/* DEVELOPER_CONNECT */", "")}
}

/// Effekseer's vendor files ship when the system is enabled or any asset is an Effekseer effect.
fn uses_effekseer(settings: &unone_engine::SystemSettings, assets: &Value) -> bool {
    settings.is_enabled("effekseer") || assets["assets"]
        .as_array()
        .unwrap()
        .iter()
        .any(|a| a["kind"] == "effekseer")
}

fn web_export_report(game: GameContent, player: PlayerPresentation, compiled: &[Value], generation: &WebGeneration, module_dependencies: usize, development: bool) -> Result<Value> {
    let (config, settings, presentation) = (&game.config, &game.settings, &player.presentation);
    let mut report = json!({"version":1,"project":config.name,"release_root":generation.root,"module_dependencies_checked":module_dependencies,"cache_policy":{"index.html":"no-cache, must-revalidate","releases/":"public, max-age=31536000, immutable","deployment":"publish complete generation before index; retain old generations for open clients","legacy_aliases":"unversioned files retained for existing CLI inspection tools; browser entry uses only release_root"},"enabled_systems":settings.enabled_ids(),"compiled_systems":compiled,"profile":"release","variant":if development {"development"} else {"production"},"dev_tools":false,"preview_tools":development,"renderer_mode":presentation.renderer_mode,"renderer_module":presentation.renderer_module,"renderer":if presentation.renderer_mode == crate::hosts::RendererMode::Official {"three-webgl"} else {"custom-module"},"total_bytes":generation.files.iter().map(|(_, content)| content.bytes.len()).sum::<usize>(),"files":generation.inventory()});
    report["error_policy"] = serde_json::to_value(player.error_policy)?;
    if let Some(sources) = game.script_sources { report["script_sources"] = sources; }
    if let Some(font_subset) = player.font_subset { report["font_subset"] = font_subset; }
    Ok(report)
}

/// Writes the sealed generation and its report, removing the output tree again if any write fails.
fn write_web_export(output: &Path, generation: &WebGeneration, report: &Value) -> Result<()> {
    fs::create_dir_all(output)?;
    let write = (|| -> Result<()> {
        generation.write_files(output)?;
        fs::write(
            output.join("export.json"),
            serde_json::to_vec_pretty(report)?,
        )?;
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
        ensure!(usage.ok, "ASSET_USAGE_INDEX_FAILED: {:?}", usage.diagnostics);
        return usage.value.context("ASSET_USAGE_INDEX_FAILED: successful scan returned no index");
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
fn validate_runtime_packages(
    required: &std::collections::BTreeMap<String, String>,
    descriptor: &Value,
) -> Result<()> {
    let available = crate::sdk::descriptor_packages(descriptor).context(
        "RUNTIME_PACKAGES_INVALID: runtime.json runtime_packages must be a string-to-string object; rebuild or select a matching runtime and keep project declarations intact",
    )?;
    let missing = crate::sdk::package_version_gaps(required, &available);
    ensure!(missing.is_empty(),
        "RUNTIME_PACKAGE_UNAVAILABLE: runtime.json package mismatches [{}]. Rebuild or select a runtime supporting every required exact package version and pass its directory using --runtime; keep project runtime_packages declarations intact",
        missing.iter().map(|(name, gap)| format!("{name}: expected {}, found {}", gap.expected, gap.found.as_deref().unwrap_or("<missing>"))).collect::<Vec<_>>().join(", ")
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn package_metadata_gate_uses_generic_exact_versions_and_validates_present_maps() {
        use std::collections::BTreeMap;
        let required = BTreeMap::from([("@example/reusable-controls".into(), "7.4.2".into())]);
        validate_runtime_packages(&required, &json!({"runtime_packages":{"@example/reusable-controls":"7.4.2","@other/library":"2.0.0"}})).unwrap();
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
        for (index, packages) in [None, Some(json!({"@example/reusable-controls":"7.4.1"})), Some(json!({"@example/reusable-controls":7}))].into_iter().enumerate() {
            descriptor.as_object_mut().unwrap().remove("runtime_packages");
            if let Some(packages) = packages { descriptor["runtime_packages"] = packages; }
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
        fs::write(directory.path().join("main.luau"), "local Game={}\nfunction Game.start(_api) end\nfunction Game.update(_api,_dt) end\nreturn Game\n").unwrap();
        let config_path = directory.path().join("project.unone.json");
        fs::write(&config_path, serde_json::to_vec(&json!({"name":"exact packages","entry_script":"main.luau","runtime_packages":packages})).unwrap()).unwrap();
        descriptor["runtime_packages"] = serde_json::to_value(&packages).unwrap();
        fs::write(runtime.join("runtime.json"), serde_json::to_vec(&descriptor).unwrap()).unwrap();
        let output = directory.path().join("exact");
        export_and_verify(directory.path(), &output, &runtime, false, &repo);
        let payload = serde_json::from_slice::<Value>(&fs::read(output.join("content/project.json")).unwrap()).unwrap();
        assert_eq!(payload["config"]["runtime_packages"], serde_json::to_value(&packages).unwrap());
        // A production export ships production bytecode instead of entry source.
        assert!(payload.get("script").is_none());
        let bytecode = fs::read(output.join("content").join(payload["script_bytecode"]["source"].as_str().unwrap())).unwrap();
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
        assert_eq!(fs::read(default.join("content/presentation.json")).unwrap(),
            fs::read(shared.join("content/presentation.json")).unwrap());
    }

    #[test]
    fn production_web_exports_ship_modules_as_bytecode_and_development_exports_keep_source() {
        let directory = tempfile::tempdir().unwrap();
        let (runtime, repo, mut descriptor) = package_export_fixture(directory.path());
        let scripts = directory.path().join("scripts");
        fs::create_dir_all(scripts.join("world")).unwrap();
        fs::write(scripts.join("main.luau"), "local a=require('./world/a')\nreturn {start=function()end,update=function()end,a=a}").unwrap();
        fs::write(scripts.join("world/a.luau"), "return require('../shared')").unwrap();
        fs::write(scripts.join("shared.luau"), "return {n=1}").unwrap();
        fs::write(directory.path().join("project.unone.json"), serde_json::to_vec(&json!({"name":"modules","entry_script":"scripts/main.luau"})).unwrap()).unwrap();
        fs::write(runtime.join("runtime.json"), serde_json::to_vec(&descriptor).unwrap()).unwrap();
        let output = directory.path().join("production");
        export_and_verify(directory.path(), &output, &runtime, false, &repo);
        let payload = serde_json::from_slice::<Value>(&fs::read(output.join("content/project.json")).unwrap()).unwrap();
        assert!(payload.get("script_modules").is_none());
        let decl = &payload["script_module_bytecode"];
        let bytes = fs::read(output.join("content").join(decl["source"].as_str().unwrap())).unwrap();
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
    fn precompiled_scripts_follow_the_runtimes_native_codegen() {
        let payload = json!({"config":{"name":"codegen","entry_script":"main.luau"},"script":"return {start=function()end,update=function()end}",
            "script_modules":{"a.luau":"return 1"}});
        for (codegen, level) in [(false, "/t0/"), (true, "/t1/")] {
            let mut files = vec![("content/project.json".to_string(), serde_json::to_vec(&payload).unwrap())];
            let sources = super::precompile_scripts(&mut files, codegen).unwrap();
            assert_eq!(sources, json!({"entry_sha256": super::digest(payload["script"].as_str().unwrap().as_bytes()),
                "modules": {"a.luau": super::digest(b"return 1")}}), "the publisher checks the project against these");
            let compiled: Value = serde_json::from_slice(&files[0].1).unwrap();
            assert!(compiled["script_bytecode"]["format"].as_str().unwrap().contains(level));
            assert_eq!(compiled["script_module_bytecode"]["format"], compiled["script_bytecode"]["format"]);
            assert_eq!(files.iter().map(|(path, _)| path.as_str()).collect::<Vec<_>>(),
                ["content/project.json", "content/script.luaubc", "content/script-modules.luaubc"]);
        }
    }

    #[test]
    fn actual_official_web_exports_have_complete_static_local_dependency_closure() {
        let dir=tempfile::tempdir().unwrap();let (runtime,repo,descriptor)=package_export_fixture(dir.path());
        fs::write(runtime.join("runtime.json"),serde_json::to_vec(&descriptor).unwrap()).unwrap();
        fs::write(dir.path().join("main.luau"),"return {start=function()end,update=function()end}").unwrap();
        for minimal in [false,true] {
            let systems=if minimal {json!({"ui":false,"particle":false,"effekseer":false,"audio":false,"save":false})}else{json!({})};
            fs::write(dir.path().join("project.unone.json"),serde_json::to_vec(&json!({"name":"dependency closure","entry_script":"main.luau","systems":systems})).unwrap()).unwrap();
            let output=dir.path().join(if minimal {"minimal"}else{"full"});
            let report=export_and_verify(dir.path(), &output, &runtime, false, &repo);
            assert_eq!(output.join("web/shared/ui-presentation.mjs").is_file(), !minimal,
                "UI-only presentation dependency follows the enabled UI inventory");
            for name in ["ui-text-input.mjs", "ui-cursor.mjs", "ui-image-batch.mjs"] {
                assert_eq!(output.join("web/shared").join(name).is_file(), !minimal,
                    "disabled UI cannot retain a dangling {name} module");
            }
            for name in ["player-completion.mjs", "player-performance-feed.mjs", "player-memory.mjs", "retained-image-generation.mjs", "ui-tree-publication.mjs", "world-field-publication.mjs", "entity-poses.mjs"] {
                assert!(output.join("web/shared").join(name).is_file(),
                    "always-imported host dependency {name} survives the UI-disabled export");
            }
            let player=fs::read_to_string(output.join("web/player/main.js")).unwrap();
            assert_eq!(player.contains("localStorage.setItem"), !minimal,
                "a save-disabled export neither persists nor restores saves");
            let renderer=fs::read_to_string(output.join("web/renderer/three.js")).unwrap();
            assert!(renderer.contains("particles.contextLost(retire);"),
                "actual renderer retains its explicit particle owner lifecycle consumer");
            if minimal {
                assert!(renderer.contains("const createParticleRenderer = () => ({draw(){}, clear(){}, contextLost(_retire){}, dispose(){}"),
                    "disabled particle renderer implements the same context-loss owner contract");
            }
            for name in ["renderer/shader-materials.js", "renderer/instances3d.js", "renderer/bloom.js", "shared/heightfields.js"] {
                assert!(fs::read_to_string(output.join("web").join(name)).unwrap().contains("contextLost(retire)"),
                    "always-included engine owner {name} implements the lifecycle consumer contract");
            }
            let files=report["files"].as_array().unwrap().iter().map(|f|{let path=f["path"].as_str().unwrap();(path.into(),fs::read(output.join(path)).unwrap())}).collect::<Vec<_>>();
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
        for field in ["source_files", "references", "unresolved"] { assert_eq!(index[field], json!([])); }
        assert_eq!(index["scope"]["scan_complete"], false);
        assert_eq!(index["scope"]["runtime_complete"], false);
        assert!(index["scope"]["issues"][0].as_str().unwrap().contains("ASSET_MANIFEST_NOT_CONFIGURED"));
        let release = report["release_root"].as_str().unwrap();
        assert_eq!(fs::read(output.join(release).join("content/asset-usages.json")).unwrap(), index_bytes);
        let files = report["files"].as_array().unwrap().iter().map(|f| {
            let path = f["path"].as_str().unwrap(); (path.into(), fs::read(output.join(path)).unwrap())
        }).collect::<Vec<_>>();
        assert!(crate::web_dependencies::validate(&files).unwrap() > 0);
        descriptor["preview_tools"] = json!(false);
        fs::write(runtime.join("runtime.json"), serde_json::to_vec(&descriptor).unwrap()).unwrap();
        let production = dir.path().join("production");
        export_and_verify(dir.path(), &production, &runtime, false, &repo);
        assert!(!production.join("content/asset-usages.json").exists());
        assert!(!production.join("web/developer").exists());
    }

    #[test]
    fn development_asset_usage_export_with_inventory_preserves_authoritative_scan() {
        let dir = tempfile::tempdir().unwrap();
        let (runtime, repo, mut descriptor) = package_export_fixture(dir.path());
        descriptor["preview_tools"] = json!(true);
        fs::write(runtime.join("runtime.json"), serde_json::to_vec(&descriptor).unwrap()).unwrap();
        fs::write(dir.path().join("main.luau"), "return {start=function(api) api.observation.set('art','texture://fixture') end,update=function()end}").unwrap();
        fs::write(dir.path().join("project.unone.json"), br#"{"name":"has inventory","entry_script":"main.luau","asset_manifest":"assets.json"}"#).unwrap();
        fs::write(dir.path().join("assets.json"), br#"{"version":1,"assets":[{"id":"texture://fixture","source":"fixture.svg","kind":"texture2d","bundle":"content"}]}"#).unwrap();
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
        let input = vec![("runtime/core.js".into(), b"js".to_vec()), ("runtime/core.wasm".into(), b"wasm".to_vec()),
            ("web/player/main.js".into(), b"host".to_vec()), ("content/project.json".into(), b"project".to_vec())];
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
    fn exports_carry_the_image_plans_group_names_and_refuse_an_unknown_one() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let script = "return {start=function(api) api.assets.imageGroups.preload('town') end,update=function(api) end}";
        fs::write(root.join("main.luau"), script).unwrap();
        fs::write(root.join("project.unone.json"), serde_json::to_vec(&json!({"name":"groups","entry_script":"main.luau"})).unwrap()).unwrap();
        let error = content(root).err().unwrap().to_string();
        assert!(error.contains("IMAGE_GROUP_UNKNOWN"), "{error}");
        fs::write(root.join("player.image-assets.json"), serde_json::to_vec(&json!({"version":1,"groups":{"town":[],"map":[]},"startup":[]})).unwrap()).unwrap();
        let (_, _, _, files) = content(root).unwrap();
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
        fs::write(root.join("main.luau"), "return {start=function(api) api.assets.imagePreloads.preload('art') end,update=function(api) end}").unwrap();
        write("assets.json", json!({"version":1,"assets":[{"id":"art","kind":"texture2d","source":"art.png"}]}));
        fs::write(root.join("art.png"), b"image fixture").unwrap();
        write("player.image-assets.json", json!({"version":1,"groups":{},"streamable":["art"]}));
        let (_, _, _, files) = content(root).unwrap();
        let payload: Value = serde_json::from_slice(&files.iter().find(|(path, _)| path == "content/project.json").unwrap().1).unwrap();
        assert!(payload.get("image_groups").is_none());
        assert_eq!(payload["image_streams"], json!(["art"]));
        write("player.image-assets.json", json!({"version":1,"groups":{},"streamable":["typo"]}));
        assert!(content(root).err().unwrap().to_string().contains("must name a texture2d"));
    }

    #[test]
    fn web_exports_write_the_error_policy_their_variant_runs() {
        let dir=tempfile::tempdir().unwrap();
        let resolved=|declared:Option<Value>,development:bool| {
            match &declared {
                Some(policy)=>fs::write(dir.path().join("player.presentation.json"),serde_json::to_vec(&json!({"error_policy":policy})).unwrap()).unwrap(),
                None=>{let _=fs::remove_file(dir.path().join("player.presentation.json"));}
            }
            let mut files=vec![];
            let mut presentation=append_presentation(dir.path(),&mut files).unwrap();
            let policy=resolve_error_policy(&mut presentation,&mut files,development).unwrap();
            let written:Value=serde_json::from_slice(&files.iter().find(|(p,_)|p=="content/presentation.json").unwrap().1).unwrap();
            assert_eq!(written["error_policy"],serde_json::to_value(policy).unwrap());
            written["error_policy"].clone()
        };
        let release=json!({"ui_capacity":"keep_previous","script_errors":"continue","max_consecutive_script_errors":60});
        let strict=json!({"ui_capacity":"fail","script_errors":"fail","max_consecutive_script_errors":60});
        assert_eq!(resolved(None,false),release,"a production player recovers unless the project says otherwise");
        assert_eq!(resolved(None,true),strict,"a development player fails fast like every CLI run");
        assert_eq!(resolved(Some(json!({"script_errors":"continue","max_consecutive_script_errors":5})),false),
            json!({"ui_capacity":"fail","script_errors":"continue","max_consecutive_script_errors":5}));
        assert_eq!(resolved(Some(json!({"ui_capacity":"keep_previous"})),true),strict,"a declaration never relaxes a development player");
    }
    #[test]
    fn both_hosts_package_default_presentation_and_explicit_font() {
        let dir=tempfile::tempdir().unwrap();let mut files=vec![];
        append_presentation(dir.path(),&mut files).unwrap();
        assert_eq!(files[0].0,"content/presentation.json");
        fs::write(dir.path().join("font.ttf"),b"fixture-font-bytes").unwrap();
        fs::write(dir.path().join("player.presentation.json"),br#"{"ui":{"font_source":"font.ttf","font_family":"Fixture"}}"#).unwrap();
        files.clear();append_presentation(dir.path(),&mut files).unwrap();
        assert!(files.iter().any(|(p,b)|p=="content/font.ttf"&&b==b"fixture-font-bytes"));
        fs::write(dir.path().join("player.presentation.json"),br#"{"ui":{"font_source":"font.ttf"}}"#).unwrap();
        assert!(append_presentation(dir.path(),&mut vec![]).err().unwrap().to_string().contains("UI_FONT_FAMILY_REQUIRED"));
    }
    #[test]
    fn startup_screen_packages_a_checked_logo_and_writes_it_into_the_player_page() {
        let dir=tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("brand")).unwrap();
        let png=b"\x89PNG\r\n\x1a\nrest-of-a-logo".to_vec();
        fs::write(dir.path().join("brand/logo.png"),&png).unwrap();
        let declare=|startup:Value|fs::write(dir.path().join("player.presentation.json"),serde_json::to_vec(&json!({"startup":startup})).unwrap()).unwrap();
        declare(json!({"logo":"brand/logo.png","background":"#F5F0E6"}));
        let mut files=vec![];let presentation=append_presentation(dir.path(),&mut files).unwrap();
        assert!(files.iter().any(|(path,bytes)|path=="content/brand/logo.png"&&*bytes==png),"the export copies the declared logo");
        let written:Value=serde_json::from_slice(&files.iter().find(|(path,_)|path=="content/presentation.json").unwrap().1).unwrap();
        assert_eq!(written["startup"],json!({"logo":"brand/logo.png","background":"#F5F0E6"}),"the native player reads the startup screen from presentation.json");
        let template=fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web/player/index.html")).unwrap();
        let page=apply_startup_screen(template.clone(),presentation.startup.as_ref(),"Tea & \"Cakes\"").unwrap();
        assert!(page.contains(r#"<img class="unone-startup-logo" src="content/brand/logo.png" alt="Tea &amp; &quot;Cakes&quot;">"#));
        assert!(!page.contains("UNONE_STARTUP_LOGO")&&!page.contains("aria-label=\"Unone\""),"the project logo replaces the Unone logo");
        assert!(page.contains("#unone-startup{--startup-bg:#f5f0e6;--startup-fg:#111827;--startup-accent:#0369a1;--startup-error:#b91c1c}"),"a light background gets dark text and darker bar/error colours");
        assert_eq!(apply_startup_screen(template.clone(),None,"x").unwrap(),template,"undeclared keeps the Unone startup screen");
        let dark=crate::hosts::StartupScreen{background:Some("#0a0a20".into()),..Default::default()};
        let page=apply_startup_screen(template.clone(),Some(&dark),"x").unwrap();
        assert!(page.contains("#unone-startup{--startup-bg:#0a0a20;--startup-fg:#f3f4f6}")&&page.contains("aria-label=\"Unone\""),"a dark background keeps light text, the default colours and the Unone logo");
        for (startup,file,code) in [
            (json!({"logo":"../logo.png"}),None,"STARTUP_LOGO_PATH_INVALID"),
            (json!({"logo":"brand/logo.gif"}),None,"STARTUP_LOGO_FORMAT_UNSUPPORTED"),
            (json!({"logo":"brand/fake.png"}),Some(b"GIF89a".to_vec()),"STARTUP_LOGO_FORMAT_UNSUPPORTED"),
            (json!({"logo":"brand/empty.svg"}),Some(Vec::new()),"STARTUP_LOGO_SIZE_INVALID"),
            (json!({"logo":"brand/huge.svg"}),Some([b"<svg>".as_slice(),&vec![b' ';crate::hosts::STARTUP_LOGO_MAX_BYTES][..]].concat()),"STARTUP_LOGO_SIZE_INVALID"),
            (json!({"logo":"brand/absent.png"}),None,"STARTUP_LOGO_MISSING"),
            (json!({"background":"teal"}),None,"STARTUP_BACKGROUND_INVALID"),
            (json!({"background":"#12345"}),None,"STARTUP_BACKGROUND_INVALID"),
        ] {
            if let Some(bytes)=file{fs::write(dir.path().join(startup["logo"].as_str().unwrap()),bytes).unwrap();}
            declare(startup.clone());
            let error=format!("{:#}",append_presentation(dir.path(),&mut vec![]).err().unwrap());
            assert!(error.contains(code),"{startup}: {error}");
        }
        declare(json!({"logo":"brand/logo.png","title":"x"}));
        assert!(append_presentation(dir.path(),&mut vec![]).is_err(),"unknown startup fields fail");
        fs::write(dir.path().join("brand/mark.svg"),br#"<?xml version="1.0"?><svg xmlns="http://www.w3.org/2000/svg"/>"#).unwrap();
        declare(json!({"logo":"brand/mark.svg"}));
        append_presentation(dir.path(),&mut vec![]).unwrap();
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
        assert_eq!(first.iter().filter(|(path,_)|path.starts_with("content/fonts/")).count(),2);
        assert!(first.iter().any(|(path,bytes)|path=="content/fonts/bold.otf"&&bytes==b"bold-font"));
        let html = "<head><title>Font fixture</title></head>";
        let (first_generation, first_output) = write_test_generation(first, html);
        assert_eq!(fs::read(first_output.path().join(&first_generation.root).join("content/fonts/bold.otf")).unwrap(), b"bold-font");
        fs::write(dir.path().join("fonts/bold.otf"), b"updated-bold-font").unwrap();
        let mut second = vec![];
        append_presentation(dir.path(), &mut second).unwrap();
        let (second_generation, second_output) = write_test_generation(second, html);
        assert_ne!(first_generation.root, second_generation.root);
        assert_eq!(fs::read(second_output.path().join(&second_generation.root).join("content/fonts/bold.otf")).unwrap(), b"updated-bold-font");
        for (ui, code) in [
            (json!({"fonts":[{"family":"Fixture","source":"fonts/regular.ttf"},{"family":"Fixture","source":"fonts/bold.otf"}]}),"UI_FONT_DUPLICATE"),
            (json!({"fonts":[{"family":"Fixture","source":"fonts/regular.ttf","weight":99}]}),"UI_FONT_WEIGHT_INVALID"),
            (json!({"fonts":[{"family":"Fixture","source":"fonts/regular.woff2"}]}),"UI_FONT_FORMAT_UNSUPPORTED"),
            (json!({"fonts":[{"family":"Fixture","source":"../outside.ttf"}]}),"UI_FONT_PATH_INVALID"),
            (json!({"fonts":[{"family":"Fixture","source":"fonts%2fregular.ttf"}]}),"UI_FONT_PATH_INVALID"),
            (json!({"fonts":[{"family":"","source":"fonts/regular.ttf"}]}),"UI_FONT_FAMILY_INVALID"),
            (json!({"font_source":"fonts/regular.ttf","font_family":"Fixture","fonts":[{"family":"Fixture","source":"fonts/bold.otf"}]}),"UI_FONT_DUPLICATE"),
        ] {
            fs::write(dir.path().join("player.presentation.json"), serde_json::to_vec(&json!({"ui":ui})).unwrap()).unwrap();
            assert!(append_presentation(dir.path(), &mut vec![]).err().unwrap().to_string().contains(code),"expected {code}");
        }
    }
    #[test]
    fn custom_renderer_packaging_is_explicit_safe_and_hashed_with_generation() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("host")).unwrap();
        fs::write(dir.path().join("host/render.mjs"), b"export const createRenderer = () => ({})").unwrap();
        let declaration = |files: Value| json!({"renderer_mode":"custom", "renderer_module":"host/render.mjs", "renderer_files":files});
        fs::write(dir.path().join("player.presentation.json"), serde_json::to_vec(&declaration(json!(["host/render.mjs"]))).unwrap()).unwrap();
        let mut files = vec![];
        let presentation = append_presentation(dir.path(), &mut files).unwrap();
        assert_eq!(presentation.renderer_mode, crate::hosts::RendererMode::Custom);
        assert!(files.iter().any(|(path, _)| path == "content/host/render.mjs"));
        let (generation, output) = write_test_generation(files, "<head></head>");
        let release = output.path().join(&generation.root).join("content/host/render.mjs");
        assert_eq!(fs::read(release).unwrap(), b"export const createRenderer = () => ({})");
        for invalid in ["../secret", "C:/secret", "/secret", "host\\render.mjs", "host//render.mjs", "host/./render.mjs", "host/%2e%2e/render.mjs", "render.mjs?query", "render.mjs#fragment"] {
            fs::write(dir.path().join("player.presentation.json"), serde_json::to_vec(&declaration(json!(["host/render.mjs", invalid]))).unwrap()).unwrap();
            assert!(append_presentation(dir.path(), &mut vec![]).is_err(), "{invalid}");
        }
    }
    #[test]
    fn native_export_rejects_shader_declarations_instead_of_dropping_them() {
        let files = |scene: Value| vec![("content/project.json".to_string(), serde_json::to_vec(&json!({"scene":scene})).unwrap())];
        native_shader_gate(&files(json!({}))).unwrap();
        native_shader_gate(&files(json!({"shader_materials":{}}))).unwrap();
        let error = native_shader_gate(&files(json!({"shader_materials":{"glow":{}}}))).unwrap_err();
        assert!(error.to_string().contains("HOST_SHADER_UNSUPPORTED"));
    }
    #[test]
    fn mesh_contract_rejects_bad_topology_uvs_and_unknown_fields() {
        let valid = json!({"version":1,"positions":[0,0,0,1,0,0,0,1,0],"uvs":[0,0,1,0,0,1],"indices":[0,1,2],"texture":"texture://test"});
        serde_json::from_value::<StaticMesh>(valid.clone())
            .unwrap()
            .validate()
            .unwrap();
        for (field, value) in [
            ("indices", json!([0, 1, 3])),
            ("uvs", json!([0, 1])),
            ("version", json!(2)),
        ] {
            let mut bad = valid.clone();
            bad[field] = value;
            assert!(
                serde_json::from_value::<StaticMesh>(bad)
                    .unwrap()
                    .validate()
                    .is_err()
            );
        }
        let mut typo = valid;
        typo["postions"] = json!([]);
        assert!(serde_json::from_value::<StaticMesh>(typo).is_err());
    }
    #[test]
    fn rejects_parent_paths_and_existing_output() {
        let dir = tempfile::tempdir().unwrap();
        assert!(inside(dir.path(), "../secret").is_err());
        assert!(
            web(dir.path(), dir.path(), None, false)
                .unwrap_err()
                .to_string()
                .contains("already exists")
        );
    }
}

/// Write the error policy a player runs into its presentation.json, so the
/// exported player never guesses its own variant. A development player fails
/// fast like every CLI run; a production Web or native player recovers by
/// default.
pub(crate) fn resolve_error_policy(presentation: &mut crate::hosts::PresentationSettings, files: &mut [(String, Vec<u8>)], development: bool) -> Result<unone_engine::ErrorPolicy> {
    let policy = if development { unone_engine::ErrorPolicy::strict() } else { presentation.error_policy.unwrap_or(unone_engine::ErrorPolicy::release()) };
    presentation.error_policy = Some(policy);
    let file = files.iter_mut().find(|(path, _)| path == "content/presentation.json").context("content/presentation.json missing")?;
    file.1 = serde_json::to_vec(&*presentation)?;
    Ok(policy)
}

/// Shared validated host payload and asset bytes for all player exporters.
pub(crate) fn append_presentation(project:&Path, files:&mut Vec<(String,Vec<u8>)>)->Result<crate::hosts::PresentationSettings> {
    let presentation = crate::hosts::load_presentation(project)?.unwrap_or_default();
    presentation.validate_renderer()?;
    presentation.ui.validate_fonts()?;
    for path in &presentation.renderer_files {
        validate_renderer_file_path(path)?;
        push_unique_content_file(files, format!("content/{path}"), fs::read(inside(project, path)?)?)?;
    }
    for extension in &presentation.render_extensions {
        for path in std::iter::once(&extension.module).chain(&extension.files) {
            validate_renderer_file_path(path)?;
            push_unique_content_file(files, format!("content/{path}"), fs::read(inside(project, path)?)?)?;
        }
    }
    ensure!(presentation.job_policy.max_workers<=4 && presentation.job_policy.memory_budget_mb<=1024,"JOB_POLICY_INVALID: max_workers must be 0..4 and memory_budget_mb 0..1024");
    if let Some(path)=&presentation.ui.font_source {
        append_font(project, path, files)?;
    }
    for face in &presentation.ui.fonts {
        append_font(project, &face.source, files)?;
    }
    if let Some(logo) = presentation.startup.as_ref().and_then(|startup| startup.logo.as_ref()) {
        let bytes = fs::read(inside(project, logo).with_context(|| format!("STARTUP_LOGO_MISSING: {logo}"))?)?;
        crate::hosts::validate_startup_logo(logo, &bytes)?;
        push_unique_content_file(files, format!("content/{logo}"), bytes)?;
    }
    push_unique_content_file(files, "content/presentation.json".into(), serde_json::to_vec(&presentation)?)?;
    Ok(presentation)
}

const STARTUP_LOGO_BEGIN: &str = "<!--UNONE_STARTUP_LOGO-->";
const STARTUP_LOGO_END: &str = "<!--/UNONE_STARTUP_LOGO-->";
const STARTUP_THEME: &str = "/*UNONE_STARTUP_THEME*/";

/// Writes the project's startup screen into the player page, so the logo and
/// background show before any script loads. scripts/web-export-host.mjs
/// applies the same rules for source refreshes.
pub(crate) fn apply_startup_screen(mut index: String, startup: Option<&crate::hosts::StartupScreen>, name: &str) -> Result<String> {
    let Some(startup) = startup else { return Ok(index) };
    if let Some(logo) = &startup.logo {
        ensure!(index.matches(STARTUP_LOGO_BEGIN).count() == 1 && index.matches(STARTUP_LOGO_END).count() == 1,
            "PLAYER_TEMPLATE_CONTRACT_CHANGED: expected one startup logo region");
        let (begin, end) = (index.find(STARTUP_LOGO_BEGIN).unwrap(), index.find(STARTUP_LOGO_END).unwrap() + STARTUP_LOGO_END.len());
        ensure!(begin < end, "PLAYER_TEMPLATE_CONTRACT_CHANGED: startup logo region is out of order");
        index.replace_range(begin..end, &format!("<img class=\"unone-startup-logo\" src=\"content/{}\" alt=\"{}\">", html_attribute(logo), html_attribute(name)));
    }
    if let Some(background) = &startup.background {
        // The page's own colours suit its dark default; a light background also
        // gets the theme's darker bar and error colours (unone_engine::StartupTheme).
        let theme = unone_engine::StartupTheme::for_background(Some(background)).map_err(anyhow::Error::msg)?;
        let color = unone_engine::hex_color;
        let mut css = format!("#unone-startup{{--startup-bg:{};--startup-fg:{}", color(theme.background), color(theme.foreground));
        if theme.is_light() {
            css += &format!(";--startup-accent:{};--startup-error:{}", color(theme.accent), color(theme.error));
        }
        css.push('}');
        index = replace_required(index, STARTUP_THEME, &css)?;
    }
    Ok(index)
}

fn html_attribute(value: &str) -> String {
    value.replace('&', "&amp;").replace('"', "&quot;").replace('\'', "&#39;").replace('<', "&lt;").replace('>', "&gt;")
}


fn append_font(project: &Path, path: &str, files: &mut Vec<(String, Vec<u8>)>) -> Result<()> {
    ensure!(!path.is_empty() && !path.contains(['\\', ':', '%', '?', '#']) && !path.chars().any(char::is_control)
        && !path.starts_with('/') && path.split('/').all(|part| !part.is_empty() && part != "." && part != ".."),
        "UI_FONT_PATH_INVALID: fonts must use safe project-relative forward-slash paths: {path}");
    let bytes = fs::read(inside(project, path)?)?;
    ensure!(!bytes.is_empty(), "UI_FONT_EMPTY: packaged font must not be empty: {path}");
    push_unique_content_file(files, format!("content/{path}"), bytes)
}

fn validate_renderer_file_path(path: &str) -> Result<()> {
    ensure!(!path.is_empty() && !path.contains(['\\', ':', '%', '?', '#']) && !path.chars().any(char::is_control)
        && !path.starts_with('/') && path.split('/').all(|part| !part.is_empty() && part != "." && part != ".."),
        "RENDERER_PATH_INVALID: custom renderer files must use safe project-relative forward-slash paths: {path}");
    Ok(())
}

/// Replaces the payload's entry and module sources with production bytecode
/// served beside it, so the player neither parses source out of JSON nor
/// compiles at load. Every module is compiled, required at start or not.
/// `native_codegen` must match the target runtime, whose bytecode format
/// includes its type-information level. Returns the SHA-256 of each source it
/// compiled, so tools that check an export against its project (the image
/// plan publisher) can still do so once the source is gone.
pub(crate) fn precompile_scripts(files: &mut Vec<(String, Vec<u8>)>, native_codegen: bool) -> Result<Value> {
    let index = files.iter().position(|(path, _)| path == "content/project.json").context("content/project.json missing")?;
    let mut payload: Value = serde_json::from_slice(&files[index].1)?;
    let source = payload.as_object_mut().and_then(|p| p.remove("script")).context("ENTRY_SCRIPT_MISSING")?;
    let source = source.as_str().context("ENTRY_SCRIPT_MISSING")?.to_owned();
    let mut sources = json!({"entry_sha256": digest(source.as_bytes())});
    let compiled = unone_engine::compile_production_script(&source, native_codegen)
        .map_err(|error| anyhow::anyhow!("SCRIPT_COMPILE_FAILED: {error}"))?;
    let decl = unone_engine::ScriptBytecodeDecl { source: "script.luaubc".into(), format: compiled.format, byte_length: compiled.bytes.len() };
    payload["script_bytecode"] = serde_json::to_value(&decl)?;
    let mut bytecode_files = vec![(decl.source, compiled.bytes)];
    if let Some(modules) = payload.as_object_mut().and_then(|p| p.remove("script_modules")) {
        let modules: std::collections::BTreeMap<String, String> = serde_json::from_value(modules)?;
        sources["modules"] = json!(modules.iter().map(|(path, text)| (path.clone(), digest(text.as_bytes()))).collect::<std::collections::BTreeMap<_, _>>());
        let compiled = unone_engine::compile_production_modules(&modules, native_codegen)
            .map_err(|error| anyhow::anyhow!("SCRIPT_COMPILE_FAILED: {error}"))?;
        let decl = unone_engine::ScriptModuleBytecodeDecl { source: "script-modules.luaubc".into(), format: compiled.format,
            byte_length: compiled.bytes.len(), modules: compiled.modules };
        payload["script_module_bytecode"] = serde_json::to_value(&decl)?;
        bytecode_files.push((decl.source, compiled.bytes));
    }
    let encoded = serde_json::to_vec(&payload)?;
    unone_engine::HostProject::parse(&encoded).map_err(|e| anyhow::anyhow!(e.explanation))?;
    files[index].1 = encoded;
    for (source, bytes) in bytecode_files {
        push_unique_content_file(files, format!("content/{source}"), bytes)?;
    }
    Ok(sources)
}

/// Initial engine-owned custom shader API executes on the WebGL2 player only.
/// Native exports must report the gap instead of silently dropping the effect.
pub(crate) fn native_shader_gate(files: &[(String, Vec<u8>)]) -> Result<()> {
    let Some((_, bytes)) = files.iter().find(|(path, _)| path == "content/project.json") else { return Ok(()); };
    let payload: Value = serde_json::from_slice(bytes)?;
    ensure!(payload["scene"]["shader_materials"].as_object().is_none_or(|materials| materials.is_empty()),
        "HOST_SHADER_UNSUPPORTED: scene.shader_materials currently requires the official WebGL2 player; native wgpu custom shaders are not implemented. Export --target web or remove custom shader declarations");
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
        self.files.iter().map(|(path, content)| {
            json!({"path": path, "bytes": content.bytes.len(), "sha256": content.sha256})
        }).collect()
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
    ensure!(!index.contains("<base"), "PLAYER_BASE_CONFLICT: template must not supply a base element");
    let mut files: Vec<_> = files.into_iter()
        .map(|(path, bytes)| (path, Rc::new(WebFileContent::new(bytes)))).collect();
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
fn push_unique_content_file(
    files: &mut Vec<(String, Vec<u8>)>,
    path: String,
    bytes: Vec<u8>,
) -> Result<()> {
    if let Some((_, existing)) = files.iter().find(|(existing_path, _)| existing_path == &path) {
        ensure!(
            existing == &bytes,
            "PLAYER_CONTENT_CONFLICT: {path} is referenced with different bytes"
        );
        return Ok(());
    }
    files.push((path, bytes));
    Ok(())
}

#[cfg(test)]
mod content_file_tests {
    use super::{push_unique_content_file, share_data_sources};

    #[test]
    fn shared_data_sources_keep_logical_ids_loaders_and_distinct_bytes() {
        let decl = |name: &str, loader: &str| unone_engine::DataAssetDecl {
            id: name.into(), source: format!("{name}.bin"), loader: loader.into(), on_demand: false,
        };
        let mut assets = vec![decl("a", "bytes"), decl("b", "text"), decl("c", "bytes")];
        let files = vec![
            ("content/c.bin".into(), vec![0, 2]),
            ("content/b.bin".into(), vec![0, 1]),
            ("content/a.bin".into(), vec![0, 1]),
        ];
        share_data_sources(&mut assets, &files).unwrap();
        assert_eq!(assets[0], decl("a", "bytes"));
        assert_eq!(assets[1], unone_engine::DataAssetDecl { source: "a.bin".into(), ..decl("b", "text") });
        assert_eq!(assets[2], decl("c", "bytes"));
    }

    #[test]
    fn identical_references_are_deduplicated() {
        let mut files = Vec::new();
        push_unique_content_file(&mut files, "content/shared.png".into(), vec![1, 2, 3]).unwrap();
        push_unique_content_file(&mut files, "content/shared.png".into(), vec![1, 2, 3]).unwrap();
        assert_eq!(files.len(), 1);
    }

    #[test]
    fn conflicting_references_are_rejected() {
        let mut files = Vec::new();
        push_unique_content_file(&mut files, "content/shared.png".into(), vec![1, 2, 3]).unwrap();
        let error = push_unique_content_file(&mut files, "content/shared.png".into(), vec![9]);
        assert!(error.is_err());
        assert_eq!(files.len(), 1);
    }
}

// Logical IDs and their decoders remain independent. Pick the first declared
// source for identical packaged bytes, even when their original paths differ.
fn share_data_sources(assets: &mut [unone_engine::DataAssetDecl], files: &[(String, Vec<u8>)]) -> Result<()> {
    use std::collections::HashMap;
    let packaged: HashMap<_, _> = files.iter()
        .filter_map(|(path, bytes)| Some((path.strip_prefix("content/")?, bytes.as_slice())))
        .collect();
    let mut sources = HashMap::new();
    for asset in assets {
        let bytes = *packaged.get(asset.source.as_str()).with_context(|| format!("Missing packaged data asset {}", asset.source))?;
        let source = sources.entry(bytes).or_insert_with(|| asset.source.clone());
        asset.source.clone_from(source);
    }
    Ok(())
}

type ExportContent = (unone_engine::ProjectConfig, unone_engine::SystemSettings, Value, Vec<(String, Vec<u8>)>);

pub(crate) fn content(project:&Path)->Result<ExportContent>{
    // Imported assets' files are produced before any export reads them.
    unone_engine::prepare_imports(project).map_err(|e| anyhow::anyhow!("{}: {}", e.code, e.explanation))?;
    let mut files=Vec::new();
    let (config, _) = unone_engine::ProjectPaths::discover(project)
        .map_err(|e| anyhow::anyhow!(e.explanation))?;
    let settings = unone_engine::SystemSettings::from_config(&config)
        .map_err(|e| anyhow::anyhow!(e.explanation))?;
    let scene: Value = if let Some(path) = &config.main_scene {
        serde_json::from_slice(&fs::read(inside(project, path)?)?)?
    } else {
        Value::Null
    };
    let job_sources: std::collections::BTreeMap<_,_>=config.job_scripts.iter().map(|(id,path)|Ok((id.clone(),fs::read_to_string(inside(project,path)?)?))).collect::<Result<_>>()?;
    let entry = inside(project,&config.entry_script)?;
    let script_modules = unone_engine::read_script_modules(&entry).map_err(|e| anyhow::anyhow!("{}: {}", e.code, e.explanation))?;
    let mut payload = json!({"job_sources":job_sources,"config":config,"script":fs::read_to_string(&entry)?,"scene":scene});
    if !script_modules.is_empty() { payload["script_modules"] = json!(script_modules); }
    // Every player validates api.assets.imageGroups names against the plan the
    // project declares, whether or not its host holds the images.
    let preloads = unone_engine::image_preload_declarations(project).map_err(|e| anyhow::anyhow!("{}: {}", e.code, e.explanation))?;
    if !preloads.groups.is_empty() { payload["image_groups"] = json!(preloads.groups); }
    if !preloads.streams.is_empty() { payload["image_streams"] = json!(preloads.streams); }
    // Data assets travel as content files; the payload only declares them.
    let mut asset_catalog = Vec::new();
    let mut data_assets: Vec<unone_engine::DataAssetDecl> = match &config.asset_manifest {
        Some(path) => {
            let manifest: unone_engine::AssetManifest = serde_json::from_slice(&fs::read(inside(project, path)?)?)?;
            // Only textures can back sprite resources.
            asset_catalog = manifest.assets.iter().filter(|asset| asset.kind == "texture2d")
                .map(|asset| json!({"id":asset.id,"kind":asset.kind})).collect();
            manifest.assets.iter().filter(|asset| asset.kind == "data").map(unone_engine::data_asset_decl).collect()
        },
        None => Vec::new(),
    };
    let data = data_assets.iter().filter(|asset| !asset.on_demand)
        .map(|asset| Ok((asset.id.clone(), fs::read(inside(project, &asset.source)?)?)))
        .collect::<Result<std::collections::BTreeMap<_, _>>>()?;
    if !data_assets.is_empty() {
        payload["data_assets"] = serde_json::to_value(&data_assets)?;
    }
    if !asset_catalog.is_empty() {
        payload["asset_catalog"] = serde_json::to_value(&asset_catalog)?;
    }
    // Exercise the exact player ingestion contract before creating any output.
    unone_engine::HostProject::parse(&serde_json::to_vec(&payload)?)
        .map_err(|e| anyhow::anyhow!(e.explanation))?
        .into_runtime_with_data(42, data)
        .map_err(|e| anyhow::anyhow!(e.explanation))?;
    // Players derive the catalog from content/assets.json, which they load
    // anyway; shipping a second copy would grow project.json by the manifest.
    if let Some(payload) = payload.as_object_mut() { payload.remove("asset_catalog"); }
    let assets = if let Some(path) = &config.asset_manifest {
        let assets: unone_engine::AssetManifest =
            serde_json::from_slice(&fs::read(inside(project, path)?)?)?;
        ensure!(assets.version == 1, "unsupported asset manifest version");
        for asset in &assets.assets {
            if !["texture2d", "audio", "mesh3d", "effekseer", "data"].contains(&asset.kind.as_str()) {
                bail!("PLAYER_DECODER_UNAVAILABLE: {} ({})", asset.id, asset.kind);
            }
            if asset.kind == "effekseer" {
                ensure!(
                    settings.is_enabled("effekseer"),
                    "SYSTEM_DISABLED: effekseer assets require systems.effekseer=true"
                );
                let bytes = fs::read(inside(project, &asset.source)?)?;
                ensure!(
                    bytes.starts_with(b"SKFE")
                        && bytes.get(4..8) == Some(1500_i32.to_le_bytes().as_slice()),
                    "PLAYER_DECODER_UNAVAILABLE: {} requires legacy SKFE 1500 with declared companions",
                    asset.id
                );
                let mut offset = 8usize;
                for _ in 0..6 {
                    let mut integer = || -> Result<usize> {
                        let value = i32::from_le_bytes(
                            bytes
                                .get(offset..offset + 4)
                                .context("EFFEKSEER_INVALID: truncated resource table")?
                                .try_into()?,
                        );
                        offset += 4;
                        ensure!(
                            (0..=4096).contains(&value),
                            "EFFEKSEER_INVALID: resource count/length"
                        );
                        Ok(value as usize)
                    };
                    let count = integer()?;
                    for _ in 0..count {
                        let length = i32::from_le_bytes(
                            bytes
                                .get(offset..offset + 4)
                                .context("EFFEKSEER_INVALID: resource length")?
                                .try_into()?,
                        );
                        offset += 4;
                        ensure!(
                            (1..=4096).contains(&length),
                            "EFFEKSEER_INVALID: resource name"
                        );
                        let raw = bytes
                            .get(offset..offset + length as usize * 2)
                            .context("EFFEKSEER_INVALID: truncated resource name")?;
                        offset += raw.len();
                        let name = String::from_utf16(
                            &raw.chunks_exact(2)
                                .map(|b| u16::from_le_bytes([b[0], b[1]]))
                                .collect::<Vec<_>>(),
                        )?;
                        let name = name.trim_end_matches('\0').replace('\\', "/");
                        ensure!(
                            !name.is_empty() && !name.split('/').any(|p| p == ".."),
                            "EFFEKSEER_INVALID: resource path"
                        );
                        let companion = Path::new(&asset.source)
                            .parent()
                            .unwrap()
                            .join(name)
                            .to_string_lossy()
                            .replace('\\', "/");
                        ensure!(
                            asset.files.contains(&companion),
                            "EFFEKSEER_COMPANION_MISSING: {companion}; declare it in asset.files"
                        );
                        inside(project, &companion)?;
                    }
                }
            }
            if asset.kind == "mesh3d" {
                ensure!(
                    asset.source.ends_with(".mesh.json"),
                    "PLAYER_DECODER_UNAVAILABLE: {} requires .mesh.json conversion",
                    asset.id
                );
                let data: StaticMesh =
                    serde_json::from_slice(&fs::read(inside(project, &asset.source)?)?)?;
                data.validate()?;
                ensure!(
                    assets
                        .assets
                        .iter()
                        .any(|a| a.id == data.texture && a.kind == "texture2d"),
                    "MESH_TEXTURE_MISSING: {}",
                    data.texture
                );
            }
            for path in std::iter::once(&asset.source).chain(&asset.files) {
                push_unique_content_file(
                    &mut files,
                    format!("content/{path}"),
                    fs::read(inside(project, path)?)?,
                )?;
            }
        }
        serde_json::to_value(assets)?
    } else {
        json!({"version":1,"assets":[]})
    };
    for entity in scene["entities"].as_array().into_iter().flatten() {
        if let Some(mesh) = entity["mesh3d"]["asset"].as_str() {
            ensure!(
                ["mesh://primitive/box", "mesh://primitive/sphere"].contains(&mesh)
                    || assets["assets"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|a| a["id"] == mesh && a["kind"] == "mesh3d"),
                "PLAYER_DECODER_UNAVAILABLE: mesh {mesh}; declare a supported mesh asset"
            );
        }
    }
    if !data_assets.is_empty() {
        share_data_sources(&mut data_assets, &files)?;
        payload["data_assets"] = serde_json::to_value(&data_assets)?;
    }
    push_unique_content_file(
        &mut files,
        "content/project.json".into(),
        serde_json::to_vec(&payload)?,
    )?;
    push_unique_content_file(
        &mut files,
        "content/assets.json".into(),
        serde_json::to_vec(&assets)?,
    )?;
    Ok((config,settings,assets,files))
}
