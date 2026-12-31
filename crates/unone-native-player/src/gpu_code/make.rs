//! Making the code of a game ready where it is published (`--ready-code`, on a Mac): the game runs without a window, as
//! `prepare` runs it and then as a player draws it; every text that would be compiled is translated to Metal's language and
//! compiled by Apple's compiler for the devices the game is played on.
use std::{
    collections::BTreeMap,
    sync::{Mutex, PoisonError},
};

use unone_shader::{
    msl::{Msl, Place, Slot, msl},
    naga::{ShaderStage, front::wgsl},
};

use super::{Group, Text, ready::{Kind, key}};
use crate::R;

/// What a game draws with.
#[derive(Default)]
pub(super) struct Collected {
    /// By their keys.
    texts: Mutex<BTreeMap<String, Msl>>,
    /// What cannot be made ready, and why.
    skipped: Mutex<Vec<String>>,
}

impl Collected {
    /// An error is one the text has everywhere, also where it is compiled for a player.
    pub(super) fn add(&self, label: &str, text: &Text<'_>, groups: &[&Group]) -> R<()> {
        let modules = match text {
            Text::Wgsl(text) => vec![wgsl::parse_str(text).map_err(|error| error.emit_to_string(text))?],
            Text::Glsl(stages) => stages.iter().map(|source| source.translate()).collect::<R<_>>()?,
        };
        for ((language, text), module) in text.parts().into_iter().zip(&modules) {
            let made = match key(language, text, groups) {
                Some(key) => msl(module, |stage| places(groups, stage)).map(|made| (key, made)),
                None => Err("it reads what only wgpu can hand it".into()),
            };
            match made {
                Ok((key, made)) => drop(self.texts.lock().unwrap_or_else(PoisonError::into_inner).insert(key, made)),
                Err(why) => self.skipped.lock().unwrap_or_else(PoisonError::into_inner).push(format!("{label}: {why}")),
            }
        }
        Ok(())
    }
}

/// Where wgpu puts what a stage reads: one after another, group by group, each kind counted for itself.
fn places(groups: &[&Group], stage: ShaderStage) -> Vec<(Place, Slot)> {
    let sees = if stage == ShaderStage::Vertex { wgpu::ShaderStages::VERTEX } else { wgpu::ShaderStages::FRAGMENT };
    let mut next = [0u8; 3];
    let entries = (0u32..).zip(groups).flat_map(|(group, layout)| layout.entries.iter().map(move |entry| (group, entry)));
    let seen = entries.filter(|(_, entry)| entry.visibility.contains(sees));
    seen.filter_map(|(group, entry)| {
        let kind = Kind::of(entry)?;
        let at = next[kind as usize];
        next[kind as usize] += 1;
        let slot = match kind {
            Kind::Buffer => Slot::Buffer(at),
            Kind::Texture => Slot::Texture(at),
            Kind::Sampler => Slot::Sampler(at),
        };
        Some((Place { group, binding: entry.binding }, slot))
    })
    .collect()
}

#[cfg(target_os = "macos")]
pub(crate) use apple::make;

#[cfg(target_os = "macos")]
mod apple {
    use std::{path::Path, process::Command, time::Instant};

    use serde_json::json;
    use unone_shader::msl::Msl;

    use super::super::ReadyCode;
    use crate::{PackageLoader, R, Settings, app::App, offscreen, prepare::prepare_opened, render::in_parallel, save};

    /// A phone's screen, and how many frames of the game are drawn on it.
    const SCREEN: ([u32; 2], f64) = ([2556, 1179], 3.);
    const FRAMES: u64 = 120;

    /// What the code is made for: Apple's name of the SDK, the version of the language and the oldest system.
    const TARGETS: [[&str; 3]; 3] = [
        ["iphoneos", "ios-metal2.4", "air64-apple-ios15.0"],
        ["iphonesimulator", "ios-metal2.4", "air64-apple-ios15.0-simulator"],
        ["macosx", "macos-metal2.4", "air64-apple-macos12.0"],
    ];

    /// Writes the ready code of the package in `root` for `sdk` to `file`.
    pub(crate) fn make(root: &Path, sdk: &str, file: &Path) -> R<()> {
        let target = TARGETS.iter().find(|target| target[0] == sdk).ok_or("INVALID_READY_CODE_SDK: use iphoneos, iphonesimulator or macosx")?;
        let code = ReadyCode::collecting();
        // What it cannot run is missing in the file and compiled on the device: no reason to have none of it.
        for problem in [prepared(root, &code), drawn(root, &code)].into_iter().filter_map(Result::err) {
            eprintln!("READY_CODE_INCOMPLETE: {problem}");
        }
        let texts: Vec<(String, Msl)> = std::mem::take(&mut *code.collected().texts.lock().unwrap()).into_iter().collect();
        if texts.is_empty() {
            return Err("READY_CODE_EMPTY: the game drew nothing".into());
        }
        let work = file.with_extension("making");
        std::fs::create_dir_all(&work).map_err(|error| error.to_string())?;
        let compiled = in_parallel(texts.len(), usize::MAX, |i| compile(&work, target, &texts[i]));
        std::fs::remove_dir_all(&work).map_err(|error| error.to_string())?;
        let mut skipped = std::mem::take(&mut *code.collected().skipped.lock().unwrap());
        let mut made = Vec::new();
        for ((key, text), compiled) in texts.into_iter().zip(compiled) {
            match compiled {
                Ok(code) => made.push((key, code, text.functions)),
                Err(why) => skipped.push(why),
            }
        }
        let count = made.len();
        let bytes = ReadyCode::file(made)?;
        std::fs::write(file, &bytes).map_err(|error| format!("{}: {error}", file.display()))?;
        crate::emit(&json!({"ready_code": {"sdk": sdk, "texts": count, "bytes": bytes.len(), "skipped": skipped}}));
        Ok(())
    }

    fn opened(root: &Path, code: &ReadyCode) -> R<PackageLoader<impl FnMut(&str) -> R<Vec<u8>> + Send + use<>>> {
        PackageLoader::open(crate::package_reader(root)?).map(|loader| loader.with_code(code.clone()))
    }

    /// What is built for a game before it is opened, with all its scene says it will need.
    fn prepared(root: &Path, code: &ReadyCode) -> R<()> {
        prepare_opened(opened(root, code)?, Settings::default(), nowhere())
    }

    /// Nobody plays: the game starts without a save and keeps none.
    fn nowhere() -> save::Store {
        save::Store::ReadOnly(std::env::temp_dir().join("unone-ready-code"))
    }

    /// What its first pictures are drawn with, and what every game is.
    fn drawn(root: &Path, code: &ReadyCode) -> R<()> {
        let ([width, height], ratio) = SCREEN;
        let settings = Settings { width: Some(width), height: Some(height), pixel_ratio: Some(ratio), offscreen: true, frames: FRAMES, ..Default::default() };
        let mut app = App::new(opened(root, code)?.finish()?, settings, None, Instant::now(), nowhere())?;
        offscreen::run(&mut app)
    }

    fn compile(work: &Path, [sdk, version, target]: &[&str; 3], (key, text): &(String, Msl)) -> R<Vec<u8>> {
        let (source, library) = (work.join(format!("{key}.metal")), work.join(format!("{key}.metallib")));
        std::fs::write(&source, &text.text).map_err(|error| error.to_string())?;
        // As the driver is told by wgpu: fast arithmetic, and positions that come out alike in every program.
        let options = [&format!("-std={version}"), "-target", target, "-ffast-math", "-fpreserve-invariance", "-w"];
        let done = Command::new("xcrun").args(["-sdk", sdk, "metal"]).args(options).arg("-o").arg(&library).arg(&source).output();
        let done = done.map_err(|error| format!("xcrun: {error}"))?;
        if !done.status.success() {
            return Err(format!("{key}: {}", String::from_utf8_lossy(&done.stderr).chars().take(600).collect::<String>()));
        }
        std::fs::read(&library).map_err(|error| error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use unone_shader::{Source, mesh_fragment, mesh_vertex};

    use super::super::{GpuDevice, ReadyCode};
    use super::*;

    const OWN: &str = "
@group(0) @binding(0) var<uniform> place: vec4f;
@group(1) @binding(2) var<uniform> tint: vec4f;
@group(1) @binding(0) var picture: texture_2d<f32>;
@group(1) @binding(1) var reads: sampler;
@group(2) @binding(0) var<uniform> more: vec4f;
@vertex fn vs() -> @builtin(position) vec4f { return place; }
@fragment fn fs() -> @location(0) vec4f { return textureSample(picture, reads, place.xy) * tint; }
@fragment fn elsewhere() -> @location(0) vec4f { return more; }
";

    fn device(code: ReadyCode) -> GpuDevice {
        let instance = wgpu::Instance::default();
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
        GpuDevice::new(pollster::block_on(adapter.request_device(&Default::default())).unwrap().0, code)
    }

    #[test]
    #[ignore = "requires a native GPU; run explicitly on a verified host"]
    fn a_text_is_made_ready_for_the_places_wgpu_gives_what_it_reads() {
        let code = ReadyCode::collecting();
        let device = device(code.clone());
        let entry = |binding, visibility, ty| wgpu::BindGroupLayoutEntry { binding, visibility, ty, count: None };
        let (both, fragment) = (wgpu::ShaderStages::VERTEX_FRAGMENT, wgpu::ShaderStages::FRAGMENT);
        let uniform = wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None };
        let picture = wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
        let sampler = wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering);
        let (first, draw) = (device.group("first", &[entry(0, both, uniform)]), device.group("draw", &[entry(0, both, uniform)]));
        // Not in the order of their numbers.
        let second = device.group("second", &[entry(2, fragment, uniform), entry(0, fragment, picture), entry(1, fragment, sampler)]);
        let groups = [&first, &second];
        device.wgsl("own", OWN, &groups);
        let stages = [mesh_vertex("engine", None), mesh_fragment("engine", None, false)];
        let of_material = [&first, &draw, &second];
        device.glsl("material", stages.each_ref(), &of_material).unwrap();
        crate::startup::build(&device, wgpu::TextureFormat::Rgba8Unorm);

        let collected = code.collected();
        assert_eq!(*collected.skipped.lock().unwrap(), [""; 0]);
        let texts = std::mem::take(&mut *collected.texts.lock().unwrap());
        assert_eq!(texts.len(), 4);
        let own = &texts[&key("wgsl", OWN, &groups).unwrap()];
        assert_eq!(own.functions, ["vs", "fs"], "what reads a group this pipeline does not have is none of its functions");
        let fragment = own.text.split("fragment ").nth(1).unwrap();
        for place in ["place [[buffer(0)]]", "tint [[buffer(1)]]", "picture [[texture(0)]]", "reads [[sampler(0)]]"] {
            assert!(fragment.contains(place), "{place} in {fragment}");
        }
        assert!(texts.values().filter(|made| made.functions == [Source::ENTRY]).count() == 2);

        let ready = ReadyCode::read(Some(ReadyCode::file(texts.into_iter().map(|(key, made)| (key, made.text.into_bytes(), made.functions))).unwrap()));
        assert!(ready.find(&Text::Wgsl(OWN), &groups).is_some());
        assert!(ready.find(&Text::Glsl(stages.each_ref()), &of_material).is_some());
        assert!(ready.find(&Text::Wgsl(OWN), &[&first]).is_none(), "other groups, other places");
        let other = mesh_fragment("engine", None, true);
        assert!(ready.find(&Text::Glsl([&stages[0], &other]), &of_material).is_none(), "one stage of two is none");
    }
}
