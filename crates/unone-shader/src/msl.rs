//! A translated text in Metal's language, for a compiler that runs where a game is published: what wgpu writes on the
//! player's device, but for the vertices, which Metal reads from its own vertex descriptor.
use naga::{
    Module, ShaderStage,
    back::msl::{BindSamplerTarget, BindTarget, EntryPointResources, Options, PipelineOptions, write_string},
    proc::{
        BoundsCheckPolicies,
        BoundsCheckPolicy::{Restrict, Unchecked},
    },
    valid::{Capabilities, ValidationFlags, Validator},
};

pub use naga::ResourceBinding as Place;

/// Where Metal finds what a stage reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Buffer(u8),
    Texture(u8),
    Sampler(u8),
}

pub struct Msl {
    pub text: String,
    /// The names of its functions, one for each stage.
    pub functions: Vec<String>,
}

/// The oldest version of the language that has all of it, so that one compilation serves every system that is supported.
const VERSION: (u8, u8) = (2, 4);

/// `slots`: where each stage finds what it reads.
pub fn msl(module: &Module, slots: impl Fn(ShaderStage) -> Vec<(Place, Slot)>) -> Result<Msl, String> {
    let info = Validator::new(ValidationFlags::all(), Capabilities::empty()).validate(module).map_err(|error| format!("{error:?}"))?;
    let resources = |stage| {
        let resources = slots(stage).into_iter().map(|(place, slot)| {
            let mut target = BindTarget::default();
            match slot {
                Slot::Buffer(at) => target.buffer = Some(at),
                Slot::Texture(at) => target.texture = Some(at),
                Slot::Sampler(at) => target.sampler = Some(BindSamplerTarget::Resource(at)),
            }
            (place, target)
        });
        EntryPointResources { resources: resources.collect(), ..Default::default() }
    };
    let options = Options {
        lang_version: VERSION,
        per_entry_point_map: module.entry_points.iter().map(|entry| (entry.name.clone(), resources(entry.stage))).collect(),
        // The checks of wgpu's create_shader_module.
        bounds_check_policies: BoundsCheckPolicies { index: Restrict, buffer: Restrict, image_load: Restrict, binding_array: Unchecked },
        force_loop_bounding: true,
        emit_int_div_checks: true,
        spirv_cross_compatibility: false,
        fake_missing_bindings: false,
        ..Default::default()
    };
    let (text, translated) = write_string(module, &info, &options, &PipelineOptions::default()).map_err(|error| error.to_string())?;
    let names = module.entry_points.iter().zip(translated.entry_point_names);
    let mut functions = Vec::new();
    for (entry, name) in names {
        match name {
            Ok(name) if name == entry.name => functions.push(name),
            // A pipeline asks for the function by the name its text gives it.
            Ok(name) => return Err(format!("Metal cannot have a function named '{}' ({name})", entry.name)),
            // It reads what has no slot: of the pipelines of a text, those with these slots do not have it.
            Err(_) => {}
        }
    }
    if functions.is_empty() { Err("none of its functions has all it reads".into()) } else { Ok(Msl { text, functions }) }
}
