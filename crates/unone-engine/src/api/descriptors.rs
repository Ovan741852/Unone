//! The API catalogue: one file per binding namespace, named like its
//! bindings in runtime/bindings/. A new function's descriptor goes in its
//! namespace's file, inside the function that `descriptors` lists for that
//! part of the catalogue; that list fixes the order.

use super::{ApiDescriptor, ApiParameter};

mod application;
mod assets;
mod audio;
mod bytes;
mod camera;
mod debug;
mod entity;
mod geometry3d;
mod heightfield;
mod host_time;
mod input;
mod jobs;
mod lighting;
mod log;
mod material;
mod network;
mod observation;
mod physics;
mod presentation;
mod profile;
mod projected;
mod random;
mod render;
mod save;
mod shader;
mod spatial;
mod sprite;
mod texture;
mod ui;

/// Every API function the runtime binds, in catalogue order.
pub(super) fn descriptors() -> Vec<ApiDescriptor> {
    // The catalogue order: an empty `game api search` lists it, and search
    // breaks ties by it.
    let mut result: Vec<ApiDescriptor> = [
        input::host_and_text(),
        render::set_pass(),
        lighting::set(),
        material::descriptors(),
        lighting::get(),
        render::get_pass(),
        assets::descriptors(),
        bytes::descriptors(),
        host_time::descriptors(),
        application::escape_and_presenting(),
        network::descriptors(),
        application::request_quit(),
        presentation::instances3d(),
        debug::descriptors(),
        physics::sweep_sphere(),
        shader::descriptors(),
        presentation::particle(),
        entity::descriptors(),
        physics::physics2d(),
        camera::camera(),
        presentation::animation(),
        presentation::effect(),
        audio::descriptors(),
        input::actions_and_devices(),
        random::descriptors(),
        observation::descriptors(),
        ui::descriptors(),
        save::descriptors(),
        log::descriptors(),
        camera::camera3d(),
    ]
    .into_iter()
    .flatten()
    .collect();
    // Both Luau names expose the same table. Keep their descriptions and examples in sync.
    let neutral_preloads: Vec<_> = result.iter().filter(|entry| entry.name.starts_with("assets.imageGroups."))
        .cloned().map(|mut entry| {
            entry.name = entry.name.replace("imageGroups.", "imagePreloads.");
            entry.example = entry.example.replace("imageGroups.", "imagePreloads.");
            for name in &mut entry.related_apis { *name = name.replace("imageGroups.", "imagePreloads."); }
            entry
        }).collect();
    result.extend(neutral_preloads);
    result.extend(ui::components());
    result.extend(bytes::views());
    result.extend(sprite::descriptors());
    result.extend(heightfield::descriptors());
    result.extend(geometry3d::descriptors());
    result.extend(texture::descriptors());
    result.extend(profile::descriptors());
    result.extend(shader::set_texture());
    result.extend(projected::descriptors());
    result.extend(spatial::descriptors());
    result.extend(physics::physics3d());
    result.extend(jobs::descriptors());
    result
}

fn parameter(name: &str, type_name: &str, meaning: &str) -> ApiParameter {
    ApiParameter {
        name: name.to_string(),
        type_name: type_name.to_string(),
        meaning: meaning.to_string(),
    }
}

#[allow(clippy::too_many_arguments)]
fn descriptor(
    name: &str,
    category: &str,
    purpose: &str,
    when_to_use: &str,
    when_not_to_use: &str,
    parameters: Vec<ApiParameter>,
    returns: &str,
    side_effects: Vec<&str>,
    frame_semantics: &str,
    common_errors: Vec<&str>,
    example: &str,
    related_apis: Vec<&str>,
) -> ApiDescriptor {
    ApiDescriptor {
        name: name.to_string(),
        category: category.to_string(),
        purpose: purpose.to_string(),
        when_to_use: when_to_use.to_string(),
        when_not_to_use: when_not_to_use.to_string(),
        parameters,
        returns: returns.to_string(),
        side_effects: side_effects.into_iter().map(str::to_string).collect(),
        frame_semantics: frame_semantics.to_string(),
        common_errors: common_errors.into_iter().map(str::to_string).collect(),
        example: example.to_string(),
        related_apis: related_apis.into_iter().map(str::to_string).collect(),
    }
}
