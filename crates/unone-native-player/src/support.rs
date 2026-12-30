//! What this host cannot show: some of it stops the game, some is left out
//! with a warning.
use std::collections::BTreeSet;

use unone_engine::WorldSnapshot;

use crate::{R, render, ui};

/// Fail on what this host cannot present: Web-only UI, geometry, textures,
/// camera projections, blending and render pass extensions.
pub(crate) fn ensure_native_supported(snapshot: &WorldSnapshot) -> R<()> {
    if let Some(tree)=&snapshot.ui {ui::ensure_images_supported(tree)?;}
    if snapshot.projected_frame.is_some(){return Err("HOST_PROJECTED_FRAME_UNSUPPORTED: encoded reference Frame requires official WebGL2 profile".into());}
    render::ensure_scene_supported(snapshot)?;
    if snapshot.camera3d.as_ref().is_some_and(|c|c.curvature!=0.0||c.rect.is_some()||c.handedness!=unone_engine::CameraHandedness::Right){
        return Err("HOST_CAMERA_PROJECTION_UNSUPPORTED: camera curvature, rect and left handedness require the official Web player; export Web".into());
    }
    if snapshot.projected_geometry.values().any(|batch|batch.blend!=unone_engine::ProjectedBlend::Opaque) {
        return Err("PROJECTED_BLEND_UNSUPPORTED: source_over and add require the official WebGL projected renderer; native sRGB hardware blending does not implement the encoded-color contract".into());
    }
    // Native executes every built-in pass kind (ADR 0048); host extensions
    // are Web JavaScript modules, left out here when the game says it can do without them.
    if let Some(pipeline) = &snapshot.render_pipeline {
        let unsupported: Vec<_> = pipeline.passes.iter()
            .filter(|pass| !pass.optional && !unone_engine::BUILTIN_RENDER_PASSES.contains(&pass.kind.as_str()))
            .map(|pass| format!("{} ({})", pass.id, pass.kind)).collect();
        if !unsupported.is_empty() {
            return Err(format!("NATIVE_RENDER_PASS_UNSUPPORTED: native wgpu executes the built-in passes ({}) but not host extensions, which are Web modules; mark them \"optional\": true, remove them or export Web for {}", unone_engine::BUILTIN_RENDER_PASSES.join(", "), unsupported.join(", ")));
        }
    }
    Ok(())
}

/// Warnings about presentations this host leaves out, one for each.
#[derive(Default)]
pub(crate) struct Unsupported(BTreeSet<String>);

impl Unsupported {
    pub(crate) fn note(&mut self, snapshot: &WorldSnapshot) {
        for effect in &snapshot.effects {
            self.0.insert(format!(
                "NATIVE_PRESENTATION_UNSUPPORTED: Effekseer effect '{}' is not rendered by this host",
                effect.asset
            ));
        }
        for entity in snapshot.entities.values() {
            if let Some(animation) = &entity.animation {
                self.0.insert(format!(
                    "NATIVE_PRESENTATION_UNSUPPORTED: Spine animation '{}' on '{}' is not rendered by this host",
                    animation.animation, entity.id
                ));
            }
        }
    }

    pub(crate) fn warnings(&self) -> &BTreeSet<String> {
        &self.0
    }
}
