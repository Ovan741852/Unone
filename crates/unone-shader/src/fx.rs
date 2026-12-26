//! The stages of `api.fx` parts. Their GLSL is the Web player's own (web/renderer/fx.js): one text, so a piece moves the
//! same way in both players. Only the declarations around it change.
use naga::{Module, ShaderStage};
use unone_engine::{
    ShaderMaterialDefinition,
    fx::{FX_RECORD, MAX_FX_CLOCKS, P_FIRST, PART_HEADER, POINTS, ROW_TEXELS, SLOTS},
};

use crate::glsl::{FRAGMENT_START, FRAME, PICTURE, draw_block, drops, material_fragment, translate};

const WEB: &str = include_str!("../../../web/renderer/fx.js");
/// Texels per row of the table, row and record textures.
pub const FX_TABLE_WIDTH: u32 = 1024;
/// Group 3, binding 3: one vec4 per clock (its time as two floats), then width, up axis, slots and 0.
pub const FX_SHARED_BYTES: usize = 16 * MAX_FX_CLOCKS + 16;

const TABLES: &str = "layout(set=3,binding=0) uniform texture2D fxTable;
layout(set=3,binding=1) uniform texture2D fxRows;
layout(set=3,binding=2) uniform texture2D fxRecords;
vec4 fxFetch(texture2D t,int i){return texelFetch(t,ivec2(i-(i/fxWidth)*fxWidth,i/fxWidth),0);}
#define fxPart int(unone_draw.z+0.5)
#define fxDepthBias unone_draw.w
#define fxTextured (unone_draw.y>0.5)
#define fxShape int(unone_shape.x+0.5)
";
const VARYINGS: [(&str, &str); 9] = [
    ("", "vec2 unone_uv"),
    ("", "vec4 unone_color"),
    ("", "vec2 fx_shape_uv"),
    ("", "float fx_age"),
    ("", "float fx_end"),
    ("", "float fx_u"),
    ("flat ", "float fx_seed"),
    ("flat ", "float fx_index"),
    ("flat ", "float fx_slot"),
];

/// What a part's vertex stage is built for (`fxPartDefines` in fx.js), read from its header in the table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FxDefines([u8; 12]);

const DEFINES: [&str; 12] = [
    "FX_SHAPE", "FX_PLANE", "FX_PATH", "FX_EASE", "FX_SHEET", "FX_WORLD", "FX_ALIGN", "FX_SWEEP_MIDDLE", "FX_ANCHOR_BOTTOM", "FX_SPAN",
    "FX_JAG", "FX_BRANCH",
];

impl FxDefines {
    /// `header`: the first three texels of the part's block (fx/layout.rs).
    pub fn new(header: &[f32; 12]) -> Self {
        let flags = header[3] as u32;
        let flag = |bit: u32| u8::from(flags & (1 << bit) != 0);
        let (shape, plane, path, ease) = (header[0] as u8, header[4] as u8, header[8] as u8, header[9] as u8);
        let sheet = u8::from(header[10] > 0.);
        Self([shape, plane, path, ease, sheet, flag(0), flag(1), flag(2), flag(3), flag(4), flag(5), flag(6)])
    }

    fn glsl(self) -> String {
        DEFINES.iter().zip(self.0).map(|(name, value)| format!("#define {name} {value}\n")).collect()
    }
}

/// The JavaScript template string that follows `start` in fx.js, its `${...}` numbers filled in.
fn template(start: &str) -> String {
    let web = WEB.replace("\r\n", "\n");
    let from = web.find(start).unwrap_or_else(|| panic!("fx.js has no {start}")) + start.len();
    let text = &web[from..from + web[from..].find('`').expect("a template string ends")];
    let number = |name: &str| match name.trim() {
        "SLOTS" => SLOTS,
        "MAX_CLOCKS" => MAX_FX_CLOCKS,
        "ROW_TEXELS" => ROW_TEXELS,
        "PART_HEADER" => PART_HEADER,
        "POINTS" => POINTS,
        "P_FIRST" => P_FIRST,
        "RECORD" => FX_RECORD,
        other => panic!("fx.js uses {other}, which this player does not know"),
    };
    let mut out = String::new();
    for (i, piece) in text.split("${").enumerate() {
        if i == 0 {
            out.push_str(piece);
            continue;
        }
        let (name, rest) = piece.split_once('}').expect("a placeholder ends");
        match name {
            // Declared by this file, or by the fragment this text is cut from.
            "COMMON" | "VARYINGS" | "FINISH" => {}
            "PARAM" => out.push_str(&template("const PARAM=`")),
            sum => out.push_str(&sum.split('+').map(number).sum::<usize>().to_string()),
        }
        out.push_str(rest);
    }
    out
}

fn shared() -> String {
    format!(
        "layout(set=3,binding=3) uniform FxShared{{vec4 fxClockPairs[{MAX_FX_CLOCKS}];int fxWidth;int fxUp;int fxSlots;int fxZero;}};
#define fxUpZ (fxUp!=0)
"
    )
}

fn varyings(direction: &str) -> String {
    let lines = VARYINGS.iter().enumerate();
    lines.map(|(i, (flat, name))| format!("layout(location={i}) {flat}{direction} {name};\n")).collect()
}

/// The vertex stage of a part. Vertex location 0 is (instance, a, b) and 1 the piece's slot, one per drawn piece.
pub fn fx_vertex(defines: FxDefines) -> Result<Module, String> {
    let web = template("export const FX_VERTEX=`");
    let (declared, code) = web.split_once("flat varying float fx_slot;\n").expect("fx.js declares its varyings first");
    debug_assert!(declared.lines().all(|line| line.starts_with("uniform") || line.starts_with("attribute") || line.contains("varying")));
    let code = code.replace("fxClocks[int(r4.x+0.5)]", "fxClockPairs[int(r4.x+0.5)].xy").replace("modelViewMatrix", "unone_view").replace(
        "#include <project_vertex>",
        "vec4 clip=unone_projection*unone_view*vec4(transformed,1.0);\n gl_Position=vec4(clip.xy,(clip.z+clip.w)*0.5,clip.w);",
    );
    let source = format!(
        "#version 450 core
{}{FRAME}{}{}{TABLES}layout(location=0) in vec3 position;
layout(location=1) in float fxSlot;
{}{code}",
        defines.glsl(),
        draw_block(None),
        shared(),
        varyings("out"),
    );
    translate("fx", ShaderStage::Vertex, &source)
}

/// The fragment stage of a part: its scene shader material, or without one the texture, or a soft glow of the shape.
pub fn fx_fragment(id: &str, material: Option<&ShaderMaterialDefinition>, cutout: bool) -> Result<Module, String> {
    let shade = match material {
        None => {
            let web = template("const DEFAULT_FRAGMENT=`");
            let from = web.find("float fxSoft(){").expect("fx.js has its soft glow");
            let soft = &web[from..web.find("void main(){").expect("fx.js has its main")];
            format!("{soft}vec4 unoneShade(vec2 uv,vec4 color){{color.a*=fxSoft();return color;}}")
        }
        Some(m) if m.vertex.is_some() || !m.attributes.is_empty() || !m.varyings.is_empty() || !m.samplers.is_empty() => {
            return Err(format!("FX_SHADER_UNSUPPORTED: {id} must be fragment-only"));
        }
        Some(m) => {
            format!("{}float fxParam(int i){{return fxParamOf(int(fx_slot+0.5),i);}}\n{}", template("const PARAM=`"), material_fragment(m))
        }
    };
    let source = format!(
        "#version 450 core
{FRAME}{}{PICTURE}{}{TABLES}{}layout(location=0) out vec4 unone_out;
{shade}
void main(){{{FRAGMENT_START}
 unone_out=unoneShade(unone_uv,unone_picture(unone_uv)*unone_color);{}
}}",
        draw_block(material),
        shared(),
        varyings("in"),
        drops(cutout),
    );
    translate(id, ShaderStage::Fragment, &source)
}
