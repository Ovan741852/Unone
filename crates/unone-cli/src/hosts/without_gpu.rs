//! How the Web player draws a game where the browser gives no WebGL: `without_gpu` in player.presentation.json
//! (docs/player-export.md, "Playing without a graphics card"). web/renderer/software-looks.js reads the same words.
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use super::projected_raster::ProjectedRasterPolicy;

pub fn declared<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<WithoutGpu>, D::Error> {
    WithoutGpu::deserialize(d).map(Some)
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct WithoutGpu {
    pub draw: Draw,
    /// A project-relative .js/.mjs ES module with a background and materials of the game's own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub module: Option<String>,
    /// Further project-relative files the module imports or loads.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    /// By shader material, or by mesh as `mesh:<id>`; a final `*` stands for the rest of a name.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub looks: BTreeMap<String, Look>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Draw {
    /// Triangle by triangle with a 3D camera, else painted.
    #[default]
    Auto,
    /// Always painted, one item over the other in the order of the list.
    Paint,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LookName {
    Plain,
    Lit,
    Tint,
    Disc,
    Ring,
    Hidden,
}

/// What the colours of a mesh and its copies are: numbers as shaders have them, as the screen has them, or no colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Colors {
    Linear,
    Srgb,
    None,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct LookFields {
    look: LookName,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    edge: Option<String>,
    /// Of a disc or a ring, and of its line, in halves of the mesh.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    radius: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    width: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    colors: Option<Colors>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ambient: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sun: Option<f32>,
}

/// A look by its name alone, or with what it needs to know.
#[derive(Clone, Debug, Serialize)]
#[serde(transparent)]
pub struct Look(LookFields);

impl<'de> Deserialize<'de> for Look {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let value = serde_json::Value::deserialize(d)?;
        let value = if value.is_string() { serde_json::json!({ "look": value }) } else { value };
        LookFields::deserialize(value).map(Self).map_err(serde::de::Error::custom)
    }
}

impl WithoutGpu {
    pub fn validate(&self, projected: Option<ProjectedRasterPolicy>) -> Result<()> {
        // A projected material profile needs the checked raster too (projected_frame.rs).
        ensure!(
            projected != Some(ProjectedRasterPolicy::UpperLeftChecked),
            coded!("WITHOUT_GPU_PROJECTED_UNSUPPORTED", "only WebGL makes checked pixels; omit without_gpu or projected_raster")
        );
        if let Some(module) = &self.module {
            ensure!(
                module.ends_with(".js") || module.ends_with(".mjs"),
                coded!("WITHOUT_GPU_INVALID", "module '{module}' must be a .js/.mjs ES module with a default export")
            );
        }
        ensure!(self.module.is_some() || self.files.is_empty(), coded!("WITHOUT_GPU_INVALID", "files belong to a module"));
        for (name, Look(look)) in &self.looks {
            ensure!(!name.trim_end_matches('*').is_empty(), coded!("WITHOUT_GPU_INVALID", "a look needs a material or a mesh"));
            for color in [&look.color, &look.edge].into_iter().flatten() {
                let digits = color.strip_prefix('#').unwrap_or_default();
                ensure!(
                    matches!(digits.len(), 3 | 6) && digits.bytes().all(|b| b.is_ascii_hexdigit()),
                    coded!("WITHOUT_GPU_INVALID", "look of {name}: '{color}' must be #rgb or #rrggbb")
                );
            }
            ensure!(
                [look.radius, look.width, look.ambient, look.sun].into_iter().flatten().all(|size| (0.0..=4.0).contains(&size)),
                coded!("WITHOUT_GPU_INVALID", "look of {name}: radius, width, ambient and sun are from 0 to 4")
            );
        }
        Ok(())
    }

    pub fn paths(&self) -> impl Iterator<Item = &String> {
        self.module.iter().chain(&self.files)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{PresentationSettings, lookup, native_wgpu_export_gate};
    use serde_json::json;

    fn settings(value: serde_json::Value) -> serde_json::Result<PresentationSettings> {
        serde_json::from_value(value)
    }

    #[test]
    fn what_a_game_says_reaches_the_page_and_nothing_does_when_it_says_nothing() {
        assert!(serde_json::to_value(PresentationSettings::default()).unwrap().get("without_gpu").is_none());
        let said = json!({"draw":"paint","module":"presentation/without-gpu.js","files":["presentation/atlas.json"],
            "looks":{"toy":"lit","flat_*":{"look":"tint","color":"#Fa0"},"mesh:shot":{"look":"disc","edge":"#ff6c10","colors":"none"}}});
        let presentation = settings(json!({"without_gpu":said})).unwrap();
        presentation.validate_renderer().unwrap();
        let written = serde_json::to_value(&presentation).unwrap();
        assert_eq!(written["without_gpu"]["looks"]["toy"], json!({"look":"lit"}));
        assert_eq!(written["without_gpu"]["looks"]["mesh:shot"], said["looks"]["mesh:shot"]);
        assert_eq!(written["without_gpu"]["files"], said["files"]);
        settings(written).unwrap().validate_renderer().unwrap();
        // The smallest declaration, and one beside a renderer of the game's own, which may pass it on.
        settings(json!({"without_gpu":{}})).unwrap().validate_renderer().unwrap();
        settings(json!({"without_gpu":{},"renderer_mode":"custom","renderer_module":"r.mjs","renderer_files":["r.mjs"]}))
            .unwrap()
            .validate_renderer()
            .unwrap();
    }

    #[test]
    fn a_word_nobody_knows_is_refused_by_name() {
        for (value, message) in [
            (json!(null), "null"),
            (json!({"drawn":"auto"}), "drawn"),
            (json!({"draw":"fast"}), "fast"),
            (json!({"looks":{"toy":"shiny"}}), "shiny"),
            (json!({"looks":{"toy":{"look":"disc","colour":"#fff"}}}), "colour"),
        ] {
            let error = settings(json!({"without_gpu":value})).err().unwrap_or_else(|| panic!("{value}")).to_string();
            assert!(error.contains(message), "{value}: {error}");
        }
        for value in [
            json!({"module":"presentation/without-gpu.ts"}),
            json!({"files":["a.png"]}),
            json!({"looks":{"*":"plain"}}),
            json!({"looks":{"toy":{"look":"disc","color":"red"}}}),
            json!({"looks":{"toy":{"look":"lit","sun":-1}}}),
        ] {
            let error = settings(json!({"without_gpu":value})).unwrap().validate_renderer().unwrap_err().to_string();
            assert!(error.starts_with("WITHOUT_GPU_INVALID"), "{value}: {error}");
        }
    }

    #[test]
    fn checked_pixels_need_a_graphics_card_and_a_native_player_has_one() {
        let checked = settings(json!({"without_gpu":{},"antialias":false,"projected_raster":"upper_left_checked"})).unwrap();
        assert!(checked.validate_renderer().unwrap_err().to_string().contains("WITHOUT_GPU_PROJECTED_UNSUPPORTED"));
        let blocked = lookup("windows").unwrap().export_blocked_systems.iter().map(|id| (id.to_string(), false)).collect();
        let quiet = unone_engine::SystemSettings::resolve(&blocked).unwrap();
        native_wgpu_export_gate(&quiet, Some(&settings(json!({"without_gpu":{}})).unwrap())).unwrap();
    }
}
