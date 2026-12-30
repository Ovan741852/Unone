//! The player and renderer modules a web export ships, and the patches that
//! stub the systems a game leaves disabled.
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{fs, path::Path, process::Command};

use super::replace_required;

// Only the switches that change each template. Keep one copy of the shared code across variants.
const PLAYER: [&str; 3] = ["ui", "audio", "save"];
const RENDERER: [&str; 3] = ["ui", "particle", "effekseer"];
const SHARED: [&str; 3] = ["shared/core.js", "developer/main.js", "renderer/software-surface.js"];
const STANDALONE: [&str; 4] = ["shared/runtime-core.mjs", "shared/load-project.js", "shared/runtime-worker.js", "shared/job-worker.js"];
const DEVELOPMENT: usize = 8;
const KTX2: usize = 16;
const PACKS: usize = 32;

pub(crate) fn joined_files() -> impl Iterator<Item = String> {
    SHARED
        .map(String::from)
        .into_iter()
        .chain((0..2).map(|i| format!("shared/common-{i}.js")))
        .chain((0..64).map(|i| format!("player/main-{i}.js")))
        .chain((0..8).map(|i| format!("renderer/three-{i}.js")))
        .flat_map(|name| [format!("{name}.map"), name])
        .chain(STANDALONE.map(String::from))
}

pub(crate) fn join_scripts(files: &mut Vec<(String, Vec<u8>)>) -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    for (path, bytes) in files.iter() {
        if let Some(name) = path.strip_prefix("templates/web/")
            && (name.ends_with(".js") || name.ends_with(".mjs"))
            && !name.starts_with("vendor/")
        {
            let path = root.join(name);
            fs::create_dir_all(path.parent().unwrap())?;
            fs::write(path, bytes)?;
        }
    }
    let settings = |keys: [&str; 3], i: usize| {
        unone_engine::SystemSettings::resolve(
            &keys.into_iter().enumerate().map(|(bit, key)| (key.to_owned(), i & (1 << bit) != 0)).collect(),
        )
        .map_err(|error| anyhow::anyhow!(error.explanation))
    };
    let player = fs::read(root.join("player/main.js"))?;
    for i in 0..64 {
        let bytes = patch_player_template(player.clone(), &settings(PLAYER, i)?, i & DEVELOPMENT != 0, i & KTX2 != 0, i & PACKS != 0)?;
        let bytes = replace_required(
            String::from_utf8(bytes)?,
            "import {createThreeRenderer,THREE_LIBRARY_URL} from '../renderer/three.js';",
            "const THREE_LIBRARY_URL=new URL('../vendor/three/three.player.min.js',import.meta.url).href; async function createThreeRenderer(...args){return (await import('../renderer/three.js')).createThreeRenderer(...args);}",
        )?;
        fs::write(root.join(format!("player/main-{i}.js")), bytes)?;
    }
    let renderer = fs::read(root.join("renderer/three.js"))?;
    for i in 0..8 {
        fs::write(root.join(format!("renderer/three-{i}.js")), patch_renderer_template(renderer.clone(), &settings(RENDERER, i)?)?)?;
    }
    fs::write(root.join("build.mjs"), include_bytes!("../../../../scripts/build-player.mjs"))?;
    let built = Command::new("node").arg("build.mjs").current_dir(root).output().context("SDK_PLAYER_BUILD: Node.js required")?;
    ensure!(built.status.success(), "SDK_PLAYER_BUILD: {}", String::from_utf8_lossy(&built.stderr));
    for file in joined_files() {
        files.push((
            format!("templates/joined/{file}"),
            fs::read(root.join("out").join(&file)).with_context(|| format!("SDK_PLAYER_BUILD: {file}"))?,
        ));
    }
    Ok(())
}

pub(super) fn joined(
    repo: &Path,
    settings: &unone_engine::SystemSettings,
    development: bool,
    ktx2: bool,
    packs: bool,
    files: &mut Vec<(String, Vec<u8>)>,
) -> Result<()> {
    let mask = |keys: [&str; 3]| keys.iter().enumerate().map(|(bit, key)| (settings.is_enabled(key) as usize) << bit).sum::<usize>();
    let player = mask(PLAYER) | (development as usize * DEVELOPMENT) | (ktx2 as usize * KTX2) | (packs as usize * PACKS);
    let renderer = mask(RENDERER);
    for file in STANDALONE {
        files.push((format!("web/{file}"), fs::read(repo.join("joined").join(file))?));
    }
    let mut add = |source: &str, name: &str| -> Result<()> {
        for suffix in ["", ".map"] {
            let path = format!("{source}{suffix}");
            files.push((format!("web/{}", if suffix.is_empty() { name } else { &path }), fs::read(repo.join("joined").join(&path))?));
        }
        Ok(())
    };
    for path in SHARED {
        if development || !path.starts_with("developer/") {
            add(path, path)?;
        }
    }
    add(&format!("player/main-{player}.js"), "player/main.js")?;
    add(&format!("shared/common-{}.js", player & 1), "shared/common.js")?;
    add(&format!("renderer/three-{renderer}.js"), "renderer/three.js")
}

/// The KTX2 Worker and Basis transcoder, shipped only when an asset is a KTX2 texture.
pub(crate) const KTX2_FILES: &[&str] = &[
    "shared/ktx2-transcoder.mjs",
    "shared/ktx2-worker.js",
    "vendor/basis/basis_transcoder.js",
    "vendor/basis/basis_transcoder.wasm",
    "vendor/basis/LICENSE",
];

pub(crate) const WEB_FILES: &[&str] = &[
    "player/main.js",
    "player/playback-lifecycle.mjs",
    "player/render-world.mjs",
    "player/render-surface.mjs",
    "shared/ui-input.mjs",
    "player/host.js",
    "renderer/three.js",
    "renderer/open-surface.js",
    // Loaded by a page without WebGL only.
    "renderer/software-surface.js",
    "renderer/software-looks.js",
    "renderer/software-paint.js",
    "renderer/software-particles.js",
    "renderer/software-pictures.js",
    "renderer/software-raster.js",
    "renderer/software-view.js",
    "renderer/mesh.js",
    "renderer/projected.js",
    "renderer/ui-image-batch-prefix.js",
    "renderer/ui-gpu.js",
    "renderer/ui-text-atlas-policy.js",
    "renderer/mesh-entities.js",
    "renderer/geometry3d.js",
    "renderer/fx.js",
    "renderer/mesh-programs.js",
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
    "shared/load-all-first.mjs",
    "shared/content-packs.mjs",
    "shared/player-completion.mjs",
    "shared/player-performance-feed.mjs",
    "shared/player-memory.mjs",
    "shared/retained-image-generation.mjs",
    "shared/save-publication.mjs",
    "shared/player-seed.mjs",
    "shared/player-errors.mjs",
    "shared/ui-tree-publication.mjs",
    "shared/world-field-publication.mjs",
    "shared/world-tables.mjs",
    "shared/entity-poses.mjs",
    "shared/particle-rows.mjs",
    "shared/picture-list.mjs",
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
    "renderer/particle-overlay.js",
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
    "renderer/image-fit.js",
    "renderer/image-textures.js",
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
    "shared/image-ahead.mjs",
    "shared/image-files.mjs",
    "shared/image-staging.mjs",
    "shared/published-nodes.mjs",
    "shared/image-dimensions.mjs",
    // KTX2 textures. Its Worker and transcoder ship only with KTX2 assets: see KTX2_FILES.
    "shared/ktx2-images.mjs",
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
/// Template modules that only serve a disabled system, an uncompiled one, or development.
pub(super) fn template_unused(path: &str, settings: &unone_engine::SystemSettings, compiled: &[Value], development: bool) -> bool {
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
        || (path == "renderer/particle-overlay.js" && !settings.is_enabled("particle"))
        || (path == "renderer/effekseer.js" && !settings.is_enabled("effekseer"))
        || (path == "vendor/rapier/LICENSE" && !compiled.iter().any(|v| v == "physics3d"))
}

/// Stubs the renderer's imports of disabled systems and points it at the minified three.js build.
pub(super) fn patch_renderer_template(bytes: Vec<u8>, settings: &unone_engine::SystemSettings) -> Result<Vec<u8>> {
    let mut text = String::from_utf8(bytes)?;
    if !settings.is_enabled("particle") {
        text = replace_required(
            text,
            "import { createParticleRenderer } from \"./particles.js?build=particle-fx-v1\";",
            "const createParticleRenderer = () => ({draw(){}, clear(){}, contextLost(_retire){}, dispose(){}, count:0,debugBatches:[],metrics:()=>({groups:0,capacity:0,instance_buffer_bytes:0,compactions:0})});",
        )?;
        text = replace_required(
            text,
            "import {createParticleOverlay} from './particle-overlay.js';",
            "const createParticleOverlay = () => null;",
        )?;
    }
    if !settings.is_enabled("effekseer") {
        text = replace_required(text, "import {createEffects} from './effekseer.js';", "const createEffects = async () => null;")?;
    }
    if !settings.is_enabled("ui") {
        text = replace_required(text, "import {createGpuUi} from './ui-gpu.js';", "const createGpuUi = () => null;")?;
    }
    Ok(text.replace("../vendor/three/three.module.js", "../vendor/three/three.player.min.js").into_bytes())
}

/// Stubs the player's imports of disabled systems and fills its profiling and
/// developer hooks for this variant.
pub(super) fn patch_player_template(
    bytes: Vec<u8>,
    settings: &unone_engine::SystemSettings,
    development: bool,
    ktx2: bool,
    packs: bool,
) -> Result<Vec<u8>> {
    let mut text = String::from_utf8(bytes)?;
    if !packs {
        text =
            replace_required(text, "import {createContentPacks} from '../shared/content-packs.mjs';", "const createContentPacks = null;")?;
    }
    if !ktx2 {
        text = replace_required(
            text,
            "import {KTX2_IMAGE_SUPPORT} from '../shared/ktx2-transcoder.mjs';",
            "const KTX2_IMAGE_SUPPORT = null;",
        )?;
    }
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
            "try{saved=localStorage.getItem(key);if(host.restore)saved=await host.restore(saved);project.restored_save=JSON.parse(saved??'null');}catch(error){throw new Error(`SAVE_READ_FAILED: ${error.message}`);}",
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
        "const disabledUiCompleted = Object.freeze({status:'completed'}); const createCanvasUi = () => ({draw:()=>disabledUiCompleted,ready:async()=>{},pointer(){return false},hitTest(){return null},releaseAll(){},dispose(){},setFont(){},setDeferredFonts(){},setAssetObserver(){},invalidatePresenter(){},assetDiagnostics:()=>null,report:()=>({backend:'disabled',nodes:0,render_regions:0,assets:[],diagnostics:[]})}); const loadPresentationFonts = async () => {};",
    )?;
    let text = replace_required(
        text,
        "import {createUiTextInputHost} from '../shared/ui-text-input.mjs';",
        "const createUiTextInputHost = () => ({draw:s=>s,pointer:()=>false,routeKey:()=>false,setExternalInput(){},suspend(){},dispose(){}});",
    )?;
    let text = replace_required(
        text,
        "import {createUiCursorHost,loadCursorImage} from '../shared/ui-cursor.mjs';",
        "const createUiCursorHost = () => ({update:()=>disabledUiCompleted,ready:async()=>{},dispose(){},report:()=>({kind:'default'})}); const loadCursorImage = async () => null;",
    )?;
    let text = replace_required(
        text,
        "import {createUiScrollHost} from '../shared/ui-scroll.mjs';",
        "const createUiScrollHost = () => ({draw:s=>s,pointer:()=>false,routeKey:()=>false,routeWheel:()=>false,setExternalInput(){},cancel(){},dispose(){}});",
    )?;
    replace_required(text, "import {createUiFollow} from '../shared/ui-follow.mjs';", "const createUiFollow = () => ({resolve:s=>s});")
}

/// Development players get the profile window's code at each marker; production players get nothing there.
fn fill_profile_markers(mut text: String, development: bool) -> Result<String> {
    for (marker, code) in [
        ("/* PROFILE_IMPORT */", "import {createProfileWindow} from '../shared/profile-window.js';"),
        ("/* PROFILE_INIT */", "const profileWindow=createProfileWindow();"),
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
        ("/* PROFILE_WAKE */", "onWake:span=>profileWindow.wake(span),"),
        ("/* PROFILE_ERROR */", "profileWindow.stop({dropped_steps:scheduler?.totalDroppedSteps??0});"),
    ] {
        text = replace_required(text, marker, if development { code } else { "" })?;
    }
    Ok(text)
}

/// Development players connect the developer panel at its markers; production players drop the markers.
fn fill_developer_markers(text: String, development: bool) -> String {
    if development {
        text.replace("/* DEVELOPER_IMPORT */", "import {createDeveloper} from '../developer/main.js';\nconst developer=createDeveloper();").replace("/* DEVELOPER_FAIL */", "developer.failed(error,snapshot?.world?.frame??null);").replace("/* DEVELOPER_CONNECT */", "developer.connect({profileWindow,getSnapshot:()=>snapshot,acceptSnapshot,coreRequest,setTransport,restart,backendReport:()=>backend.report(),getStats:()=>({...lastStats,dropped_steps:scheduler?.totalDroppedSteps??0}),getBoot:()=>metrics,draw,getRendererImages:()=>renderer.images?.()??null,getImageFit:()=>renderer.imageFit??null,getUiReport:()=>uiRenderer.report(),tick:tickOnce,releaseInput:()=>input.releaseAll(),setPaused,getPaused:()=>frozen,setBloom:value=>renderer.setBloom(value),queueInput:frame=>{manualInput=frame;}});")
    } else {
        text.replace("/* DEVELOPER_IMPORT */", "").replace("/* DEVELOPER_FAIL */", "").replace("/* DEVELOPER_CONNECT */", "")
    }
}
