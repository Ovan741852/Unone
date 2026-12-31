//! The GLSL around a material's own functions, and its translation.
use naga::{Module, ShaderStage, front::glsl, valid};
use unone_engine::{ShaderInterpolation, ShaderMaterialDefinition, ShaderSamplerType, ShaderUniform};

use crate::{FIRST_ATTRIBUTE, FIRST_INSTANCE, FIRST_VARYING, SAMPLER_ROWS, adapt::adapted, fx_fragment};

pub(crate) const FRAME: &str =
    "layout(set=0,binding=0) uniform UnoneFrame{mat4 unone_view;mat4 unone_projection;vec4 unone_viewport;vec4 unone_clock;};
#define unone_time unone_clock.x
#define unone_frame unone_clock.y
";
pub(crate) const PICTURE: &str = "layout(set=2,binding=0) uniform texture2D unone_image;
layout(set=2,binding=1) uniform sampler unone_image_sampler;
layout(set=2,binding=2) uniform UnoneRows{vec4 unone_rows;};
vec4 unone_picture(vec2 uv){return texture(sampler2D(unone_image,unone_image_sampler),vec2(uv.x,mix(1.0-uv.y,uv.y,unone_rows.x)));}
#define unone_read(source,uv) unone_picture(uv)
vec4 unone_at;
";
// WebGL counts gl_FragCoord from the bottom.
pub(crate) const FRAGMENT_START: &str = "unone_at=vec4(gl_FragCoord.x,unone_viewport.w-gl_FragCoord.y,gl_FragCoord.zw);";
const VERTEX: &str = "layout(location=0) out vec2 unone_uv;
layout(location=1) out vec4 unone_color;
void unone_place(vec4 clip){gl_Position=vec4(clip.xy,(clip.z+clip.w)*0.5,clip.w);}
";
const DEFAULT_VERTEX: &str = "vec4 unoneVertex(vec3 position,mat4 model){return unone_projection*unone_view*model*vec4(position,1.0);}";

/// What a draw tells its program besides the material's uniforms.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Draw {
    /// Fragments below this alpha are dropped; a negative number keeps all.
    pub alpha_cutoff: f32,
    /// Effects: the part has a texture, its table address, its depth bias and its shape.
    pub textured: bool,
    pub part: u32,
    pub depth_bias: f32,
    pub shape: u32,
}

pub(crate) fn vector(size: usize) -> &'static str {
    ["float", "vec2", "vec3", "vec4"][size - 1]
}

fn floats(value: &ShaderUniform) -> Vec<f32> {
    match value {
        ShaderUniform::Float(x) => vec![*x as f32],
        ShaderUniform::Vec2(x) => x.iter().map(|x| *x as f32).collect(),
        ShaderUniform::Vec3(x) => x.iter().map(|x| *x as f32).collect(),
        ShaderUniform::Vec4(x) => x.iter().map(|x| *x as f32).collect(),
    }
}

/// Group 1: `draw`, then the material's uniforms by name, laid out as std140. `replaced` gives a uniform another value
/// than the material's (an effect part's `material.uniforms`).
pub fn draw_bytes<'a>(
    draw: Draw,
    material: Option<&'a ShaderMaterialDefinition>,
    replaced: impl Fn(&str) -> Option<&'a ShaderUniform>,
) -> Vec<u8> {
    let mut out = vec![draw.alpha_cutoff, f32::from(u8::from(draw.textured)), draw.part as f32, draw.depth_bias];
    out.extend([draw.shape as f32, 0., 0., 0.]);
    for (name, value) in material.iter().flat_map(|m| &m.uniforms) {
        let value = floats(replaced(name).unwrap_or(value));
        let align = [1, 2, 4, 4][value.len() - 1];
        out.resize(out.len().next_multiple_of(align), 0.);
        out.extend(value);
    }
    out.resize(out.len().next_multiple_of(4), 0.);
    out.into_iter().flat_map(f32::to_le_bytes).collect()
}

pub(crate) fn draw_block(material: Option<&ShaderMaterialDefinition>) -> String {
    let uniforms = material.iter().flat_map(|m| &m.uniforms);
    let members: String = uniforms.map(|(name, value)| format!("{} {name};", vector(floats(value).len()))).collect();
    format!("layout(set=1,binding=0) uniform UnoneDraw{{vec4 unone_draw;vec4 unone_shape;{members}}};\n")
}

fn varyings(material: Option<&ShaderMaterialDefinition>, direction: &str) -> String {
    let varyings = material.iter().flat_map(|m| &m.varyings).enumerate();
    varyings
        .map(|(i, v)| {
            let flat = if v.interpolation == ShaderInterpolation::Flat { "flat " } else { "" };
            format!("layout(location={}) {flat}{direction} {} {};\n", FIRST_VARYING + i, vector(v.size.into()), v.name)
        })
        .collect()
}

/// Whether the rows of a material's sampler, counted by name, are stored bottom first: 1, or 0.
pub(crate) fn rows_of(sampler: usize) -> String {
    format!("unone_sampler_rows[{}].{}", sampler / 4, ["x", "y", "z", "w"][sampler % 4])
}

/// Group 3 of a material with samplers: each one's picture and how it is read, then whether its rows are stored bottom
/// first. Every way to read a sampler becomes a function of its own, because a picture may be stored either way up.
fn samplers(material: Option<&ShaderMaterialDefinition>, stage: ShaderStage) -> String {
    let Some(material) = material.filter(|m| !m.samplers.is_empty()) else { return String::new() };
    let mut out = format!("layout(set=3,binding={SAMPLER_ROWS}) uniform UnoneSamplerRows{{vec4 unone_sampler_rows[2];}};\n");
    for (i, (name, sampler)) in material.samplers.iter().enumerate() {
        let (picture, read) = (2 * i, 2 * i + 1);
        let int = if sampler.kind == ShaderSamplerType::Int { "i" } else { "" };
        out.push_str(&format!(
            "layout(set=3,binding={picture}) uniform {int}texture2D unone_image_{name};
layout(set=3,binding={read}) uniform sampler unone_reads_{name};\n"
        ));
        let sampler = format!("unone_image_{name},unone_reads_{name}");
        out.push_str(&match int {
            "" => float_reads(stage, name, "", &sampler, &rows_of(i)),
            _ => int_reads(name, "", &sampler),
        });
    }
    out
}

/// `unone_texture_<name>` and the other ways to read a `sampler2D`, whose `parameters` come first.
pub(crate) fn float_reads(stage: ShaderStage, name: &str, parameters: &str, sampler: &str, rows: &str) -> String {
    let read = format!("sampler2D({sampler})");
    let at = format!("vec2(uv.x,mix(1.0-uv.y,uv.y,{rows}))");
    // Only a fragment knows how fast its coordinates change.
    let plain = if stage == ShaderStage::Fragment { format!("texture({read},{at})") } else { format!("textureLod({read},{at},0.0)") };
    format!(
        "vec4 unone_texture_{name}({parameters}vec2 uv){{return {plain};}}
vec4 unone_textureLod_{name}({parameters}vec2 uv,float lod){{return textureLod({read},{at},lod);}}
vec4 unone_textureGrad_{name}({parameters}vec2 uv,vec2 dx,vec2 dy){{return textureGrad({read},{at},dx,dy);}}
ivec2 unone_textureSize_{name}({parameters}int lod){{return textureSize({read},lod);}}
vec4 unone_texelFetch_{name}({parameters}ivec2 p,int lod){{
 int up=textureSize({read},lod).y-1-p.y;return texelFetch({read},ivec2(p.x,{rows}>0.5?p.y:up),lod);
}}
"
    )
}

/// The same for an `isampler2D`: data textures only, stored bottom first. Integers are never filtered, so a coordinate
/// names a texel.
pub(crate) fn int_reads(name: &str, parameters: &str, sampler: &str) -> String {
    let read = format!("isampler2D({sampler})");
    format!(
        "ivec2 unone_textureSize_{name}({parameters}int lod){{return textureSize({read},lod);}}
ivec4 unone_texelFetch_{name}({parameters}ivec2 p,int lod){{return texelFetch({read},p,lod);}}
ivec4 unone_texture_{name}({parameters}vec2 uv){{
 ivec2 size=textureSize({read},0);return texelFetch({read},clamp(ivec2(floor(uv*vec2(size))),ivec2(0),size-1),0);
}}
ivec4 unone_textureLod_{name}({parameters}vec2 uv,float lod){{return {again};}}
ivec4 unone_textureGrad_{name}({parameters}vec2 uv,vec2 dx,vec2 dy){{return {again};}}
",
        again = format_args!("unone_texture_{name}({}uv)", if parameters.is_empty() { String::new() } else { format!("{sampler},") }),
    )
}

pub(crate) fn material_fragment(material: &ShaderMaterialDefinition) -> String {
    adapted(material, ShaderStage::Fragment, &material.fragment)
}

/// The function of every stage. Not GLSL's `main`: Metal has no function of that name.
const ENTRY: &str = "unone_stage";

/// The whole text of one stage, before it is translated.
#[derive(Clone, Debug)]
pub struct Source {
    /// The material it belongs to, for errors.
    pub name: String,
    pub stage: ShaderStage,
    pub text: String,
}

impl Source {
    /// The name of the stage's function in a translated module.
    pub const ENTRY: &str = ENTRY;

    pub(crate) fn new(name: &str, stage: ShaderStage, text: String) -> Self {
        Self { name: name.into(), stage, text }
    }

    pub fn translate(&self) -> Result<Module, String> {
        let failed = |message: String| format!("SHADER_COMPILE_FAILED: {}\n{message}", self.name);
        let parsed = glsl::Frontend::default().parse(&glsl::Options::from(self.stage), &self.text);
        let mut module = parsed.map_err(|error| failed(error.emit_to_string(&self.text)))?;
        valid::Validator::new(valid::ValidationFlags::all(), valid::Capabilities::empty())
            .validate(&module)
            .map_err(|error| failed(error.emit_to_string(&self.text)))?;
        for entry in &mut module.entry_points {
            entry.name = ENTRY.into();
        }
        Ok(module)
    }
}

/// The vertex stage of a sprite drawn with a material (the instances of `sprite.wgsl`).
pub fn sprite_vertex() -> Source {
    let source = format!(
        "#version 450 core
{FRAME}{VERTEX}layout(location=0) in vec2 corner;layout(location=1) in vec2 uv;layout(location=2) in vec2 center;layout(location=3) in vec2 size;
layout(location=4) in float rotation;layout(location=5) in float layer;layout(location=6) in vec4 cell;layout(location=7) in float opacity;
void main(){{
 vec2 p=corner*size;float c=cos(rotation),s=sin(rotation);
 unone_uv=vec2(cell.x+uv.x*cell.z,1.0-(cell.y+uv.y*cell.w));unone_color=vec4(1.0,1.0,1.0,opacity);
 unone_place(unone_projection*unone_view*vec4(center+vec2(p.x*c-p.y*s,p.x*s+p.y*c),0.0,1.0));
 // The depth sprite.wgsl gives a sprite of this layer, to the bit.
 gl_Position.z=0.505-clamp(layer/1000.0,-900.0,900.0)/2000.0;
}}"
    );
    Source::new("sprite", ShaderStage::Vertex, source)
}

pub fn sprite_fragment(id: &str, material: &ShaderMaterialDefinition) -> Source {
    mesh_fragment(id, Some(material), false)
}

/// What a fragment below the cutoff alpha does. Only a cutout drops any: a phone's GPU shades nothing that another solid
/// mesh hides, but not once a program may drop a fragment, even one that never does.
pub(crate) const fn drops(cutout: bool) -> &'static str {
    if cutout { "\n if(unone_out.a<unone_draw.x)discard;" } else { "" }
}

/// The fragment stage of a mesh or a sprite; without a material, texture times colour.
pub fn mesh_fragment(id: &str, material: Option<&ShaderMaterialDefinition>, cutout: bool) -> Source {
    let shade = match material {
        Some(material) => material_fragment(material),
        None => "vec4 unoneShade(vec2 uv,vec4 color){return color;}".into(),
    };
    let source = format!(
        "#version 450 core
{FRAME}{}{PICTURE}{}layout(location=0) in vec2 unone_uv;
layout(location=1) in vec4 unone_color;
{}layout(location=0) out vec4 unone_out;
{shade}
void main(){{{FRAGMENT_START}
 unone_out=unoneShade(unone_uv,unone_picture(unone_uv)*unone_color);{}
}}",
        draw_block(material),
        samplers(material, ShaderStage::Fragment),
        varyings(material, "in"),
        drops(cutout),
    );
    Source::new(id, ShaderStage::Fragment, source)
}

/// The vertex stage of `api.geometry3d` meshes: the material's, or the camera's placement.
pub fn mesh_vertex(id: &str, material: Option<&ShaderMaterialDefinition>) -> Source {
    let attributes: String = material
        .iter()
        .flat_map(|m| &m.attributes)
        .enumerate()
        .map(|(i, a)| format!("layout(location={}) in {} {};\n", FIRST_ATTRIBUTE as usize + i, vector(a.size.into()), a.name))
        .collect();
    let own = material.and_then(|m| m.vertex.as_deref().map(|vertex| adapted(m, ShaderStage::Vertex, vertex)));
    let vertex = own.as_deref().unwrap_or(DEFAULT_VERTEX);
    let copy = |i: u32| FIRST_INSTANCE + i;
    let source = format!(
        "#version 450 core
{FRAME}{}{}{VERTEX}{}layout(location=0) in vec3 position;layout(location=1) in vec2 uv;layout(location=2) in vec4 color;
#define unone_copy int(unone_origin.w)
{attributes}layout(location={}) in vec3 unone_axis_x;layout(location={}) in vec3 unone_axis_y;layout(location={}) in vec3 unone_axis_z;
layout(location={}) in vec4 unone_origin;layout(location={}) in vec4 unone_tint;
{vertex}
void main(){{
 unone_uv=uv;unone_color=color*unone_tint;
 mat4 unone_model=mat4(vec4(unone_axis_x,0.0),vec4(unone_axis_y,0.0),vec4(unone_axis_z,0.0),vec4(unone_origin.xyz,1.0));
 unone_place(unoneVertex(position,unone_model));
}}",
        draw_block(material),
        samplers(material, ShaderStage::Vertex),
        varyings(material, "out"),
        copy(0),
        copy(1),
        copy(2),
        copy(3),
        copy(4),
    );
    Source::new(id, ShaderStage::Vertex, source)
}

/// Whether a native player can build `material`; what an export checks.
pub fn check(id: &str, material: &ShaderMaterialDefinition) -> Result<(), String> {
    mesh_vertex(id, Some(material)).translate()?;
    // A material of effect parts may read the piece (fx_age, fx_u, fxParam), which a mesh does not have.
    match mesh_fragment(id, Some(material), true).translate() {
        Err(error) => fx_fragment(id, Some(material), true).and_then(|source| source.translate()).map(drop).map_err(|_| error),
        Ok(_) => Ok(()),
    }
}
