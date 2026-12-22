//! The API catalogue: one file per binding namespace, named like its
//! bindings in runtime/bindings/. `descriptors` fixes the catalogue order,
//! which an empty `game api search` lists and search breaks ties by. Some
//! namespaces come in several parts only to keep that order. A new function
//! goes at the end of its namespace's last part (for `api.input`,
//! `input::actions_and_devices`), and a new namespace in a new file whose
//! part is appended at the end.

use super::{ApiDescriptor, ApiParameter};

mod application;
mod assets;
mod audio;
mod bytes;
mod camera;
mod debug;
mod entity;
mod fx;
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
mod tween;
mod ui;

/// Every API function the runtime binds, in catalogue order.
pub(super) fn descriptors() -> Vec<ApiDescriptor> {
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
    let image_preloads = assets::image_preload_aliases(&result);
    result.extend(image_preloads);
    result.extend(ui::components());
    result.extend(bytes::views());
    result.extend(sprite::descriptors());
    result.extend(heightfield::descriptors());
    result.extend(geometry3d::descriptors());
    result.extend(fx::descriptors());
    result.extend(texture::descriptors());
    result.extend(profile::descriptors());
    result.extend(shader::set_texture());
    result.extend(projected::descriptors());
    result.extend(spatial::descriptors());
    result.extend(physics::physics3d());
    result.extend(jobs::descriptors());
    result.extend(tween::descriptors());
    result
}

fn parameter(name: &str, type_name: &str, meaning: &str) -> ApiParameter {
    ApiParameter { name: name.to_string(), type_name: type_name.to_string(), meaning: meaning.to_string() }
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
