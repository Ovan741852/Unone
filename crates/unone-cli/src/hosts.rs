//! Export-host identities. Game Luau and declared assets stay project-owned;
//! each host only says which presentation it can draw and how it is packaged.
use anyhow::{Result, bail, ensure};
use serde_json::{Value, json};
mod physical_input;
mod presentation;
mod projected_frame;
mod projected_raster;
mod texture_cache;
mod without_gpu;

#[cfg(test)]
pub(crate) use presentation::STARTUP_LOGO_MAX_BYTES;
pub use presentation::{
    FontSubsetSettings, JobPolicy, MissingGlyphPolicy, PresentationSettings, PresentationUi, RendererMode, RuntimeBackend, StartupScreen,
    load_presentation, validate_startup_logo,
};

#[derive(Clone, Copy, Debug)]
pub struct Host {
    pub id: &'static str,
    /// `supported`, `not_implemented`, or `wraps_web`.
    pub status: &'static str,
    /// `web-wasm`, `native-wgpu`, or `webview-wraps-web`.
    pub family: &'static str,
    pub packager: &'static str,
    pub exportable: bool,
    pub renderer: Option<&'static str>,
    pub presentation: &'static [&'static str],
    pub decoders: &'static [&'static str],
    /// Systems that `export platform` rejects for this host.
    pub export_blocked_systems: &'static [&'static str],
    /// Systems the player fails if the snapshot actually publishes them.
    pub runtime_blocked_systems: &'static [&'static str],
    pub presentation_overlay_keys: &'static [&'static str],
    pub toolchain: &'static str,
    pub requires: &'static [&'static str],
    pub device_evidence: &'static str,
    pub note: &'static str,
}

const NATIVE_PRESENTATION: &[&str] = &[
    "mesh3d", "instances3d", "heightfield", "sprite2d", "particle", "ui", "audio", "bloom", "shader_materials", "geometry3d_2d_camera",
    "fx",
];
const NATIVE_DECODERS: &[&str] = &["unone-mesh-json", "png-rgb-rgba", "jpeg-rgba", "webp-rgba", "ktx2-gpu", "svg-static", "audio-rodio"];
const NATIVE_EXPORT_BLOCKED: &[&str] = &["spine", "effekseer"];
const NATIVE_RUNTIME_BLOCKED: &[&str] = &["spine", "effekseer"];
const WEB_PRESENTATION_KEYS: &[&str] = &[
    "ui_text_atlas_size",
    "texture_cache",
    "render_extensions",
    "renderer_mode",
    "renderer_module",
    "renderer_files",
    "ui",
    "bloom",
    "show_performance",
    "antialias",
    "webgl_desynchronized",
    "projected_raster",
    "projected_material_profile",
    "physical_input",
    "runtime_backend",
    "simulate_ahead",
    "job_policy",
    "spatial_backend",
    "interpolation",
    "interpolate_instances",
    "error_policy",
    "startup",
    "observation_keys",
    "without_gpu",
];
const ANDROID_NATIVE_REQUIRES: &[&str] = &["Android SDK", "JDK", "local test signing"];

const CATALOG: &[Host] = &[
    Host {
        id: "web",
        status: "supported",
        family: "web-wasm",
        packager: "web-directory",
        exportable: true,
        renderer: Some("three-webgl"),
        presentation: &["mesh3d", "instances3d", "sprite", "ui", "audio", "particle", "shader_materials", "spine", "effekseer", "bloom"],
        decoders: &["unone-mesh-json", "png-rgb-rgba", "image", "audio", "skfe-1500"],
        export_blocked_systems: &[],
        runtime_blocked_systems: &[],
        presentation_overlay_keys: WEB_PRESENTATION_KEYS,
        toolchain: "none",
        requires: &[],
        device_evidence: "browser-export",
        note: "WASM plus JS player. player.presentation.json is this host's overlay.",
    },
    Host {
        id: "windows",
        status: "supported",
        family: "native-wgpu",
        packager: "native-directory",
        exportable: true,
        renderer: Some("wgpu-native-instanced"),
        presentation: NATIVE_PRESENTATION,
        decoders: NATIVE_DECODERS,
        export_blocked_systems: NATIVE_EXPORT_BLOCKED,
        runtime_blocked_systems: NATIVE_RUNTIME_BLOCKED,
        presentation_overlay_keys: WEB_PRESENTATION_KEYS,
        toolchain: "none",
        requires: &[],
        device_evidence: "windows-vulkan",
        note: "Same Luau/assets as web. Native WGPU draws meshes, instances, 2D sprites, particles, non-DOM UI, Bloom and rodio/cpal audio; inspect the selected runtime descriptor for device availability. Export rejects spine/effekseer.",
    },
    Host {
        id: "android-x86_64",
        status: "supported",
        family: "native-wgpu",
        packager: "native-activity-apk",
        exportable: true,
        renderer: Some("wgpu-native-instanced"),
        presentation: NATIVE_PRESENTATION,
        decoders: NATIVE_DECODERS,
        export_blocked_systems: NATIVE_EXPORT_BLOCKED,
        runtime_blocked_systems: NATIVE_RUNTIME_BLOCKED,
        presentation_overlay_keys: WEB_PRESENTATION_KEYS,
        toolchain: "Android SDK, JDK",
        requires: ANDROID_NATIVE_REQUIRES,
        device_evidence: "bluestacks-x86_64",
        note: "wgpu NativeActivity. Not the WebView APK. Native WGPU draws meshes, instances, 2D sprites, particles, non-DOM UI, Bloom and rodio/cpal audio; physical arm64 evidence is separate.",
    },
    Host {
        id: "android-arm64",
        status: "supported",
        family: "native-wgpu",
        packager: "native-activity-apk",
        exportable: true,
        renderer: Some("wgpu-native-instanced"),
        presentation: NATIVE_PRESENTATION,
        decoders: NATIVE_DECODERS,
        export_blocked_systems: NATIVE_EXPORT_BLOCKED,
        runtime_blocked_systems: NATIVE_RUNTIME_BLOCKED,
        presentation_overlay_keys: WEB_PRESENTATION_KEYS,
        toolchain: "Android SDK, JDK",
        requires: ANDROID_NATIVE_REQUIRES,
        device_evidence: "none",
        note: "Packager exists. No physical arm64 device evidence. Inspect the selected runtime descriptor for UI/SVG/audio device availability.",
    },
    Host {
        id: "android-webview",
        status: "wraps_web",
        family: "webview-wraps-web",
        packager: "scripts/build-android-player.ps1",
        exportable: false,
        renderer: Some("system-webview"),
        presentation: &["mesh3d", "instances3d", "sprite", "ui", "audio", "particle", "spine", "effekseer", "bloom"],
        decoders: &["unone-mesh-json", "png-rgb-rgba", "image", "audio", "skfe-1500"],
        export_blocked_systems: &[],
        runtime_blocked_systems: &[],
        presentation_overlay_keys: WEB_PRESENTATION_KEYS,
        toolchain: "Android SDK, JDK",
        requires: &["Android SDK", "JDK", "web export directory"],
        device_evidence: "android-14-webview-137",
        note: "Embeds a web export in System WebView. Not wgpu native. Export --target web first.",
    },
    Host {
        id: "ios",
        status: "not_implemented",
        family: "native-wgpu",
        packager: "none",
        exportable: false,
        renderer: None,
        presentation: &[],
        decoders: &[],
        export_blocked_systems: NATIVE_EXPORT_BLOCKED,
        runtime_blocked_systems: NATIVE_RUNTIME_BLOCKED,
        presentation_overlay_keys: WEB_PRESENTATION_KEYS,
        toolchain: "Xcode/macOS",
        requires: &["iOS runtime", "Xcode/macOS", "signing"],
        device_evidence: "none",
        note: "ABI exists. No host, packager, or device evidence.",
    },
];

pub fn catalog() -> &'static [Host] {
    CATALOG
}

pub fn lookup(id: &str) -> Option<&'static Host> {
    catalog().iter().find(|host| host.id == id)
}

pub fn require_exportable(id: &str) -> Result<&'static Host> {
    match lookup(id) {
        Some(host) if host.exportable => Ok(host),
        Some(host) if host.family == "webview-wraps-web" => bail!(coded!(
            "SDK_TARGET_UNSUPPORTED",
            "{id} wraps a web export in System WebView, it is not wgpu native. Export --target web, then {}. Native Android is android-arm64 or android-x86_64.",
            host.packager
        )),
        Some(host) => bail!(coded!("SDK_TARGET_UNSUPPORTED", "{}; {}", host.id, host.note)),
        None => bail!(coded!("SDK_TARGET_UNSUPPORTED", "{id}; run game sdk inspect --json to list implemented packagers")),
    }
}

pub fn inspect_targets() -> Vec<Value> {
    catalog()
        .iter()
        .map(|host| {
            let mut presentation_overlay_keys = host.presentation_overlay_keys.to_vec();
            if host.id == "windows" {
                presentation_overlay_keys.push(unone_engine::WindowsGpuMemory::CONFIG_KEY);
            }
            json!({
                "id": host.id,
                "status": host.status,
                "family": host.family,
                "packager": host.packager,
                "exportable": host.exportable,
                "renderer": host.renderer,
                "presentation": host.presentation,
                "decoders": host.decoders,
                "export_blocked_systems": host.export_blocked_systems,
                "runtime_blocked_systems": host.runtime_blocked_systems,
                "presentation_overlay_keys": presentation_overlay_keys,
                "projected_raster": projected_raster::capability(matches!(host.family,"web-wasm"|"webview-wraps-web")),
                "physical_input": physical_input::capability(matches!(host.family,"web-wasm"|"webview-wraps-web"), host.family == "native-wgpu"),
                "projected_material_profile": projected_frame::capability(matches!(host.family,"web-wasm"|"webview-wraps-web")),
                "toolchain": host.toolchain,
                "requires": host.requires,
                "device_evidence": host.device_evidence,
                "note": host.note,
            })
        })
        .collect()
}

/// Extension passes are JavaScript for the official Web renderer. A native player leaves out those the game can do without.
pub fn native_extension_gate(pipeline: Option<&unone_engine::RenderPipeline>) -> Result<()> {
    let extension = |pass: &&unone_engine::RenderPass| !unone_engine::BUILTIN_RENDER_PASSES.contains(&pass.kind.as_str());
    let needed = pipeline.and_then(|pipeline| pipeline.passes.iter().filter(extension).find(|pass| !pass.optional));
    if let Some(pass) = needed {
        bail!(coded!(
            "HOST_RENDER_EXTENSIONS_UNSUPPORTED",
            "render_pipeline pass '{}' ({}) is a JavaScript pass of the official Web renderer. Give it \"optional\": true if the game looks right without it on native players, or export --target web.",
            pass.id,
            pass.kind
        ));
    }
    Ok(())
}

/// Native wgpu shares Luau/assets and UI fonts. Bloom is a renderer primitive
/// implemented by the native post-process path; the remaining overlay options
/// are still Web-only.
pub fn native_wgpu_export_gate(settings: &unone_engine::SystemSettings, presentation: Option<&PresentationSettings>) -> Result<()> {
    let host = lookup("windows").expect("native-wgpu catalog");
    for id in host.export_blocked_systems {
        ensure!(
            !settings.is_enabled(id),
            coded!(
                "HOST_PRESENTATION_UNSUPPORTED",
                "native wgpu does not render {id}; disable systems.{id} or export --target web. For a WebView APK, export web then run scripts/build-android-player.ps1."
            )
        );
    }
    let Some(presentation) = presentation else {
        return Ok(());
    };
    presentation.validate_renderer()?;
    ensure!(
        presentation.renderer_mode == RendererMode::Official,
        coded!("HOST_RENDERER_UNSUPPORTED", "renderer_mode custom is a Web-only extension; native wgpu requires the official renderer")
    );
    projected_frame::native_gate(presentation.projected_material_profile)?;
    projected_raster::native_gate(presentation.projected_raster)?;
    let keys = web_only_fields(presentation);
    ensure!(
        keys.is_empty(),
        coded!(
            "HOST_PRESENTATION_UNSUPPORTED",
            "player.presentation.json fields {} are not supported by native wgpu. Export --target web or remove those keys.",
            keys.join(", ")
        )
    );
    Ok(())
}

/// The declared presentation fields only the Web player reads. antialias is
/// not one: true selects 4x MSAA in the native player (single sample when
/// omitted or false), fixed until relaunch like the Web context option.
fn web_only_fields(presentation: &PresentationSettings) -> Vec<&'static str> {
    let mut keys = Vec::new();
    if presentation.webgl_desynchronized.is_some() {
        keys.push("webgl_desynchronized");
    }
    if presentation.ui_text_atlas_size.is_some() {
        keys.push("ui_text_atlas_size");
    }
    if presentation.texture_cache.is_some() {
        keys.push("texture_cache");
    }
    if presentation.show_performance {
        keys.push("show_performance");
    }
    if presentation.runtime_backend == RuntimeBackend::Worker {
        keys.push("runtime_backend");
    }
    if presentation.simulate_ahead {
        keys.push("simulate_ahead");
    }
    if presentation.interpolation {
        keys.push("interpolation");
    }
    if !presentation.interpolate_instances.is_empty() {
        keys.push("interpolate_instances");
    }
    if presentation.job_policy != JobPolicy::default() {
        keys.push("job_policy");
    }
    keys
}

#[cfg(test)]
mod tests {
    use super::presentation::{JobMode, SpatialBackend};
    use super::*;

    #[test]
    fn windows_gpu_memory_is_an_explicit_typed_windows_setting() {
        let defaults = serde_json::to_value(PresentationSettings::default()).unwrap();
        assert!(defaults.get("windows_gpu_memory").is_none());
        for profile in ["performance", "memory_usage"] {
            let settings: PresentationSettings = serde_json::from_value(json!({"windows_gpu_memory":profile})).unwrap();
            assert_eq!(settings.windows_gpu_memory.unwrap().as_str(), profile);
            assert_eq!(serde_json::to_value(settings).unwrap()["windows_gpu_memory"], profile);
        }
        for invalid in [json!(null), json!(true), json!("auto"), json!({})] {
            assert!(serde_json::from_value::<PresentationSettings>(json!({"windows_gpu_memory":invalid})).is_err());
        }
        for target in inspect_targets() {
            let advertises_setting = target["presentation_overlay_keys"].as_array().unwrap().iter().any(|key| key == "windows_gpu_memory");
            assert_eq!(advertises_setting, target["id"] == "windows");
        }
    }

    #[test]
    fn ui_text_atlas_is_optional_validated_official_web_only() {
        let default = PresentationSettings::default();
        assert!(serde_json::to_value(default).unwrap().get("ui_text_atlas_size").is_none());
        for size in [256, 512, 1024, 2048, 4096] {
            let settings: PresentationSettings = serde_json::from_value(json!({"ui_text_atlas_size":size})).unwrap();
            settings.validate_renderer().unwrap();
            let quiet = unone_engine::SystemSettings::resolve(&std::collections::BTreeMap::from([
                ("spine".into(), false),
                ("effekseer".into(), false),
            ]))
            .unwrap();
            assert!(native_wgpu_export_gate(&quiet, Some(&settings)).unwrap_err().to_string().contains("ui_text_atlas_size"));
        }
        for size in [0, 255, 300, 8192] {
            let settings: PresentationSettings = serde_json::from_value(json!({"ui_text_atlas_size":size})).unwrap();
            assert!(settings.validate_renderer().unwrap_err().to_string().contains("UI_TEXT_ATLAS_SIZE_INVALID"));
        }
        for size in [json!(null), json!(1.5), json!("2048")] {
            assert!(serde_json::from_value::<PresentationSettings>(json!({"ui_text_atlas_size":size})).is_err());
        }
        let custom: PresentationSettings = serde_json::from_value(
            json!({"renderer_mode":"custom","renderer_module":"r.mjs","renderer_files":["r.mjs"],"ui_text_atlas_size":2048}),
        )
        .unwrap();
        assert!(custom.validate_renderer().unwrap_err().to_string().contains("UI_TEXT_ATLAS_OFFICIAL_ONLY"));
    }

    #[test]
    fn render_extensions_are_namespaced_official_web_modules() {
        let declared = |value: serde_json::Value| serde_json::from_value::<PresentationSettings>(value).unwrap();
        let tint = declared(json!({"render_extensions":[{"kind":"studio.tint","module":"render/tint.js","files":["render/lut.png"]}]}));
        tint.validate_renderer().unwrap();
        assert!(
            serde_json::to_value(PresentationSettings::default()).unwrap().get("render_extensions").is_none(),
            "undeclared keeps presentation.json bytes"
        );
        for (value, code) in [
            (json!({"render_extensions":[{"kind":"tint","module":"t.js"}]}), "RENDER_EXTENSION_INVALID"),
            (json!({"render_extensions":[{"kind":"Studio.Tint","module":"t.js"}]}), "RENDER_EXTENSION_INVALID"),
            (json!({"render_extensions":[{"kind":"a.b","module":"t.ts"}]}), "RENDER_EXTENSION_INVALID"),
            (json!({"render_extensions":[{"kind":"a.b","module":"t.js"},{"kind":"a.b","module":"u.js"}]}), "RENDER_EXTENSION_DUPLICATE"),
            (
                json!({"renderer_mode":"custom","renderer_module":"r.mjs","renderer_files":["r.mjs"],"render_extensions":[{"kind":"a.b","module":"t.js"}]}),
                "RENDER_EXTENSIONS_OFFICIAL_ONLY",
            ),
        ] {
            let error = declared(value.clone()).validate_renderer().unwrap_err().to_string();
            assert!(error.contains(code), "{value}: {error}");
        }
        assert!(
            serde_json::from_value::<PresentationSettings>(json!({"render_extensions":[{"kind":"a.b","module":"t.js","entry":"x"}]}))
                .is_err()
        );
        let pipeline = |optional: bool| -> unone_engine::RenderPipeline {
            serde_json::from_value(json!({"version":1,"passes":[
                {"id":"world","kind":"scene"},{"id":"glow","kind":"bloom"},{"id":"wash","kind":"studio.tint","optional":optional}
            ]}))
            .unwrap()
        };
        let refused = native_extension_gate(Some(&pipeline(false))).unwrap_err().to_string();
        assert!(refused.contains("HOST_RENDER_EXTENSIONS_UNSUPPORTED") && refused.contains("'wash'"), "{refused}");
        native_extension_gate(Some(&pipeline(true))).unwrap();
        native_extension_gate(None).unwrap();
    }

    #[test]
    fn error_policy_is_optional_validated_and_shared_by_web_and_native() {
        assert!(
            serde_json::to_value(PresentationSettings::default()).unwrap().get("error_policy").is_none(),
            "undeclared keeps presentation.json bytes"
        );
        let settings: PresentationSettings =
            serde_json::from_value(json!({"error_policy":{"ui_capacity":"keep_previous","script_errors":"fail"}})).unwrap();
        settings.validate_renderer().unwrap();
        assert_eq!(
            serde_json::to_value(&settings).unwrap()["error_policy"],
            json!({"ui_capacity":"keep_previous","script_errors":"fail","max_consecutive_script_errors":60})
        );
        let zero: PresentationSettings = serde_json::from_value(json!({"error_policy":{"max_consecutive_script_errors":0}})).unwrap();
        assert!(zero.validate_renderer().unwrap_err().to_string().contains("ERROR_POLICY_INVALID"));
        for value in [json!({"ui_capacity":"truncate"}), json!({"retries":2}), json!("lenient")] {
            assert!(serde_json::from_value::<PresentationSettings>(json!({"error_policy":value})).is_err(), "{value}");
        }
        // The native player reads the same declaration from its package.
        let quiet = unone_engine::SystemSettings::resolve(&std::collections::BTreeMap::from([
            ("spine".into(), false),
            ("effekseer".into(), false),
        ]))
        .unwrap();
        native_wgpu_export_gate(&quiet, Some(&settings)).unwrap();
    }

    #[test]
    fn ordered_physical_input_is_optional_strict_and_official_web_only() {
        assert!(serde_json::to_value(PresentationSettings::default()).unwrap().get("physical_input").is_none());
        let settings: PresentationSettings = serde_json::from_value(json!({"physical_input":"ordered_physical_v1"})).unwrap();
        settings.validate_renderer().unwrap();
        assert_eq!(serde_json::to_value(&settings).unwrap()["physical_input"], "ordered_physical_v1");
        let quiet = unone_engine::SystemSettings::resolve(&std::collections::BTreeMap::from([
            ("spine".into(), false),
            ("effekseer".into(), false),
        ]))
        .unwrap();
        native_wgpu_export_gate(&quiet, Some(&settings)).unwrap();
        for value in [json!(null), json!(false), json!("snapshot")] {
            assert!(serde_json::from_value::<PresentationSettings>(json!({"physical_input":value})).is_err());
        }
        let custom: PresentationSettings = serde_json::from_value(
            json!({"physical_input":"ordered_physical_v1","renderer_mode":"custom","renderer_module":"r.mjs","renderer_files":["r.mjs"]}),
        )
        .unwrap();
        assert!(custom.validate_renderer().unwrap_err().to_string().contains("INPUT_PHYSICAL_OFFICIAL_ONLY"));
    }

    #[test]
    fn projected_raster_declaration_is_strict_optional_and_webgl_only() {
        let omitted = serde_json::to_value(PresentationSettings::default()).unwrap();
        assert!(omitted.get("projected_raster").is_none());
        let quiet = unone_engine::SystemSettings::resolve(&std::collections::BTreeMap::from([
            ("spine".into(), false),
            ("effekseer".into(), false),
        ]))
        .unwrap();
        for value in ["host", "upper_left_checked"] {
            let settings: PresentationSettings = serde_json::from_value(json!({"projected_raster":value,"antialias":false})).unwrap();
            settings.validate_renderer().unwrap();
            assert_eq!(serde_json::to_value(&settings).unwrap()["projected_raster"], value);
            assert!(
                native_wgpu_export_gate(&quiet, Some(&settings)).unwrap_err().to_string().contains("HOST_PROJECTED_RASTER_UNSUPPORTED")
            );
            let custom: PresentationSettings = serde_json::from_value(json!({"projected_raster":value,"renderer_mode":"custom",
                "renderer_module":"r.mjs","renderer_files":["r.mjs"]}))
            .unwrap();
            assert!(custom.validate_renderer().unwrap_err().to_string().contains("PROJECTED_RASTER_OFFICIAL_WEBGL_ONLY"));
        }
        for value in [json!(null), json!(true), json!(7), json!("upper_left"), json!({})] {
            assert!(serde_json::from_value::<PresentationSettings>(json!({"projected_raster":value})).is_err());
        }
    }

    #[test]
    fn checked_raster_requires_explicit_no_aa_and_no_bloom() {
        for json in [
            json!({"projected_raster":"upper_left_checked"}),
            json!({"projected_raster":"upper_left_checked","antialias":true}),
            json!({"projected_raster":"upper_left_checked","antialias":false,"bloom":true}),
        ] {
            let settings: PresentationSettings = serde_json::from_value(json).unwrap();
            assert!(settings.validate_renderer().unwrap_err().to_string().contains("PROJECTED_RASTER_PROFILE_UNSUPPORTED"));
        }
    }

    #[test]
    fn antialias_is_explicit_strict_official_and_host_bounded() {
        let quiet = unone_engine::SystemSettings::resolve(&std::collections::BTreeMap::from([
            ("spine".into(), false),
            ("effekseer".into(), false),
        ]))
        .unwrap();
        let omitted = PresentationSettings::default();
        assert!(omitted.antialias.is_none());
        assert!(serde_json::to_value(&omitted).unwrap().get("antialias").is_none());
        native_wgpu_export_gate(&quiet, Some(&omitted)).unwrap();
        for value in [false, true] {
            let settings: PresentationSettings = serde_json::from_value(json!({"antialias":value})).unwrap();
            assert_eq!(settings.antialias, Some(value));
            settings.validate_renderer().unwrap();
            // Native draws antialias true with 4x MSAA.
            native_wgpu_export_gate(&quiet, Some(&settings)).unwrap();
        }
        for value in [json!(null), json!(0), json!("false"), json!({})] {
            assert!(serde_json::from_value::<PresentationSettings>(json!({"antialias":value})).is_err());
        }
        let custom: PresentationSettings = serde_json::from_value(json!({"antialias":false,"renderer_mode":"custom",
            "renderer_module":"r.mjs","renderer_files":["r.mjs"]}))
        .unwrap();
        assert!(custom.validate_renderer().unwrap_err().to_string().contains("ANTIALIAS_OFFICIAL_ONLY"));
    }

    #[test]
    fn webgl_desynchronized_is_opt_in_strict_and_official_web_only() {
        let quiet = unone_engine::SystemSettings::resolve(&std::collections::BTreeMap::from([
            ("spine".into(), false),
            ("effekseer".into(), false),
        ]))
        .unwrap();
        let omitted = PresentationSettings::default();
        assert!(omitted.webgl_desynchronized.is_none());
        assert!(serde_json::to_value(&omitted).unwrap().get("webgl_desynchronized").is_none());
        native_wgpu_export_gate(&quiet, Some(&omitted)).unwrap();
        for value in [false, true] {
            let settings: PresentationSettings = serde_json::from_value(json!({"webgl_desynchronized":value})).unwrap();
            assert_eq!(settings.webgl_desynchronized, Some(value));
            settings.validate_renderer().unwrap();
            assert!(native_wgpu_export_gate(&quiet, Some(&settings)).unwrap_err().to_string().contains("webgl_desynchronized"));
        }
        for value in [json!(null), json!(0), json!("false"), json!({})] {
            assert!(serde_json::from_value::<PresentationSettings>(json!({"webgl_desynchronized":value})).is_err());
        }
        let custom: PresentationSettings = serde_json::from_value(json!({"webgl_desynchronized":true,"renderer_mode":"custom",
            "renderer_module":"r.mjs","renderer_files":["r.mjs"]}))
        .unwrap();
        assert!(custom.validate_renderer().unwrap_err().to_string().contains("WEBGL_DESYNCHRONIZED_OFFICIAL_ONLY"));
    }

    #[test]
    fn first_pictures_is_on_by_default_and_never_changes_the_player_schema() {
        let read = |v| serde_json::from_value::<PresentationSettings>(v);
        let defaults = read(json!({})).unwrap();
        assert!(defaults.image_start_auto.unwrap_or(true));
        assert!(defaults.image_start.is_none() && defaults.image_order.is_none());
        let off = read(json!({"image_start_auto":false,"image_start":[],"image_order":[]})).unwrap();
        assert_eq!(off.image_start_auto, Some(false));
        assert!(off.image_start.is_some() && off.image_order.is_some());
        assert_eq!(serde_json::to_vec(&defaults).unwrap(), serde_json::to_vec(&off).unwrap());
        for invalid in [json!(null), json!(1), json!("false"), json!([])] {
            assert!(read(json!({"image_start_auto":invalid})).is_err());
        }
    }

    #[test]
    fn kept_picture_files_are_optional_and_bounded() {
        let read = |value| serde_json::from_value::<PresentationSettings>(value).unwrap();
        assert!(serde_json::to_value(read(json!({}))).unwrap().get("image_keep_bytes").is_none());
        assert_eq!(serde_json::to_value(read(json!({"fetch_keep_bytes":0}))).unwrap()["fetch_keep_bytes"], 0);
        let over = read(json!({"fetch_keep_bytes": (256 << 20) + 1}));
        assert!(over.validate_renderer().unwrap_err().to_string().contains("FETCH_KEEP_BYTES_INVALID"));
        let kept = read(json!({"image_keep_bytes": 256 << 20}));
        kept.validate_renderer().unwrap();
        assert_eq!(serde_json::to_value(&kept).unwrap()["image_keep_bytes"], 256 << 20);
        let over = read(json!({"image_keep_bytes": (256 << 20) + 1}));
        assert!(over.validate_renderer().unwrap_err().to_string().contains("IMAGE_KEEP_BYTES_INVALID"));
        read(json!({"load_all_first": true, "image_keep_bytes": 1})).validate_renderer().unwrap();
        let nowhere = read(json!({"load_all_first": true}));
        assert!(nowhere.validate_renderer().unwrap_err().to_string().contains("LOAD_ALL_FIRST_KEEPS_NOTHING"));
    }

    #[test]
    fn observation_keys_are_optional_distinct_and_nonempty() {
        let defaults: PresentationSettings = serde_json::from_value(json!({})).unwrap();
        assert!(defaults.observation_keys.is_none());
        assert!(serde_json::to_value(&defaults).unwrap().get("observation_keys").is_none());
        let declared: PresentationSettings = serde_json::from_value(json!({"observation_keys":["screen","ui_window"]})).unwrap();
        declared.validate_renderer().unwrap();
        assert_eq!(serde_json::to_value(&declared).unwrap()["observation_keys"], json!(["screen", "ui_window"]));
        let empty: PresentationSettings = serde_json::from_value(json!({"observation_keys":[]})).unwrap();
        empty.validate_renderer().unwrap();
        for keys in [json!(["screen", "screen"]), json!([" "]), json!((0..257).map(|i| format!("k{i}")).collect::<Vec<_>>())] {
            let settings: PresentationSettings = serde_json::from_value(json!({"observation_keys":keys})).unwrap();
            assert!(settings.validate_renderer().unwrap_err().to_string().contains("OBSERVATION_KEYS_INVALID"));
        }
        assert!(serde_json::from_value::<PresentationSettings>(json!({"observation_keys":"screen"})).is_err());
    }

    #[test]
    fn spatial_execution_policy_is_strict_shared_and_defaults_to_cpu() {
        let defaults: PresentationSettings = serde_json::from_value(json!({})).unwrap();
        assert_eq!(defaults.spatial_backend, SpatialBackend::Cpu);
        let settings = unone_engine::SystemSettings::resolve(&std::collections::BTreeMap::from([
            ("spine".into(), false),
            ("effekseer".into(), false),
        ]))
        .unwrap();
        for policy in ["cpu", "gpu", "auto"] {
            let presentation: PresentationSettings = serde_json::from_value(json!({"spatial_backend":policy})).unwrap();
            assert_eq!(serde_json::to_value(&presentation).unwrap()["spatial_backend"], policy);
            native_wgpu_export_gate(&settings, Some(&presentation)).unwrap();
        }
        assert!(serde_json::from_value::<PresentationSettings>(json!({"spatial_backend":"vulkan"})).is_err());
    }

    #[test]
    fn renderer_defaults_official_and_replacement_requires_explicit_declaration() {
        let default: PresentationSettings = serde_json::from_value(json!({})).unwrap();
        assert_eq!(default.renderer_mode, RendererMode::Official);
        default.validate_renderer().unwrap();
        for value in [
            json!({"renderer_module":"render.mjs"}),
            json!({"renderer_files":["render.mjs"]}),
            json!({"renderer_mode":"custom"}),
            json!({"renderer_mode":"custom","renderer_module":"render.mjs"}),
            json!({"renderer_mode":"custom","renderer_module":"render.html","renderer_files":["render.html"]}),
            json!({"renderer_mode":"custom","renderer_module":"render.mjs","renderer_files":["render.mjs","render.mjs"]}),
        ] {
            let presentation: PresentationSettings = serde_json::from_value(value).unwrap();
            assert!(presentation.validate_renderer().is_err());
        }
        assert!(serde_json::from_value::<PresentationSettings>(json!({"renderer_mode":"automatic"})).is_err());
        assert!(serde_json::from_value::<PresentationSettings>(json!({"renderer":"custom"})).is_err());
        let custom: PresentationSettings = serde_json::from_value(json!({
            "renderer_mode":"custom", "renderer_module":"render.mjs", "renderer_files":["render.mjs"]
        }))
        .unwrap();
        custom.validate_renderer().unwrap();
        let settings = unone_engine::SystemSettings::resolve(&std::collections::BTreeMap::from([
            ("spine".into(), false),
            ("effekseer".into(), false),
        ]))
        .unwrap();
        assert!(native_wgpu_export_gate(&settings, Some(&custom)).unwrap_err().to_string().contains("HOST_RENDERER_UNSUPPORTED"));
    }

    #[test]
    fn font_catalog_limit_counts_the_legacy_face() {
        let catalog: Vec<_> = (0..32)
            .map(|index| {
                json!({
                    "family": format!("Fixture {index}"), "source": format!("fonts/{index}.ttf")
                })
            })
            .collect();
        let mut ui: PresentationUi = serde_json::from_value(json!({"fonts":catalog})).unwrap();
        ui.validate_fonts().unwrap();
        ui.font_source = Some("legacy.ttf".into());
        ui.font_family = Some("Legacy".into());
        assert!(ui.validate_fonts().unwrap_err().to_string().contains("UI_FONT_LIMIT"));
        ui.fonts.pop();
        ui.validate_fonts().unwrap();
    }

    #[test]
    fn catalog_ids_are_unique_and_inspect_shape_is_uniform() {
        let mut ids = std::collections::BTreeSet::new();
        let rows = inspect_targets();
        assert_eq!(rows.len(), catalog().len());
        for (host, row) in catalog().iter().zip(&rows) {
            assert!(ids.insert(host.id), "{}", host.id);
            assert_eq!(row["id"], host.id);
            for key in [
                "status",
                "family",
                "packager",
                "exportable",
                "renderer",
                "presentation",
                "decoders",
                "export_blocked_systems",
                "runtime_blocked_systems",
                "presentation_overlay_keys",
                "toolchain",
                "requires",
                "device_evidence",
                "note",
            ] {
                assert!(row.get(key).is_some(), "{id} missing {key}", id = host.id);
            }
        }
        assert!(lookup("web").unwrap().exportable);
        assert!(!lookup("android-webview").unwrap().exportable);
        assert!(!lookup("ios").unwrap().exportable);
        assert_eq!(lookup("android-webview").unwrap().family, "webview-wraps-web");
        assert_eq!(lookup("android-x86_64").unwrap().family, "native-wgpu");
        assert_ne!(lookup("android-webview").unwrap().renderer, lookup("android-x86_64").unwrap().renderer);
        let windows = rows.iter().find(|row| row["id"] == "windows").unwrap();
        assert_eq!(windows["toolchain"], "none");
        assert_eq!(windows["export_blocked_systems"], json!(["spine", "effekseer"]));
        assert_eq!(windows["runtime_blocked_systems"], json!(["spine", "effekseer"]));
        assert!(windows["presentation"].as_array().unwrap().iter().any(|item| item == "ui"));
        let webview = rows.iter().find(|row| row["id"] == "android-webview").unwrap();
        assert_eq!(webview["exportable"], false);
        assert_eq!(webview["family"], "webview-wraps-web");
    }

    #[test]
    fn exportable_lookup_keeps_webview_and_ios_out_of_platform_packagers() {
        assert_eq!(require_exportable("web").unwrap().id, "web");
        assert_eq!(require_exportable("windows").unwrap().family, "native-wgpu");
        let webview = require_exportable("android-webview").unwrap_err().to_string();
        assert!(webview.contains("SDK_TARGET_UNSUPPORTED"));
        assert!(webview.contains("WebView"));
        assert!(require_exportable("ios").unwrap_err().to_string().contains("SDK_TARGET_UNSUPPORTED"));
        assert!(require_exportable("android").unwrap_err().to_string().contains("SDK_TARGET_UNSUPPORTED"));
    }

    #[test]
    fn native_gate_rejects_web_only_overlay_and_skeletal_systems() {
        let quiet = unone_engine::SystemSettings::resolve(&std::collections::BTreeMap::from([
            ("spine".into(), false),
            ("effekseer".into(), false),
        ]))
        .unwrap();
        native_wgpu_export_gate(&quiet, None).unwrap();
        native_wgpu_export_gate(&quiet, Some(&PresentationSettings::default())).unwrap();
        let shared_ui: PresentationSettings = serde_json::from_value(json!({
            "ui": {"font_source": "fonts/ui.ttf", "font_family": "Fixture"}
        }))
        .unwrap();
        native_wgpu_export_gate(&quiet, Some(&shared_ui)).unwrap();
        let startup: PresentationSettings =
            serde_json::from_value(json!({"startup": {"logo": "brand/logo.png", "background": "#000000"}})).unwrap();
        native_wgpu_export_gate(&quiet, Some(&startup)).unwrap();
        let worker = PresentationSettings { runtime_backend: RuntimeBackend::Worker, ..PresentationSettings::default() };
        assert!(native_wgpu_export_gate(&quiet, Some(&worker)).unwrap_err().to_string().contains("runtime_backend"));
        let auto: PresentationSettings = serde_json::from_value(json!({"runtime_backend": "auto"})).unwrap();
        native_wgpu_export_gate(&quiet, Some(&auto)).unwrap();
        assert!(!serde_json::to_string(&worker).unwrap().contains("simulate_ahead"), "an undeclared setting is not written");
        let ahead = |extra: serde_json::Value| {
            let mut value = json!({"simulate_ahead": true});
            value.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            serde_json::from_value::<PresentationSettings>(value).unwrap().validate_renderer()
        };
        ahead(json!({"runtime_backend": "worker"})).unwrap();
        ahead(json!({"runtime_backend": "auto"})).unwrap();
        assert!(ahead(json!({})).unwrap_err().to_string().contains("SIMULATE_AHEAD_WORKER_REQUIRED"));
        let physical = json!({"runtime_backend": "worker", "physical_input": "ordered_physical_v1"});
        assert!(ahead(physical).unwrap_err().to_string().contains("SIMULATE_AHEAD_PHYSICAL_INPUT_UNSUPPORTED"));
        let workers = PresentationSettings {
            job_policy: JobPolicy { mode: JobMode::Workers, ..JobPolicy::default() },
            ..PresentationSettings::default()
        };
        assert!(native_wgpu_export_gate(&quiet, Some(&workers)).unwrap_err().to_string().contains("job_policy"));
        native_wgpu_export_gate(
            &quiet,
            Some(&PresentationSettings { job_policy: JobPolicy::default(), ..PresentationSettings::default() }),
        )
        .unwrap();
        let spine = unone_engine::SystemSettings::resolve(&std::collections::BTreeMap::from([("spine".into(), true)])).unwrap();
        let err = native_wgpu_export_gate(&spine, None).unwrap_err().to_string();
        assert!(err.contains("spine"));
        assert!(!err.contains("export --target android-webview"));
    }
}
