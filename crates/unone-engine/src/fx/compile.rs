//! Checks effect kinds and compiles them into one table of float4 texels that the CPU evaluator (eval.rs) and the
//! Web player's vertex stage both read, so the two draw from the same numbers. The layout is in fx.rs.
use super::def::*;
use super::layout::*;
use std::collections::BTreeMap;

mod part;
use part::{Around, compile_part};

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Life {
    Seconds(f64),
    /// The float offset of a number parameter.
    Param(usize),
    Held,
}

#[derive(Debug, Clone)]
pub(crate) struct Param {
    pub offset: usize,
    pub width: usize,
}

#[derive(Debug, Clone)]
pub(crate) struct CompiledPart {
    pub name: String,
    /// Texel address of the part's block.
    pub address: usize,
    pub shape: u32,
    pub trail: bool,
    pub world: bool,
    /// The part number its random values are drawn with: its own, or its leader's for a layer.
    pub random_part: u32,
    /// For a branch, the place of its parent among the kind's parts.
    pub parent: Option<usize>,
}

#[derive(Debug, Clone)]
pub(crate) struct CompiledKind {
    pub name: String,
    pub clock: usize,
    pub life: Life,
    pub fade_in: f64,
    pub fade_out: f64,
    pub max_alive: u32,
    pub then: Option<usize>,
    pub params: BTreeMap<String, Param>,
    pub defaults: Vec<f64>,
    pub parts: Vec<CompiledPart>,
    /// Whether a piece of it keeps a record of where it went once moved: a piece-space trail ribbon.
    pub records: bool,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct FxProgram {
    pub kinds: Vec<CompiledKind>,
    pub by_name: BTreeMap<String, usize>,
    /// Clock names by index; 0 is `"engine"`.
    pub clocks: Vec<String>,
    pub texels: Vec<[f32; 4]>,
}

/// A letter first, so that hosts reading the kinds as JSON keep their order (JavaScript puts integer keys first).
fn identifier(name: &str) -> bool {
    name.len() <= 64
        && name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn finite(value: f64, what: &str) -> Result<f64, String> {
    if value.is_finite() && value.abs() <= f32::MAX as f64 { Ok(value) } else { Err(format!("{what} must be a finite number")) }
}

/// The fields a layer may give: its look. Everything else is its leader's.
const LOOK: &str = "alpha, color, uv_scroll, frame, size, width, height, texture and material";

/// The part a layer draws: its leader with the layer's look.
fn layered(layer: &FxPart, leader: &FxPart) -> Result<FxPart, String> {
    let line = [
        ("offset", layer.offset.is_some()),
        ("path", layer.path.is_some()),
        ("align", layer.align.is_some()),
        ("branch", layer.branch.is_some()),
        ("count", layer.count != 1),
        ("space", layer.space != FxSpace::Piece),
        ("spin", layer.spin.is_some()),
        ("tilt", layer.tilt.is_some()),
        ("roll", layer.roll.is_some()),
        ("radius", layer.radius.is_some()),
        ("start", layer.start.is_some()),
        ("sweep", layer.sweep.is_some()),
        ("ripple", layer.ripple.is_some()),
        ("length", layer.length.is_some()),
        ("bend", layer.bend.is_some()),
        ("lift", layer.lift.is_some()),
        ("reveal", layer.reveal.is_some()),
    ];
    if let Some((field, _)) = line.iter().find(|(_, given)| *given) {
        return Err(format!("a layer draws its leader's shape, path and place; \"{field}\" is the leader's. A layer gives only {LOOK}"));
    }
    let mut part = leader.clone();
    for (mine, theirs) in [
        (&layer.alpha, &mut part.alpha),
        (&layer.color, &mut part.color),
        (&layer.uv_scroll, &mut part.uv_scroll),
        (&layer.frame, &mut part.frame),
    ] {
        if mine.is_some() {
            *theirs = mine.clone();
        }
    }
    if layer.size.is_some() {
        (part.size, part.width, part.height) = (layer.size.clone(), None, None);
    }
    if layer.width.is_some() || layer.height.is_some() {
        part.size = None;
        if layer.width.is_some() {
            part.width = layer.width.clone();
        }
        if layer.height.is_some() {
            part.height = layer.height.clone();
        }
    }
    if layer.texture.is_some() {
        part.texture = layer.texture.clone();
    }
    if layer.material != FxMaterial::default() {
        part.material = layer.material.clone();
    }
    Ok(part)
}

/// The scene's kinds, checked and compiled. `shaders` are the scene's shader materials.
pub(crate) fn compile(
    kinds: &BTreeMap<String, FxKind>,
    shaders: &BTreeMap<String, crate::ShaderMaterialDefinition>,
) -> Result<FxProgram, String> {
    if kinds.len() > MAX_FX_KINDS {
        return Err(format!("scene.fx_kinds declares {}; at most {MAX_FX_KINDS}", kinds.len()));
    }
    let mut program = FxProgram { clocks: vec!["engine".into()], ..Default::default() };
    for (index, name) in kinds.keys().enumerate() {
        program.by_name.insert(name.clone(), index);
    }
    // The directory: how many parts, then each part's address, kind and place in its kind, in order.
    let parts: usize = kinds.values().map(|kind| kind.parts.len()).sum();
    program.texels.push([FX_LAYOUT as f32, parts as f32, kinds.len() as f32, 0.0]);
    program.texels.extend(std::iter::repeat_n([0.0; 4], parts));
    let mut entry = 1;
    for (name, kind) in kinds {
        let compiled = compile_kind(name, kind, &mut program, shaders).map_err(|message| format!("scene.fx_kinds '{name}': {message}"))?;
        for (index, part) in compiled.parts.iter().enumerate() {
            program.texels[entry] = [part.address as f32, program.kinds.len() as f32, index as f32, 0.0];
            entry += 1;
        }
        program.kinds.push(compiled);
    }
    Ok(program)
}

/// Checks one kind and writes its parts at the end of the program's texels.
fn compile_kind(
    name: &str,
    kind: &FxKind,
    program: &mut FxProgram,
    shaders: &BTreeMap<String, crate::ShaderMaterialDefinition>,
) -> Result<CompiledKind, String> {
    if !identifier(name) {
        return Err("kind names start with a letter, then letters, digits, '_' and '-', at most 64".into());
    }
    let clock = clock_of(kind, program)?;
    if kind.max_alive.get() > MAX_FX_ALIVE {
        return Err(format!("max_alive is at most {MAX_FX_ALIVE}"));
    }
    let fade_in = finite(kind.fade.fade_in, "fade.in")?;
    let fade_out = finite(kind.fade.out, "fade.out")?;
    if fade_in < 0.0 || fade_out < 0.0 {
        return Err("fade.in and fade.out are seconds of 0 or more".into());
    }
    let (params, defaults) = parameters(&kind.params)?;
    let life = life_of(&kind.life, &params)?;
    let then = then_of(kind, life, program)?;
    let parts = compile_parts(kind, &params, life, program, shaders)?;
    let records = parts.iter().any(|part| part.trail && !part.world);
    Ok(CompiledKind {
        name: name.to_string(),
        clock,
        life,
        fade_in,
        fade_out,
        max_alive: kind.max_alive.get(),
        then,
        params,
        defaults,
        parts,
        records,
    })
}

/// The place of the kind's clock, which joins the program's clocks the first time a kind names it.
fn clock_of(kind: &FxKind, program: &mut FxProgram) -> Result<usize, String> {
    if !identifier(&kind.clock) {
        return Err(format!(
            "clock \"{}\" must be \"engine\" or a name that starts with a letter, then letters, digits, '_' and '-'",
            kind.clock
        ));
    }
    Ok(match program.clocks.iter().position(|c| *c == kind.clock) {
        Some(index) => index,
        None if program.clocks.len() < MAX_FX_CLOCKS => {
            program.clocks.push(kind.clock.clone());
            program.clocks.len() - 1
        }
        None => return Err(format!("the scene's kinds name more than {MAX_FX_CLOCKS} clocks")),
    })
}

/// Where each parameter's numbers are, and their defaults.
fn parameters(declared: &BTreeMap<String, FxParam>) -> Result<(BTreeMap<String, Param>, Vec<f64>), String> {
    let mut params = BTreeMap::new();
    let mut defaults = Vec::new();
    for (param, value) in declared {
        if !identifier(param) {
            return Err(format!("parameter \"{param}\" must start with a letter, then letters, digits, '_' and '-'"));
        }
        params.insert(param.clone(), Param { offset: defaults.len(), width: value.floats() });
        match value {
            FxParam::Number(n) => defaults.push(finite(*n, &format!("params.{param}"))?),
            FxParam::Vector(v) => {
                for n in v {
                    defaults.push(finite(*n, &format!("params.{param}"))?);
                }
            }
        }
    }
    if defaults.len() > MAX_FX_PARAM_FLOATS {
        return Err(format!("params take {} floats; at most {MAX_FX_PARAM_FLOATS} (a vector counts 3)", defaults.len()));
    }
    Ok((params, defaults))
}

fn life_of(life: &FxLife, params: &BTreeMap<String, Param>) -> Result<Life, String> {
    Ok(match life {
        FxLife::Seconds(seconds) if seconds.is_finite() && *seconds > 0.0 => Life::Seconds(*seconds),
        FxLife::Seconds(seconds) => return Err(format!("life is seconds above 0, not {seconds}")),
        FxLife::Word(word) if word == "held" => Life::Held,
        FxLife::Word(word) if word.starts_with('$') => match params.get(&word[1..]) {
            Some(Param { offset, width: 1 }) => Life::Param(*offset),
            Some(_) => return Err(format!("life \"{word}\" must name a number parameter")),
            None => return Err(format!("life \"{word}\" is not a parameter of this kind; declare it in \"params\"")),
        },
        FxLife::Word(word) => return Err(format!("life is seconds, \"$param\" or \"held\", not \"{word}\"")),
    })
}

/// The kind that follows this one when its life ends.
fn then_of(kind: &FxKind, life: Life, program: &FxProgram) -> Result<Option<usize>, String> {
    let Some(then) = &kind.then else { return Ok(None) };
    if !matches!(life, Life::Seconds(_) | Life::Param(_)) {
        return Err("\"then\" follows a fixed life; a held piece ends only by finish or stop".into());
    }
    program.by_name.get(then).copied().map(Some).ok_or_else(|| format!("then \"{then}\" is not a declared kind"))
}

fn place(kind: &FxKind, name: &str) -> Option<usize> {
    kind.parts.keys().position(|part| part == name)
}

fn compile_parts(
    kind: &FxKind,
    params: &BTreeMap<String, Param>,
    life: Life,
    program: &mut FxProgram,
    shaders: &BTreeMap<String, crate::ShaderMaterialDefinition>,
) -> Result<Vec<CompiledPart>, String> {
    if kind.parts.is_empty() || kind.parts.len() > MAX_FX_PARTS {
        return Err(format!("a kind has 1 to {MAX_FX_PARTS} parts"));
    }
    let life = match life {
        Life::Seconds(seconds) => Some(seconds),
        _ => None,
    };
    let around = Around { params, life, shaders };
    let kind_index = program.kinds.len();
    let mut parts: Vec<CompiledPart> = Vec::new();
    let mut effective: Vec<FxPart> = Vec::new();
    for (index, (part_name, part)) in kind.parts.iter().enumerate() {
        if !identifier(part_name) {
            return Err(format!("part \"{part_name}\" must start with a letter, then letters, digits, '_' and '-'"));
        }
        let (drawn, random_place) = match &part.shape {
            FxShape::Layer { of } => {
                let at =
                    place(kind, of).ok_or_else(|| format!("parts.{part_name}: layer of \"{of}\", which is not a part of this kind"))?;
                let leader = &kind.parts[of];
                if matches!(leader.shape, FxShape::Layer { .. }) {
                    return Err(format!("parts.{part_name}: \"{of}\" is a layer itself; layer the part it draws"));
                }
                (layered(part, leader).map_err(|message| format!("parts.{part_name}: {message}"))?, at)
            }
            _ => (part.clone(), index),
        };
        let random_part = (kind_index * MAX_FX_PARTS + random_place) as u32;
        let compiled = compile_part(part_name, &drawn, random_part, &around, &mut program.texels)
            .map_err(|message| format!("parts.{part_name}: {message}"))?;
        parts.push(compiled);
        effective.push(drawn);
    }
    // Known once every part has its address.
    for index in 0..parts.len() {
        let Some(parent) = branch_parent(kind, &effective, index, &parts[index].name)? else { continue };
        let address = parts[index].address;
        program.texels[address + 3][1] = parts[parent].address as f32;
        program.texels[address + 3][2] = effective[parent].count as f32;
        parts[index].parent = Some(parent);
    }
    Ok(parts)
}

/// The jagged span ribbon of the kind that part `index` leaves from, if it is a branch.
fn branch_parent(kind: &FxKind, effective: &[FxPart], index: usize, name: &str) -> Result<Option<usize>, String> {
    let Some(branch) = &effective[index].branch else { return Ok(None) };
    let parent =
        place(kind, &branch.of).ok_or_else(|| format!("parts.{name}: branch of \"{}\", which is not a part of this kind", branch.of))?;
    let line = &effective[parent];
    let ok = matches!(&line.shape, FxShape::Ribbon { source: FxRibbonSource::Span, jag: Some(_), .. });
    if !ok || parent == index {
        return Err(format!(
            "parts.{name}: a branch leaves from a span ribbon with a \"jag\", whose kinks the CPU can place too; \"{}\" is not one",
            branch.of
        ));
    }
    if line.branch.is_some() || matches!(kind.parts[&branch.of].shape, FxShape::Layer { .. }) {
        return Err(format!("parts.{name}: \"{}\" is a branch or a layer; a branch leaves from a line of its own", branch.of));
    }
    if line.path.is_some() {
        return Err(format!("parts.{name}: \"{}\" has a path; a branch leaves from a line that stays where its piece is", branch.of));
    }
    if line.space != effective[index].space {
        return Err(format!("parts.{name}: a branch has its parent's space"));
    }
    Ok(Some(parent))
}
