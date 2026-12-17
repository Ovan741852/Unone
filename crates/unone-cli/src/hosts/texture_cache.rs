//! Optional Web renderer setting. No game-, world- or navigation-specific policy.
use anyhow::{Result, ensure};
use serde::Deserialize;
pub fn declared<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<TextureCachePolicy>, D::Error> {
    TextureCachePolicy::deserialize(d).map(Some)
}
/// How much GPU memory images that are not on screen may keep. Those on screen never count: the frame needs them.
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct TextureCachePolicy {
    pub max_idle_bytes: u64,
}
impl TextureCachePolicy {
    pub fn validate(&self) -> Result<()> {
        ensure!(self.max_idle_bytes <= 1_073_741_824, coded!("TEXTURE_CACHE_INVALID", "max_idle_bytes out of range"));
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::super::{PresentationSettings, lookup, native_wgpu_export_gate};
    use serde_json::json;

    fn policy_json() -> serde_json::Value {
        json!({"max_idle_bytes":67_108_864})
    }

    #[test]
    fn texture_cache_presentation_roundtrip_and_omission() {
        let omitted: PresentationSettings = serde_json::from_value(json!({})).unwrap();
        assert!(omitted.texture_cache.is_none());
        assert!(serde_json::to_value(&omitted).unwrap().get("texture_cache").is_none());

        let settings: PresentationSettings = serde_json::from_value(json!({"texture_cache":policy_json()})).unwrap();
        settings.validate_renderer().unwrap();
        let encoded = serde_json::to_value(&settings).unwrap();
        assert_eq!(encoded["texture_cache"], policy_json());
        let roundtrip: PresentationSettings = serde_json::from_value(encoded).unwrap();
        roundtrip.validate_renderer().unwrap();
        assert_eq!(roundtrip.texture_cache.unwrap().max_idle_bytes, 67_108_864);
    }

    #[test]
    fn texture_cache_presentation_rejects_explicit_null_and_invalid_shapes() {
        for value in [
            json!(null),
            json!(false),
            json!("default"),
            json!([]),
            json!({}),
            json!({"max_idle_bytes":-1}),
            json!({"max_idle_bytes":1.5}),
            json!({"max_idle_bytes":1,"unknown":true}),
            // Until 2026-12 the limit counted images on screen too, with these names.
            json!({"max_bytes":67_108_864,"max_entries":128,"idle_frames":1800}),
        ] {
            assert!(serde_json::from_value::<PresentationSettings>(json!({"texture_cache":value})).is_err(), "{value}");
        }
        for (bytes, valid) in [(0_u64, true), (1_073_741_824, true), (1_073_741_825, false)] {
            let settings: PresentationSettings = serde_json::from_value(json!({"texture_cache":{"max_idle_bytes":bytes}})).unwrap();
            match settings.validate_renderer() {
                Ok(()) => assert!(valid, "{bytes}"),
                Err(error) => assert!(!valid && error.to_string().contains("TEXTURE_CACHE_INVALID"), "{bytes}: {error}"),
            }
        }
    }

    #[test]
    fn texture_cache_custom_renderer_cannot_ignore_policy() {
        let settings: PresentationSettings = serde_json::from_value(json!({
            "renderer_mode":"custom","renderer_module":"renderer.mjs","renderer_files":["renderer.mjs"],
            "texture_cache":policy_json()
        }))
        .unwrap();
        assert!(settings.validate_renderer().unwrap_err().to_string().contains("TEXTURE_CACHE_OFFICIAL_ONLY"));
    }

    #[test]
    fn texture_cache_native_gate_rejects_the_policy_itself() {
        let blocked = lookup("windows").unwrap().export_blocked_systems.iter().map(|id| (id.to_string(), false)).collect();
        let quiet = unone_engine::SystemSettings::resolve(&blocked).unwrap();
        native_wgpu_export_gate(&quiet, None).unwrap();
        native_wgpu_export_gate(&quiet, Some(&PresentationSettings::default())).unwrap();
        let settings: PresentationSettings = serde_json::from_value(json!({"texture_cache":policy_json()})).unwrap();
        settings.validate_renderer().unwrap();
        let diagnostic = native_wgpu_export_gate(&quiet, Some(&settings)).unwrap_err().to_string();
        assert!(diagnostic.starts_with("HOST_PRESENTATION_UNSUPPORTED:"));
        assert!(diagnostic.contains("fields texture_cache are not supported by native wgpu"));
    }
}
