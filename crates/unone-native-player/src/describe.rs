//! What this player declares about itself: `--describe` and the readiness
//! line it prints once the first frame is on screen.
use serde_json::{Value, json};
use unone_engine::WindowsGpuMemory;

use crate::{recovery, replay, save, sprite_resources};

pub(crate) const NATIVE_RENDERER: &str = "wgpu-native-instanced";
pub(crate) const READY_CONTRACT: &str = "unone.native-ready.v1";

pub(crate) fn readiness_declaration() -> Value {
    json!({
        "contract": READY_CONTRACT,
        "stdout_prefix": "UNONE_NATIVE_READY ",
        "emission": "once_after_first_render_ok_true",
        "requires_surface": true,
        "headless": "never_emits",
        "fields": [
            "contract",
            "package_sha256",
            "host",
            "renderer",
            "adapter",
            "resolution",
            "process_id"
        ]
    })
}

/// The `--describe` declaration: what this player presents and how.
pub(crate) fn descriptor() -> Value {
    let mut descriptor =
        json!({"compiled_systems":unone_engine::compiled_systems(),"runtime_packages":unone_engine::compiled_runtime_packages(&unone_engine::SystemSettings::default()),"renderer":NATIVE_RENDERER,"readiness":readiness_declaration(),"decoders":["unone-mesh-json","png-rgb-rgba","jpeg-rgba","webp-rgba","svg-static","audio-rodio"],"presentation":["mesh3d","instances3d","heightfield","sprite2d","particle","ui","bloom"],"bloom":{"implementation":"quarter-resolution threshold + separable blur + composite","configured_by":"player.presentation.json:bloom","static_until_relaunch":true},"ui":{"backend":"cpu-raster-wgpu-overlay","retained_image_batch":{"supported":false,"error":"UI_HOST_CAPABILITY_UNSUPPORTED","required_host":"official-web"},"image_batch_pixel_snap":{"supported":false,"error":"UI_HOST_CAPABILITY_UNSUPPORTED","required_host":"official-web"},"nodes":["text","button","image","panel","slider","combobox","component"],"images":["png","jpeg","svg-static"],"input":"mouse/touch semantic down-up; rectangular reverse-order hit testing","font":"system fallback or packaged presentation.ui.fonts TTF/OTF family/weight aliases; legacy font_source supported","styles":"typed leaf typography and box styles; vertical design units; explicit font size never shrinks","limitations":["UI redraws/uploads the full surface when the tree changes","File drag/drop is not a supported input contract; Windows OLE registration is disabled","Spine skeletal animation and Effekseer effects still require their native runtimes","Physical Android/iOS GPU coverage is device-specific; BlueStacks release evidence is tracked separately","Windows GUI launch rejects a canonical executable path of 260 or more UTF-16 code units; install the runtime shallow, while long --root data paths remain supported"]},"audio":{"implementation":"rodio/cpal native output","status":"host-adapter"},"dev_tools":false,"preview_tools":false,"native_codegen_compiled":cfg!(feature="native-codegen"),"profile":if cfg!(debug_assertions){"debug"}else{"release"}})
    ;
    descriptor["input_replay"] = replay::declaration();
    descriptor["save"] = save::declaration();
    descriptor["error_policy"] = recovery::declaration();
    descriptor["sprite_resources"] = sprite_resources::declaration();
    descriptor["input_replay"]["ordered_physical"]=json!({"live":"unsupported","normalized_core_replay":true,"text_ime":false});
    descriptor["projected_geometry"]=json!({"format":unone_engine::PROJECTED_FORMAT,"vertex_stride":40,"depth":"0..W","uv":"official mesh,bottom-left","color_mode":["linear","encoded"],"filter":["nearest","linear"],"sampling_space":["linear","encoded"],"address_mode":["clamp","repeat"],"alpha_cutoff":"0..1(default0.05);strict less-than discards","material_defaults":{"color_mode":"linear","filter":"nearest","sampling_space":"linear","address_mode":"clamp","alpha_cutoff":0.05},"blend":"opaque/cutout only; no blendlist","projection":"clip-space passthrough;no camera,culling,lighting or fog","world3d_visibility":true,"viewport":"physical pixels with revision"});
    descriptor["presentation"].as_array_mut().unwrap().push(json!("projected_geometry"));
    descriptor["projected_geometry"]["alpha_compare"]=json!(["greater_equal","greater"]);
    descriptor["projected_geometry"]["material_defaults"]["alpha_compare"]=json!("greater_equal");
    descriptor["projected_geometry"]["material_defaults"]["blend"]=json!("opaque");
    descriptor["projected_geometry"]["source_over"]=json!({"supported":false,"error":"PROJECTED_BLEND_UNSUPPORTED","phase":"before_GPU_prepare","reason":"native sRGB hardware blending does not implement encoded-color source-over parity"});
    descriptor["projected_geometry"]["add"]=json!({"supported":false,"error":"PROJECTED_BLEND_UNSUPPORTED","phase":"before_GPU_prepare","reason":"native sRGB hardware blending does not implement encoded-color additive parity"});
    descriptor["raster"]=json!({"sample_count":{"omitted":1,"false":1,"true":4},"antialias":{"omitted":"single_sample","false":"single_sample","true":"msaa_4x_world_and_sprites"},"unsupported_adapter":"single_sample","static_until_relaunch":true});
    descriptor["raster"]["projected_raster"]=json!({"omitted":"native_host_raster","explicit":"unsupported_package_admission","before_runtime_or_gpu":true});
    descriptor["raster"]["projected_material_profile"]=json!({"omitted":"legacy_unchanged","explicit":"unsupported_package_admission","snapshot":"unsupported_before_GPU_prepare"});
    descriptor["spatial"] = json!({"api_version":1,"backends":["cpu","wgpu"],"default":"cpu","configured_by":"player.presentation.json:spatial_backend or --spatial-backend cpu|gpu|auto"});
    if cfg!(target_os = "windows") {
        descriptor["windows_gpu_memory"] = json!({
            "config_key": WindowsGpuMemory::CONFIG_KEY,
            "profiles": [WindowsGpuMemory::Performance, WindowsGpuMemory::MemoryUsage],
            "default": WindowsGpuMemory::default(),
        });
    }
    descriptor
}

#[cfg(test)]
mod tests {
    #[test]
    fn readiness_declaration_freezes_host_contract() {
        let declaration = super::readiness_declaration();
        assert_eq!(declaration["contract"], super::READY_CONTRACT);
        assert_eq!(declaration["stdout_prefix"], "UNONE_NATIVE_READY ");
        assert_eq!(declaration["emission"], "once_after_first_render_ok_true");
        assert_eq!(declaration["requires_surface"], true);
        assert_eq!(declaration["headless"], "never_emits");
        assert_eq!(
            declaration["fields"],
            serde_json::json!([
                "contract",
                "package_sha256",
                "host",
                "renderer",
                "adapter",
                "resolution",
                "process_id"
            ])
        );
    }
}
