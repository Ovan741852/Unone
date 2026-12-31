//! What the GPU runs, for every pipeline of the player: compiled here from its text, or before, where the game was
//! published (`ready`, `make`). Whoever makes a pipeline gives its text and its bind groups and does not see which.
//!
//! A phone's driver takes tens of milliseconds for a text it has not compiled before, and a game has a hundred: the first
//! time it is played, frames stand still for them. On Apple's devices what they compile to does not depend on the device.
use std::{
    ops::Deref,
    sync::{Arc, OnceLock},
};

use unone_shader::{Source, naga::ShaderStage};

use crate::R;

#[cfg(any(target_os = "macos", test))]
pub(crate) mod make;
mod ready;

pub(crate) use ready::{CODE_FILE, ReadyCode};

/// wgpu's device, with the code that was made ready for it.
#[derive(Clone)]
pub(crate) struct GpuDevice {
    device: wgpu::Device,
    code: ReadyCode,
}

impl Deref for GpuDevice {
    type Target = wgpu::Device;
    fn deref(&self) -> &wgpu::Device {
        &self.device
    }
}

impl GpuDevice {
    /// What of `adapter` a device needs to take ready code. It is Metal's: the other systems' drivers compile for one GPU.
    pub(crate) fn features(adapter: &wgpu::Adapter) -> wgpu::Features {
        let takes = adapter.get_info().backend == wgpu::Backend::Metal;
        if takes { adapter.features() & wgpu::Features::PASSTHROUGH_SHADERS } else { wgpu::Features::empty() }
    }

    pub(crate) fn new(device: wgpu::Device, code: ReadyCode) -> Self {
        let takes = device.features().contains(wgpu::Features::PASSTHROUGH_SHADERS);
        Self { device, code: if takes || code.is_making() { code } else { ReadyCode::default() } }
    }

    pub(crate) fn group(&self, label: &str, entries: &[wgpu::BindGroupLayoutEntry]) -> Group {
        let layout = self.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some(label), entries });
        let mut entries = entries.to_vec();
        entries.sort_by_key(|entry| entry.binding);
        Group { layout, entries: entries.into() }
    }

    /// A program of the player's own. `text` has the functions of all its stages.
    pub(crate) fn wgsl<'a>(&'a self, label: &'a str, text: &'a str, groups: &[&Group]) -> Program<'a> {
        self.program(label, Text::Wgsl(text), groups).expect("wgpu translates it")
    }

    /// A program of a game's material: its vertex stage and its fragment stage.
    pub(crate) fn glsl<'a>(&'a self, label: &'a str, stages: [&'a Source; 2], groups: &[&Group]) -> R<Program<'a>> {
        self.program(label, Text::Glsl(stages), groups)
    }

    fn program<'a>(&'a self, label: &'a str, text: Text<'a>, groups: &[&Group]) -> R<Program<'a>> {
        let ready = self.code.find(&text, groups);
        let is_ready = ready.is_some();
        let modules = match ready {
            Some(modules) => modules.map(|(code, functions)| self.ready_module(label, code, functions)),
            None => {
                let modules = self.modules(label, &text)?; // or it is a guess that the game cannot draw
                self.code.missing(label, &text, groups)?;
                modules
            }
        };
        let groups: Vec<_> = groups.iter().map(|group| Some(&group.layout)).collect();
        let layout = wgpu::PipelineLayoutDescriptor { label: Some(label), bind_group_layouts: &groups, immediate_size: 0 };
        Ok(Program { device: self, label, text, layout: self.device.create_pipeline_layout(&layout), modules, is_ready, instead: OnceLock::new() })
    }

    /// The modules of both stages, compiled here.
    fn modules(&self, label: &str, text: &Text<'_>) -> R<[wgpu::ShaderModule; 2]> {
        let module = |source| self.device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some(label), source });
        match text {
            Text::Wgsl(text) => {
                let module = module(wgpu::ShaderSource::Wgsl((*text).into()));
                Ok([module.clone(), module])
            }
            Text::Glsl([vertex, fragment]) => {
                let translated = |source: &Source| Ok::<_, String>(wgpu::ShaderSource::Naga(std::borrow::Cow::Owned(source.translate()?)));
                let (vertex, fragment) = (translated(vertex)?, translated(fragment)?);
                Ok([module(vertex), module(fragment)])
            }
        }
    }

    fn ready_module(&self, label: &str, code: &[u8], functions: &[String]) -> wgpu::ShaderModule {
        let entry_points = functions.iter().map(|name| wgpu::PassthroughShaderEntryPoint { name: name.into(), workgroup_size: (0, 0, 0) }).collect();
        let module = wgpu::ShaderModuleDescriptorPassthrough { label: Some(label), entry_points, metallib: Some(code.into()), ..Default::default() };
        // Safety: `make` compiled it from the text it is found by, with the checks wgpu adds, for the same bind groups. What
        // the player draws has been checked before: every index is one of its mesh (Geometry3D, lod::validate).
        unsafe { self.device.create_shader_module_passthrough(module) }
    }
}

/// A bind group layout that knows what it was made of: where compiled code finds what it reads follows from it.
#[derive(Clone)]
pub(crate) struct Group {
    layout: wgpu::BindGroupLayout,
    /// By their numbers, as wgpu counts their places.
    entries: Arc<[wgpu::BindGroupLayoutEntry]>,
}

impl Deref for Group {
    type Target = wgpu::BindGroupLayout;
    fn deref(&self) -> &wgpu::BindGroupLayout {
        &self.layout
    }
}

enum Text<'a> {
    Wgsl(&'a str),
    /// The vertex stage and the fragment stage.
    Glsl([&'a Source; 2]),
}

/// The code of a vertex stage and a fragment stage, to make pipelines of. Both were made ready or none was: wgpu knows
/// what a stage takes and gives only of those it translated, and checks one against the other.
pub(crate) struct Program<'a> {
    device: &'a GpuDevice,
    label: &'a str,
    text: Text<'a>,
    layout: wgpu::PipelineLayout,
    modules: [wgpu::ShaderModule; 2],
    is_ready: bool,
    /// Compiled here, after the driver refused what was made ready.
    instead: OnceLock<[wgpu::ShaderModule; 2]>,
}

impl Program<'_> {
    /// What `make` makes of two functions of this program. If the driver refuses the ready code in it, which would end the
    /// player, `make` is called again with what is compiled here.
    pub(crate) fn pipeline(&self, functions: [&str; 2], make: impl Fn(&Stages<'_>) -> wgpu::RenderPipeline) -> wgpu::RenderPipeline {
        let stages = |modules| Stages { layout: &self.layout, modules, functions };
        if !self.is_ready {
            return make(&stages(&self.modules));
        }
        let [validation, internal] = [wgpu::ErrorFilter::Validation, wgpu::ErrorFilter::Internal].map(|filter| self.device.push_error_scope(filter));
        let made = make(&stages(&self.modules));
        let refused = [internal, validation].map(|scope| pollster::block_on(scope.pop()));
        let Some(error) = refused.into_iter().flatten().next() else { return made };
        eprintln!("READY_CODE_REFUSED: {}: {error}; it is compiled here instead", self.label);
        make(&stages(self.instead.get_or_init(|| self.device.modules(self.label, &self.text).expect("it was translated to make it ready"))))
    }
}

/// What a pipeline takes of its program.
pub(crate) struct Stages<'a> {
    layout: &'a wgpu::PipelineLayout,
    modules: &'a [wgpu::ShaderModule; 2],
    functions: [&'a str; 2],
}

impl<'a> Stages<'a> {
    pub(crate) fn layout(&self) -> Option<&'a wgpu::PipelineLayout> {
        Some(self.layout)
    }

    pub(crate) fn vertex<'b>(&'b self, buffers: &'b [Option<wgpu::VertexBufferLayout<'b>>]) -> wgpu::VertexState<'b> {
        wgpu::VertexState { module: &self.modules[0], entry_point: Some(self.functions[0]), buffers, compilation_options: Default::default() }
    }

    pub(crate) fn fragment<'b>(&'b self, targets: &'b [Option<wgpu::ColorTargetState>]) -> Option<wgpu::FragmentState<'b>> {
        Some(wgpu::FragmentState { module: &self.modules[1], entry_point: Some(self.functions[1]), targets, compilation_options: Default::default() })
    }
}

impl Text<'_> {
    /// Its parts, each compiled by itself, with the language they are written in.
    fn parts(&self) -> Vec<(&'static str, &str)> {
        match self {
            Text::Wgsl(text) => vec![("wgsl", text)],
            Text::Glsl(stages) => {
                let language = |stage| if stage == ShaderStage::Vertex { "glsl vertex" } else { "glsl fragment" };
                stages.iter().map(|source| (language(source.stage), source.text.as_str())).collect()
            }
        }
    }
}

#[cfg(test)]
impl From<wgpu::Device> for GpuDevice {
    fn from(device: wgpu::Device) -> Self {
        Self::new(device, ReadyCode::default())
    }
}
