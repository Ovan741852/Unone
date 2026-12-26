//! Native player exports (Windows and Android) and the gates a native
//! runtime must pass first.
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{fs, path::Path};

use super::{hash, runtime_files, safe};

pub(super) fn native_export(
    project: &Path,
    output: &Path,
    sdk: &Path,
    runtime: &Path,
    host: &crate::hosts::Host,
    development: bool,
) -> Result<Value> {
    ensure!(!output.exists(), coded!("SDK_OUTPUT_EXISTS"));
    let staging =
        output.with_extension(format!("native-staging-{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos()));
    ensure!(!staging.exists(), coded!("SDK_STAGING_EXISTS"));
    let result = native_export_staged(project, &staging, sdk, runtime, host, development);
    match result {
        Ok(value) => {
            fs::rename(&staging, output)?;
            Ok(value)
        }
        Err(error) => {
            if staging.exists() {
                fs::remove_dir_all(&staging)?;
            }
            Err(error)
        }
    }
}
pub(super) fn native_export_staged(
    project: &Path,
    output: &Path,
    sdk: &Path,
    runtime: &Path,
    host: &crate::hosts::Host,
    development: bool,
) -> Result<Value> {
    ensure!(
        host.family == "native-wgpu" && host.exportable,
        coded!("SDK_TARGET_UNSUPPORTED", "{} is not an exportable native-wgpu packager", host.id)
    );
    ensure!(!development, coded!("NATIVE_DEVELOPMENT_VARIANT_UNAVAILABLE"));
    ensure!(!output.exists(), coded!("SDK_OUTPUT_EXISTS"));
    let (config, settings, assets, mut files, scenes) = crate::export::content(project)?;
    crate::export::native_shader_gate(&files)?;
    let mut presentation = crate::export::append_presentation(project, &mut files)?;
    if let Some(scenes) = &scenes {
        scenes.presentation(&mut presentation);
    }
    // The player holds the groups the game asks for (api.assets.groups).
    let plan = project.join(unone_engine::IMAGE_PLAN_FILE);
    if plan.is_file() {
        files.push(("content/image-assets.json".into(), fs::read(plan)?));
    }
    crate::hosts::native_wgpu_export_gate(&settings, Some(&presentation))?;
    crate::hosts::native_extension_gate(config.render_pipeline.as_ref())?;
    let metadata: Value = serde_json::from_slice(&fs::read(runtime.join("runtime.json"))?)?;
    presentation.windows_gpu_memory = windows_gpu_memory_for_target(host.id, presentation.windows_gpu_memory, &metadata)?;
    // Native players are release players: the declared or release error policy.
    let error_policy = crate::export::resolve_error_policy(&mut presentation, &mut files, false)?;
    native_asset_gate(&assets, &metadata, scenes.is_some())?;
    let safe_area_unread = crate::export::safe_area_unread(&files);
    // Native players are release builds and load the entry and modules as
    // bytecode compiled for their own codegen setting.
    let script_sources = crate::export::precompile_scripts(&mut files, metadata["native_codegen_compiled"] == true)?;
    let runtime_files = runtime_files(&metadata)?;
    if host.id == "windows" {
        for (name, _) in &runtime_files {
            files.push((name.clone(), fs::read(safe(runtime, name)?)?));
        }
    }
    let mut report = json!({"version":1,"project":config.name,"target":host.id,"family":host.family,"profile":"release","renderer_mode":"official","renderer":host.renderer,"presentation":host.presentation,"dev_tools":false,"preview_tools":false,"error_policy":error_policy,"script_sources":script_sources,"files":files.iter().map(|(p,b)|json!({"path":p,"bytes":b.len(),"sha256":hash(b)})).collect::<Vec<_>>()});
    if let Some(scenes) = scenes {
        scenes.report(&mut report);
    }
    if let Some(profile) = presentation.windows_gpu_memory {
        report[unone_engine::WindowsGpuMemory::CONFIG_KEY] = json!(profile);
    }
    if safe_area_unread {
        report["safe_area_unread"] = json!(true);
    }
    write_native_export(output, &files, &report)?;
    if host.packager == "native-activity-apk" {
        pack_android(sdk, output, runtime, host, &config.name)?;
    }
    Ok(report)
}

/// The packaged files, export.json and the shipped native player settings.
fn write_native_export(output: &Path, files: &[(String, Vec<u8>)], report: &Value) -> Result<()> {
    std::fs::create_dir_all(output)?;
    for (path, bytes) in files {
        let p = output.join(path);
        fs::create_dir_all(p.parent().unwrap())?;
        fs::write(p, bytes)?;
    }
    fs::write(output.join("export.json"), serde_json::to_vec_pretty(&report)?)?;
    fs::write(
        output.join("native-player.json"),
        // No seed: shipped native play draws one per launch (see the player's resolve_seed).
        br#"{"frames":0,"warmup":60,"headless":false,"fixed_tick":false}"#,
    )?;
    Ok(())
}

/// Package the content as an Android APK with the SDK's packager script.
fn pack_android(sdk: &Path, output: &Path, runtime: &Path, host: &crate::hosts::Host, name: &str) -> Result<()> {
    let script = safe(sdk, "scripts/pack-native-android.ps1")?;
    let status = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(script)
        .arg("-ContentRoot")
        .arg(output)
        .arg("-RuntimeRoot")
        .arg(runtime)
        .arg("-Target")
        .arg(host.id)
        .arg("-AppName")
        .arg(name)
        .output()?;
    ensure!(
        status.status.success(),
        coded!("ANDROID_PACKAGING_FAILED", "{} {}", String::from_utf8_lossy(&status.stdout), String::from_utf8_lossy(&status.stderr))
    );
    Ok(())
}

pub(super) fn native_asset_gate(assets: &Value, metadata: &Value, scenes: bool) -> Result<()> {
    for asset in assets["assets"].as_array().with_context(|| coded!("ASSETS_INVALID"))? {
        // Any runtime that says it can play sounds gets them.
        let plays_audio = || metadata["decoders"].as_array().is_some_and(|names| names.iter().any(|name| name == "audio-rodio"));
        ensure!(
            (scenes && asset["kind"] == "data")
                || ["mesh3d", "texture2d"].contains(&asset["kind"].as_str().unwrap_or(""))
                || (asset["kind"] == "audio" && plays_audio()),
            coded!("NATIVE_DECODER_UNAVAILABLE", "{}", asset["kind"])
        );
        if asset["kind"] == "texture2d" {
            // This gate admits UI sources. Mesh references are validated by the
            // player separately; SVG here does not imply a mesh texture decoder.
            let source = asset["source"].as_str().unwrap_or("");
            let extension = Path::new(source).extension().and_then(|s| s.to_str()).unwrap_or("");
            let capability = match extension.to_ascii_lowercase().as_str() {
                "png" => continue,
                "jpg" | "jpeg" => "jpeg",
                "webp" => "webp",
                "ktx2" => "ktx2",
                "svg" => "svg-static",
                _ => {
                    bail!(coded!("NATIVE_TEXTURE_FORMAT_UNSUPPORTED", "{source}; native UI supports PNG, JPEG, WebP, KTX2 and static SVG"))
                }
            };
            ensure!(
                metadata["ui"]["images"].as_array().is_some_and(|images| images.iter().any(|v| v == capability)),
                coded!(
                    "NATIVE_TEXTURE_FORMAT_UNSUPPORTED",
                    "{source}; requires a runtime advertising ui.images={capability}; use a matching runtime or PNG companion"
                )
            );
        }
    }
    Ok(())
}

pub(super) fn windows_gpu_memory_for_target(
    target: &str,
    profile: Option<unone_engine::WindowsGpuMemory>,
    metadata: &Value,
) -> Result<Option<unone_engine::WindowsGpuMemory>> {
    if target != "windows" {
        return Ok(None);
    }
    let Some(profile) = profile else {
        return Ok(None);
    };
    let key = unone_engine::WindowsGpuMemory::CONFIG_KEY;
    let capability = &metadata[key];
    let default = unone_engine::WindowsGpuMemory::default().as_str();
    let includes_profiles = capability["profiles"]
        .as_array()
        .is_some_and(|profiles| profiles.iter().any(|mode| mode == default) && profiles.iter().any(|mode| mode == profile.as_str()));
    ensure!(
        capability["config_key"] == key && capability["default"] == default && includes_profiles,
        coded!(
            "HOST_WINDOWS_GPU_MEMORY_UNSUPPORTED",
            "the selected Windows runtime does not advertise windows_gpu_memory={}; rebuild or update the Windows runtime",
            profile.as_str()
        )
    );
    Ok(Some(profile))
}

pub(super) fn native_readiness_gate(metadata: &Value) -> Result<()> {
    let readiness = metadata.get("readiness").and_then(Value::as_object).with_context(|| {
        coded!(
            "NATIVE_READY_DESCRIPTOR_UNAVAILABLE",
            "selected Windows runtime does not declare unone.native-ready.v1; rebuild or update the native runtime"
        )
    })?;
    ensure!(
        readiness.get("contract").and_then(Value::as_str) == Some("unone.native-ready.v1"),
        coded!(
            "NATIVE_READY_DESCRIPTOR_UNAVAILABLE",
            "selected Windows runtime does not declare unone.native-ready.v1; rebuild or update the native runtime"
        )
    );
    ensure!(
        readiness.get("stdout_prefix").and_then(Value::as_str) == Some("UNONE_NATIVE_READY ")
            && readiness.get("emission").and_then(Value::as_str) == Some("once_after_first_render_ok_true")
            && readiness.get("requires_surface").and_then(Value::as_bool) == Some(true)
            && readiness.get("headless").and_then(Value::as_str) == Some("never_emits"),
        coded!(
            "NATIVE_READY_DESCRIPTOR_INCOMPATIBLE",
            "Windows runtime readiness declaration is not compatible with unone.native-ready.v1; rebuild or update the native runtime"
        )
    );
    Ok(())
}
