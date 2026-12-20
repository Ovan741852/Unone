//! Checks effect kinds and compiles them into one table of float4 texels that the CPU evaluator (eval.rs) and the
//! Web player's vertex stage both read, so the two draw from the same numbers. The layout is in fx.rs.
use super::def::*;
use super::layout::*;
use std::collections::BTreeMap;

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

/// Which channels each shape reads; the rest are refused.
fn reads(shape: &FxShape, channel: &str) -> bool {
    match channel {
        "alpha" | "color" | "uv_scroll" | "frame" => true,
        "size" | "height" | "spin" | "tilt" | "roll" => matches!(shape, FxShape::Quad { .. }),
        "width" => matches!(shape, FxShape::Quad { .. } | FxShape::Ring { .. } | FxShape::Ribbon { .. }),
        "radius" | "start" | "sweep" => matches!(shape, FxShape::Ring { .. } | FxShape::Disc { .. }),
        "ripple" => matches!(shape, FxShape::Ring { .. }),
        "length" => matches!(shape, FxShape::Ribbon { source: FxRibbonSource::Trail, .. }),
        "bend" | "reveal" | "lift" => matches!(shape, FxShape::Ribbon { source: FxRibbonSource::Span, .. }),
        _ => false,
    }
}

const READERS: &[(&str, &str)] = &[
    ("size", "quad"),
    ("height", "quad"),
    ("spin", "quad"),
    ("tilt", "quad"),
    ("roll", "quad"),
    ("width", "quad, ring and ribbon"),
    ("radius", "ring and disc"),
    ("start", "ring and disc"),
    ("sweep", "ring and disc"),
    ("ripple", "ring"),
    ("length", "trail ribbons (source \"trail\")"),
    ("bend", "span ribbons (source \"span\")"),
    ("lift", "span ribbons with a \"jag\""),
    ("reveal", "span ribbons (source \"span\")"),
];

/// The `bend_every` written for 0: no piece lives long enough to see a second draw.
const DRAWN_ONCE: f64 = 1.0e9;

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

struct Emitter<'a> {
    texels: &'a mut Vec<[f32; 4]>,
    params: &'a BTreeMap<String, Param>,
    life: Option<f64>,
    ribbon: bool,
    /// A ribbon or a ring: it has stations for per-station jitter.
    stations: bool,
}

impl Emitter<'_> {
    fn push(&mut self, texel: [f64; 4]) -> usize {
        self.texels.push(texel.map(|v| v as f32));
        self.texels.len() - 1
    }
    /// One value texel for one component of a value.
    fn value(&mut self, value: &FxValue, component: usize, width: usize, salt: f64) -> Result<[f64; 4], String> {
        Ok(match value {
            FxValue::Number(n) => [VALUE_CONST, finite(*n, "a value")?, 0.0, 0.0],
            FxValue::Vector(items) => [VALUE_CONST, finite(items[component], "a vector component")?, 0.0, 0.0],
            FxValue::Random(min, max) => [VALUE_RANDOM, finite(*min, "random's min")?, finite(*max, "random's max")?, salt],
            FxValue::Spread(first, end) => [VALUE_SPREAD, finite(*first, "spread's first")?, finite(*end, "spread's end")?, 0.0],
            FxValue::Param(name) => {
                let param = self.params.get(name).ok_or_else(|| {
                    format!("\"${name}\" is not a parameter of this kind; declare it in the kind's \"params\" with its default")
                })?;
                if param.width != width && param.width != 1 {
                    return Err(format!("\"${name}\" has {} numbers but this channel takes {width}", param.width));
                }
                let offset = if param.width == 1 { param.offset } else { param.offset + component };
                [VALUE_PARAM, offset as f64, 0.0, 0.0]
            }
        })
    }
    /// The block of one scalar component of a channel; its address.
    fn channel(&mut self, channel: &FxChannel, slot: usize, component: usize, width: usize) -> Result<usize, String> {
        if channel.over_length.is_some() && !self.ribbon {
            return Err("\"over_length\" multiplies along a ribbon; this shape is not one".into());
        }
        if channel.jitter.is_some_and(|jitter| jitter.per_station) {
            if !self.stations {
                return Err("jitter.per_station draws a value at each station of a ribbon or ring; this shape has none".into());
            }
            if !(slot < S_LENGTH || slot == S_BEND || slot == S_LIFT) {
                return Err("jitter.per_station is for channels read along the shape (width, alpha, color, bend, lift...)".into());
            }
        }
        let salt = |key: usize| (slot * 64 + key * 4 + component + 1) as f64;
        let (form, count) = match &channel.base {
            FxBase::Value(_) => (FORM_VALUE, 0),
            FxBase::Keys(keys) => (FORM_KEYS, keys.len()),
            FxBase::Speed(_) => (FORM_SPEED, 0),
        };
        if let (FxBase::Keys(keys), Some(life)) = (&channel.base, self.life)
            && let Some(key) = keys.iter().find(|key| key.age > life + 1e-9)
        {
            return Err(format!(
                "a key at {} s is after the kind's life of {life} s: key ages are seconds from birth, not shares of life",
                key.age
            ));
        }
        let mods = channel.wave.map_or(0, |_| MOD_WAVE)
            | channel.jitter.map_or(0, |_| MOD_JITTER)
            | channel.over_length.as_ref().map_or(0, |_| MOD_OVER_LENGTH)
            | channel.jitter.filter(|jitter| jitter.per_station).map_or(0, |_| MOD_PER_STATION);
        let address = self.push([form, count as f64, channel.looped.unwrap_or(0.0), mods as f64]);
        if let Some(wave) = channel.wave {
            self.push([wave.amount, wave.period, wave.phase, 0.0]);
        }
        if let Some(jitter) = channel.jitter {
            self.push([jitter.amount, jitter.every, (4096 + slot * 4 + component) as f64, 0.0]);
        }
        if let Some(points) = &channel.over_length {
            self.push([points.len() as f64, 0.0, 0.0, 0.0]);
            for (u, multiplier) in points {
                self.push([*u, *multiplier, 0.0, 0.0]);
            }
        }
        match &channel.base {
            FxBase::Value(value) | FxBase::Speed(value) => {
                let texel = self.value(value, component, width, salt(0))?;
                self.push(texel);
            }
            FxBase::Keys(keys) => {
                for (index, key) in keys.iter().enumerate() {
                    self.push([key.age, key.ease.index() as f64, 0.0, 0.0]);
                    let texel = self.value(&key.value, component, width, salt(index + 1))?;
                    self.push(texel);
                }
            }
        }
        Ok(address)
    }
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

fn compile_kind(
    name: &str,
    kind: &FxKind,
    program: &mut FxProgram,
    shaders: &BTreeMap<String, crate::ShaderMaterialDefinition>,
) -> Result<CompiledKind, String> {
    if !identifier(name) {
        return Err("kind names start with a letter, then letters, digits, '_' and '-', at most 64".into());
    }
    if !identifier(&kind.clock) {
        return Err(format!(
            "clock \"{}\" must be \"engine\" or a name that starts with a letter, then letters, digits, '_' and '-'",
            kind.clock
        ));
    }
    let clock = match program.clocks.iter().position(|c| *c == kind.clock) {
        Some(index) => index,
        None if program.clocks.len() < MAX_FX_CLOCKS => {
            program.clocks.push(kind.clock.clone());
            program.clocks.len() - 1
        }
        None => return Err(format!("the scene's kinds name more than {MAX_FX_CLOCKS} clocks")),
    };
    if kind.max_alive.get() > MAX_FX_ALIVE {
        return Err(format!("max_alive is at most {MAX_FX_ALIVE}"));
    }
    let fade_in = finite(kind.fade.fade_in, "fade.in")?;
    let fade_out = finite(kind.fade.out, "fade.out")?;
    if fade_in < 0.0 || fade_out < 0.0 {
        return Err("fade.in and fade.out are seconds of 0 or more".into());
    }
    let mut params = BTreeMap::new();
    let mut defaults = Vec::new();
    for (param, value) in &kind.params {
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
    let life = match &kind.life {
        FxLife::Seconds(seconds) if seconds.is_finite() && *seconds > 0.0 => Life::Seconds(*seconds),
        FxLife::Seconds(seconds) => return Err(format!("life is seconds above 0, not {seconds}")),
        FxLife::Word(word) if word == "held" => Life::Held,
        FxLife::Word(word) if word.starts_with('$') => match params.get(&word[1..]) {
            Some(Param { offset, width: 1 }) => Life::Param(*offset),
            Some(_) => return Err(format!("life \"{word}\" must name a number parameter")),
            None => return Err(format!("life \"{word}\" is not a parameter of this kind; declare it in \"params\"")),
        },
        FxLife::Word(word) => return Err(format!("life is seconds, \"$param\" or \"held\", not \"{word}\"")),
    };
    let then = match &kind.then {
        None => None,
        Some(then) => {
            if !matches!(life, Life::Seconds(_) | Life::Param(_)) {
                return Err("\"then\" follows a fixed life; a held piece ends only by finish or stop".into());
            }
            Some(*program.by_name.get(then).ok_or_else(|| format!("then \"{then}\" is not a declared kind"))?)
        }
    };
    if kind.parts.is_empty() || kind.parts.len() > MAX_FX_PARTS {
        return Err(format!("a kind has 1 to {MAX_FX_PARTS} parts"));
    }
    let key_life = match life {
        Life::Seconds(seconds) => Some(seconds),
        _ => None,
    };
    let kind_index = program.kinds.len();
    let place = |name: &str| kind.parts.keys().position(|part| part == name);
    let mut parts: Vec<CompiledPart> = Vec::new();
    let mut effective: Vec<FxPart> = Vec::new();
    for (index, (part_name, part)) in kind.parts.iter().enumerate() {
        if !identifier(part_name) {
            return Err(format!("part \"{part_name}\" must start with a letter, then letters, digits, '_' and '-'"));
        }
        let (drawn, random_place) = match &part.shape {
            FxShape::Layer { of } => {
                let at = place(of).ok_or_else(|| format!("parts.{part_name}: layer of \"{of}\", which is not a part of this kind"))?;
                let leader = &kind.parts[of];
                if matches!(leader.shape, FxShape::Layer { .. }) {
                    return Err(format!("parts.{part_name}: \"{of}\" is a layer itself; layer the part it draws"));
                }
                (layered(part, leader).map_err(|message| format!("parts.{part_name}: {message}"))?, at)
            }
            _ => (part.clone(), index),
        };
        let random_part = (kind_index * MAX_FX_PARTS + random_place) as u32;
        let compiled = compile_part(part_name, &drawn, &params, key_life, &mut program.texels, shaders, random_part)
            .map_err(|message| format!("parts.{part_name}: {message}"))?;
        parts.push(compiled);
        effective.push(drawn);
    }
    // A branch leaves from a jagged span ribbon of the kind, known once every part has its address.
    for index in 0..parts.len() {
        let Some(branch) = &effective[index].branch else { continue };
        let name = parts[index].name.clone();
        let parent =
            place(&branch.of).ok_or_else(|| format!("parts.{name}: branch of \"{}\", which is not a part of this kind", branch.of))?;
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
        let address = parts[index].address;
        program.texels[address + 3][1] = parts[parent].address as f32;
        program.texels[address + 3][2] = line.count as f32;
        parts[index].parent = Some(parent);
    }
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

fn sheet_ok(sheet: Option<FxSheet>) -> Result<(f64, f64), String> {
    match sheet {
        None => Ok((0.0, 0.0)),
        Some(FxSheet { columns, rows }) if (1..=64).contains(&columns) && (1..=64).contains(&rows) => Ok((columns as f64, rows as f64)),
        Some(_) => Err("sheet columns and rows are 1 to 64".into()),
    }
}

fn compile_part(
    name: &str,
    part: &FxPart,
    params: &BTreeMap<String, Param>,
    life: Option<f64>,
    texels: &mut Vec<[f32; 4]>,
    shaders: &BTreeMap<String, crate::ShaderMaterialDefinition>,
    random_part: u32,
) -> Result<CompiledPart, String> {
    if part.count == 0 || part.count > MAX_FX_COUNT {
        return Err(format!("count is 1 to {MAX_FX_COUNT}"));
    }
    if part.branch.is_some() && (part.offset.is_some() || part.path.is_some()) {
        return Err("a branch starts at its parent's station; it takes no \"offset\" or \"path\"".into());
    }
    let channels: [(&str, &Option<FxChannel>); 18] = [
        ("alpha", &part.alpha),
        ("color", &part.color),
        ("uv_scroll", &part.uv_scroll),
        ("frame", &part.frame),
        ("size", &part.size),
        ("width", &part.width),
        ("height", &part.height),
        ("spin", &part.spin),
        ("tilt", &part.tilt),
        ("roll", &part.roll),
        ("radius", &part.radius),
        ("start", &part.start),
        ("sweep", &part.sweep),
        ("ripple", &part.ripple),
        ("length", &part.length),
        ("bend", &part.bend),
        ("lift", &part.lift),
        ("reveal", &part.reveal),
    ];
    for (channel, value) in channels {
        if value.is_some() && !reads(&part.shape, channel) {
            let readers = READERS.iter().find(|(name, _)| *name == channel).map_or("", |(_, readers)| readers);
            return Err(format!("a {} does not read \"{channel}\"; {channel} is read by {readers}", part.shape.name()));
        }
    }
    if part.frame.is_some() && part.shape.sheet().is_none() {
        return Err("\"frame\" picks a cell of the shape's \"sheet\": give the shape {\"sheet\": {\"columns\", \"rows\"}}".into());
    }
    if part.size.is_some() && (part.width.is_some() || part.height.is_some()) {
        return Err("give \"size\" or \"width\" and \"height\", not both".into());
    }
    if let Some(shader) = &part.material.shader {
        let definition = shaders.get(shader).ok_or_else(|| format!("material.shader \"{shader}\" is not in scene.shader_materials"))?;
        if definition.vertex.is_some() || !definition.attributes.is_empty() || !definition.varyings.is_empty() {
            return Err(format!(
                "material.shader \"{shader}\" has its own vertex stage, attributes or varyings; an effect part places its own vertices, so use a fragment-only material (it reads fx_age, fx_end, fx_u, fx_seed, fx_index and fxParam(i))"
            ));
        }
        if !definition.samplers.is_empty() {
            return Err(format!(
                "material.shader \"{shader}\" declares samplers, which effect parts do not bind yet; use the part's texture"
            ));
        }
        for (uniform, value) in &part.material.uniforms {
            let declared =
                definition.uniforms.get(uniform).ok_or_else(|| format!("material.uniforms.{uniform} is not a uniform of \"{shader}\""))?;
            if std::mem::discriminant(declared) != std::mem::discriminant(value) || !value.valid() {
                return Err(format!("material.uniforms.{uniform} must be a finite value of the width \"{shader}\" declares"));
            }
        }
    } else if !part.material.uniforms.is_empty() {
        return Err("material.uniforms set a shader material's uniforms; name it in material.shader".into());
    }
    let mut flags = 0u32;
    if part.space == FxSpace::World {
        flags |= FLAG_WORLD;
    }
    if part.align.is_some() {
        flags |= FLAG_ALIGN_PATH;
    }
    // Header +3 to +5: random part, branch parent (patched by the kind), segment length; min segments, jag.
    let mut line = [[random_part as f64, -1.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, NO_FLOOR]];
    let (shape, resolution, plane, ripple_count, bend, uv, trail, span_to) = match &part.shape {
        FxShape::Layer { .. } => return Err("a layer is drawn as the part it names".into()),
        FxShape::Quad { plane, anchor, .. } => {
            if *anchor == FxAnchor::Bottom {
                flags |= FLAG_ANCHOR_BOTTOM;
            }
            (SHAPE_QUAD, 1, *plane, 0, 0.0, FxUv::Stretch, false, None)
        }
        FxShape::Ring { segments, plane, sweep_from, ripple_count, uv, .. } => {
            if *sweep_from == FxSweepFrom::Middle {
                flags |= FLAG_SWEEP_MIDDLE;
            }
            (SHAPE_RING, *segments, *plane, *ripple_count, 0.0, *uv, false, None)
        }
        FxShape::Disc { segments, plane, sweep_from, .. } => {
            if *sweep_from == FxSweepFrom::Middle {
                flags |= FLAG_SWEEP_MIDDLE;
            }
            (SHAPE_DISC, *segments, *plane, 0, 0.0, FxUv::Stretch, false, None)
        }
        FxShape::Ribbon { stations, source, to, bend_every, plane, jag, segment_length, min_segments, uv, .. } => {
            if !(*bend_every >= 0.0 && bend_every.is_finite()) {
                return Err("bend_every is seconds above 0, or 0 to draw the line once".into());
            }
            if !matches!(plane, FxPlane::Camera | FxPlane::Ground) {
                return Err("a ribbon's plane is \"camera\" (facing it) or \"ground\" (lying on it)".into());
            }
            let spanned = *source == FxRibbonSource::Span;
            if !spanned && (jag.is_some() || segment_length.is_some() || *min_segments != 1) {
                return Err("jag, segment_length and min_segments shape a span ribbon (source \"span\")".into());
            }
            if let Some(length) = segment_length {
                if !(*length > 0.0 && length.is_finite()) {
                    return Err("segment_length is world units above 0".into());
                }
                line[0][3] = *length;
            }
            if *min_segments < 1 || *min_segments + 1 > *stations {
                return Err(format!("min_segments is 1 to stations - 1 ({})", stations.saturating_sub(1)));
            }
            line[1][0] = *min_segments as f64;
            if let Some(jag) = jag {
                flags |= FLAG_JAG;
                let range = |pair: Option<[f64; 2]>, default: [f64; 2], what: &str| -> Result<[f64; 2], String> {
                    let [min, max] = pair.unwrap_or(default);
                    if !(min.is_finite() && max.is_finite() && min <= max) {
                        return Err(format!("jag.{what} is [min, max] with min at most max"));
                    }
                    Ok([min, max])
                };
                let swing = range(jag.swing, [0.4, 1.0], "swing")?;
                let lift = range(jag.lift, swing, "lift")?;
                if !(0.0..=1.0).contains(&jag.slide) {
                    return Err("jag.slide is a share of a segment, 0 to 1".into());
                }
                let swell = jag.swell.unwrap_or(1.0);
                if !(swell > 0.0 && swell.is_finite()) {
                    return Err("jag.swell is a power above 0".into());
                }
                let floor = match jag.floor {
                    Some(floor) => finite(floor, "jag.floor")?,
                    None => NO_FLOOR,
                };
                line[1][1..4].copy_from_slice(&[swing[0], swing[1], jag.slide]);
                line[2] = [lift[0], lift[1], swell, floor];
            } else if part.lift.is_some() {
                return Err("lift raises a jag's kinks; give the shape a \"jag\"".into());
            }
            let span = *source == FxRibbonSource::Span;
            if span {
                flags |= FLAG_SPAN;
                if to.is_none() {
                    return Err(
                        "a span ribbon runs from the part's point to the shape's \"to\": give it a point such as \"$target\"".into()
                    );
                }
            } else if to.is_some() {
                return Err("\"to\" ends a span ribbon; a trail ribbon follows its own point".into());
            }
            if !(2..=MAX_FX_STATIONS).contains(stations) {
                return Err(format!("stations is 2 to {MAX_FX_STATIONS}"));
            }
            // 0 draws the line once: one draw lasts longer than any piece.
            let every = if *bend_every == 0.0 { DRAWN_ONCE } else { *bend_every };
            (SHAPE_RIBBON, *stations, *plane, 0, every, *uv, !span, to.clone())
        }
    };
    if matches!(shape, SHAPE_RING | SHAPE_DISC) && !(3..=MAX_FX_SEGMENTS).contains(&resolution) {
        return Err(format!("segments is 3 to {MAX_FX_SEGMENTS}"));
    }
    if ripple_count > 64 {
        return Err("ripple_count is at most 64".into());
    }
    let tile = match uv {
        FxUv::Stretch => 0.0,
        FxUv::Tile(units) if units > 0.0 && units.is_finite() => units,
        FxUv::Tile(_) => return Err("uv tile is world units above 0".into()),
    };
    let (sheet_columns, sheet_rows) = sheet_ok(part.shape.sheet())?;
    let plane = match plane {
        FxPlane::Ground => PLANE_GROUND,
        FxPlane::Upright => PLANE_UPRIGHT,
        FxPlane::Camera => PLANE_CAMERA,
    };
    let (path, ease) = match &part.path {
        None | Some(FxPath::Still) => (PATH_STILL, FxEase::Linear),
        Some(FxPath::Line { ease, .. }) => (PATH_LINE, *ease),
        Some(FxPath::Throw { .. }) => (PATH_THROW, FxEase::Linear),
        Some(FxPath::Bezier { ease, .. }) => (PATH_BEZIER, *ease),
        Some(FxPath::Circle { .. }) => (PATH_CIRCLE, FxEase::Linear),
        Some(FxPath::Fall { .. }) => (PATH_FALL, FxEase::Linear),
    };
    let address = texels.len();
    let header = [
        [shape, part.count as f64, resolution as f64, flags as f64],
        [plane, ripple_count as f64, bend, tile],
        [path, ease.index() as f64, sheet_columns, sheet_rows],
    ];
    for texel in header.into_iter().chain(line) {
        texels.push(texel.map(|v| v as f32));
    }
    let points_at = texels.len();
    texels.extend(std::iter::repeat_n([POINT_ZERO as f32, 0.0, 0.0, 0.0], POINTS));
    let slots_at = texels.len();
    texels.extend(SLOT_DEFAULTS.iter().map(|default| [-1.0, *default as f32, 0.0, 0.0]));
    let mut emitter = Emitter { texels, params, life, ribbon: shape == SHAPE_RIBBON, stations: matches!(shape, SHAPE_RIBBON | SHAPE_RING) };
    // Scalar and vector channels.
    let scalar = |emitter: &mut Emitter, channel: &Option<FxChannel>, slot: usize, label: &str| -> Result<(), String> {
        let Some(channel) = channel else { return Ok(()) };
        if channel.width().map_err(|e| format!("{label}: {e}"))? != 1 {
            return Err(format!("{label} is one number over age, not a vector"));
        }
        let address = emitter.channel(channel, slot, 0, 1).map_err(|e| format!("{label}: {e}"))?;
        emitter.texels[slots_at + slot][0] = address as f32;
        Ok(())
    };
    scalar(&mut emitter, &part.alpha, S_ALPHA, "alpha")?;
    scalar(&mut emitter, &part.frame, S_FRAME, "frame")?;
    if part.size.is_some() {
        // One value for both sides, random ones included.
        scalar(&mut emitter, &part.size, S_WIDTH, "size")?;
        emitter.texels[slots_at + S_HEIGHT][0] = emitter.texels[slots_at + S_WIDTH][0];
    } else {
        scalar(&mut emitter, &part.width, S_WIDTH, "width")?;
        scalar(&mut emitter, &part.height, S_HEIGHT, "height")?;
    }
    for (channel, slot, label) in [
        (&part.spin, S_SPIN, "spin"),
        (&part.tilt, S_TILT, "tilt"),
        (&part.roll, S_ROLL, "roll"),
        (&part.radius, S_RADIUS, "radius"),
        (&part.start, S_START, "start"),
        (&part.sweep, S_SWEEP, "sweep"),
        (&part.ripple, S_RIPPLE, "ripple"),
        (&part.length, S_LENGTH, "length"),
        (&part.bend, S_BEND, "bend"),
        (&part.lift, S_LIFT, "lift"),
        (&part.reveal, S_REVEAL, "reveal"),
    ] {
        scalar(&mut emitter, channel, slot, label)?;
    }
    if let Some(branch) = &part.branch {
        scalar(&mut emitter, &Some(branch.at.clone()), S_AT, "branch.at")?;
    }
    for (channel, slot, width, label) in [(&part.color, S_COLOR, 3, "color"), (&part.uv_scroll, S_UV, 2, "uv_scroll")] {
        let Some(channel) = channel else { continue };
        let given = channel.width().map_err(|e| format!("{label}: {e}"))?;
        if given != width && given != 1 {
            return Err(format!("{label} takes {width} numbers, not {given}"));
        }
        for component in 0..width {
            let address = emitter.channel(channel, slot + component, component, width).map_err(|e| format!("{label}: {e}"))?;
            emitter.texels[slots_at + slot + component][0] = address as f32;
        }
    }
    // Points and the path's numbers.
    let point = |emitter: &mut Emitter, point: Option<&FxPoint>, index: usize, label: &str| -> Result<(), String> {
        let Some(point) = point else { return Ok(()) };
        let slot = P_FIRST + index * 3;
        let header = &mut [POINT_ZERO, 0.0, 0.0, 0.0];
        let channels = match &point.spec {
            FxPointSpec::Param(name) => {
                let param = params
                    .get(name)
                    .ok_or_else(|| format!("{label}: \"${name}\" is not a parameter of this kind; declare it in \"params\""))?;
                if param.width != 3 {
                    return Err(format!("{label}: \"${name}\" is a number; a point parameter is a vector [x, y, z]"));
                }
                *header = [POINT_PARAM, param.offset as f64, 0.0, 0.0];
                [None, None, None]
            }
            FxPointSpec::Cartesian { forward, left, up } => {
                header[0] = POINT_CARTESIAN;
                [forward.as_ref(), left.as_ref(), up.as_ref()]
            }
            FxPointSpec::Polar { angle, distance, up } => {
                header[0] = POINT_POLAR;
                [angle.as_ref(), distance.as_ref(), up.as_ref()]
            }
        };
        emitter.texels[points_at + index] = header.map(|v| v as f32);
        for (component, channel) in channels.into_iter().enumerate() {
            let Some(channel) = channel else { continue };
            if channel.width().map_err(|e| format!("{label}: {e}"))? != 1 {
                return Err(format!("{label}: each of its fields is one number"));
            }
            let address = emitter.channel(channel, slot + component, 0, 1).map_err(|e| format!("{label}: {e}"))?;
            emitter.texels[slots_at + slot + component][0] = address as f32;
        }
        Ok(())
    };
    point(&mut emitter, part.offset.as_ref(), POINT_OFFSET, "offset")?;
    point(&mut emitter, span_to.as_ref(), POINT_SPAN_TO, "shape.to")?;
    let path_number = |emitter: &mut Emitter, channel: Option<&FxChannel>, slot: usize, label: &str| -> Result<(), String> {
        scalar(emitter, &channel.cloned(), slot, label)
    };
    match &part.path {
        None | Some(FxPath::Still) => {}
        Some(FxPath::Line { to, arrive, .. }) => {
            point(&mut emitter, Some(to), POINT_TO, "path.to")?;
            path_number(&mut emitter, Some(arrive), S_ARRIVE, "path.arrive")?;
        }
        Some(FxPath::Throw { to, arrive, height }) => {
            point(&mut emitter, Some(to), POINT_TO, "path.to")?;
            path_number(&mut emitter, Some(arrive), S_ARRIVE, "path.arrive")?;
            path_number(&mut emitter, Some(height), S_PATH_HEIGHT, "path.height")?;
        }
        Some(FxPath::Bezier { c1, c2, to, arrive, .. }) => {
            point(&mut emitter, Some(c1), POINT_C1, "path.c1")?;
            point(&mut emitter, Some(c2), POINT_C2, "path.c2")?;
            point(&mut emitter, Some(to), POINT_TO, "path.to")?;
            path_number(&mut emitter, Some(arrive), S_ARRIVE, "path.arrive")?;
        }
        Some(FxPath::Circle { radius, angle, center }) => {
            path_number(&mut emitter, Some(radius), S_PATH_RADIUS, "path.radius")?;
            path_number(&mut emitter, Some(angle), S_PATH_ANGLE, "path.angle")?;
            point(&mut emitter, center.as_ref(), POINT_CENTER, "path.center")?;
            if center.is_none() {
                // The centre defaults to the part's start: mark it so, rather than the piece's point.
                emitter.texels[points_at + POINT_CENTER][0] = POINT_START as f32;
            }
        }
        Some(FxPath::Fall { velocity, gravity, drag }) => {
            point(&mut emitter, Some(velocity), POINT_VELOCITY, "path.velocity")?;
            path_number(&mut emitter, gravity.as_ref(), S_GRAVITY, "path.gravity")?;
            path_number(&mut emitter, drag.as_ref(), S_DRAG, "path.drag")?;
        }
    }
    if part.branch.is_some() {
        emitter.texels[address][3] = (flags | FLAG_BRANCH) as f32;
    }
    Ok(CompiledPart {
        name: name.to_string(),
        address,
        shape: shape as u32,
        trail,
        world: part.space == FxSpace::World,
        random_part,
        parent: None,
    })
}
