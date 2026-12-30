//! What the project's images cost a Web player, and which of them it loads late.
//!
//! The Web player decodes the images of the main scene's sprites, its particle
//! effects and the image plan's startup groups before the game starts. Every
//! other image loads when it is first drawn, so it can appear late, unless the
//! game holds it ahead through `api.assets.imagePreloads`.
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
};

use serde::Serialize;

use crate::{
    asset_manifest::{AssetReference, AssetSpec},
    diagnostics::{ActionSuggestion, Diagnostic, DiagnosticSeverity},
    image_groups::PlanImages,
    project_paths::ProjectPaths,
    project_paths::resolve_project_path,
};

/// How many ids a diagnostic lists; the report has all of them.
const LISTED: usize = 8;
/// PNG files lighter than this together are not worth a note.
const PNG_NOTE_BYTES: u64 = 4 << 20;

#[derive(Debug, Clone, Default, Serialize)]
pub struct ImageReport {
    /// Files and bytes by extension, each file counted once.
    pub formats: BTreeMap<String, ImageWeight>,
    /// What the Web player loads before the game starts.
    pub startup: ImageWeight,
    /// Shader samplers name these, but nothing loads them before they are first
    /// drawn: no scene sprite, particle effect or image plan entry.
    pub shader_images_loaded_late: Vec<String>,
    /// Shader images in the image plan but in no startup group: ready in time
    /// only if the game's scripts hold them first, which inspect cannot see.
    pub shader_images_held_by_scripts: Vec<String>,
    /// In no static reference and no startup group. A script that draws one by
    /// id (a `geometry3d` texture, a changed sprite) loads it then, unless it
    /// holds it first; inspect does not read scripts.
    pub other_images_loaded_on_demand: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct ImageWeight {
    pub files: usize,
    pub bytes: u64,
}

impl ImageWeight {
    fn add(&mut self, bytes: u64) {
        self.files += 1;
        self.bytes += bytes;
    }
}

impl ImageReport {
    pub(super) fn find(
        paths: &ProjectPaths,
        assets: &[AssetSpec],
        references: &[AssetReference],
        sampled: &BTreeSet<String>,
        plan: &PlanImages,
    ) -> Self {
        let mut report = Self::default();
        let at_startup: BTreeSet<&str> = references
            .iter()
            .filter(|reference| matches!(reference.component.as_str(), "sprite" | "particle_texture"))
            .map(|reference| reference.id.as_str())
            .chain(plan.startup.iter().map(String::as_str))
            .collect();
        let (mut counted, mut counted_at_startup) = (BTreeSet::new(), BTreeSet::new());
        for asset in assets.iter().filter(|asset| asset.kind == "texture2d") {
            let Ok(file) = resolve_project_path(&paths.root, &asset.source) else { continue };
            let Ok(bytes) = fs::metadata(&file).map(|file| file.len()) else { continue };
            if counted.insert(asset.source.as_str()) {
                let format = file.extension().map(|format| format.to_string_lossy().to_lowercase()).unwrap_or_default();
                report.formats.entry(format).or_default().add(bytes);
            }
            let id = asset.id.as_str();
            if at_startup.contains(id) {
                if counted_at_startup.insert(asset.source.as_str()) {
                    report.startup.add(bytes);
                }
            } else {
                let list = match (sampled.contains(id), plan.all.contains(id)) {
                    (true, false) => &mut report.shader_images_loaded_late,
                    (true, true) => &mut report.shader_images_held_by_scripts,
                    (false, _) => &mut report.other_images_loaded_on_demand,
                };
                list.push(id.to_string());
            }
        }
        report
    }

    /// Notes, never warnings: a game may well choose both.
    pub(super) fn notes(&self) -> Vec<Diagnostic> {
        [self.late_note(), self.png_note()].into_iter().flatten().collect()
    }

    fn late_note(&self) -> Option<Diagnostic> {
        let late = &self.shader_images_loaded_late;
        let first = late.iter().take(LISTED).cloned().collect::<Vec<_>>();
        (!late.is_empty()).then(|| {
            note(
                "IMAGES_LOADED_LATE",
                "Shader images load when first drawn",
                format!(
                    "{} images are named only by shader samplers, so the Web player loads each when a mesh or sprite first uses it, and that effect appears without it until then: {}{}. To have them ready, list them in player.image-assets.json, hold them with api.assets.imagePreloads before they are needed, and publish the plan with scripts/prepare-web-image-assets.mjs after the export.",
                    late.len(),
                    first.join(", "),
                    if late.len() > first.len() { ", ... (value.images.shader_images_loaded_late has all)" } else { "" }
                ),
                "docs/web-image-assets.md",
                "game api describe assets.imagePreloads.setOwner",
            )
        })
    }

    fn png_note(&self) -> Option<Diagnostic> {
        let png = self.formats.get("png").copied().unwrap_or_default();
        (png.bytes >= PNG_NOTE_BYTES).then(|| {
            note(
                "IMAGES_AS_PNG",
                "Images ship as PNG",
                format!(
                    "{} PNG files weigh {:.1} MB. Exports copy them as they are. WebP is usually much smaller and every official player reads it; bundles do not compress.",
                    png.files,
                    png.bytes as f64 / 1e6
                ),
                "docs/web-download-size.md",
                "game find \"compress images\"",
            )
        })
    }
}

fn note(code: &str, summary: &str, explanation: String, guide: &str, command: &str) -> Diagnostic {
    let mut note = Diagnostic::warning(code, summary, explanation);
    note.severity = DiagnosticSeverity::Info;
    note.facts = serde_json::json!({"guide": guide});
    note.suggested_actions.push(ActionSuggestion {
        action: "read_guide".to_string(),
        description: format!("Read {guide} in the SDK directory."),
        command: Some(command.to_string()),
    });
    note
}
