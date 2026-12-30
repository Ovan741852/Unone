//! One part of a kind: what it may declare, its header, and where its channels and points go in the table.
use super::super::def::*;
use super::super::layout::*;
use super::{CompiledPart, Param, finite};
use std::collections::BTreeMap;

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

/// What the kind around a part gives it.
pub(super) struct Around<'a> {
    pub params: &'a BTreeMap<String, Param>,
    /// The kind's life in seconds, if it is a fixed one.
    pub life: Option<f64>,
    /// The scene's shader materials.
    pub shaders: &'a BTreeMap<String, crate::ShaderMaterialDefinition>,
}

/// Writes `part` at the end of `texels`.
pub(super) fn compile_part(
    name: &str,
    part: &FxPart,
    random_part: u32,
    kind: &Around<'_>,
    texels: &mut Vec<[f32; 4]>,
) -> Result<CompiledPart, String> {
    check_channels(part)?;
    check_material(&part.material, kind.shaders)?;
    let form = Form::of(part, random_part)?;
    let sheet = sheet_ok(part.shape.sheet())?;
    let address = texels.len();
    let mut emitter = Emitter::begin(texels, part, &form, sheet, kind);
    emitter.channels(part)?;
    emitter.point(part.offset.as_ref(), POINT_OFFSET, "offset")?;
    emitter.point(form.span_to, POINT_SPAN_TO, "shape.to")?;
    emitter.path(part.path.as_ref())?;
    Ok(CompiledPart {
        name: name.to_string(),
        address,
        shape: form.shape as u32,
        trail: form.shape == SHAPE_RIBBON && form.span_to.is_none(),
        world: part.space == FxSpace::World,
        random_part,
        parent: None,
    })
}

/// Only channels its shape reads, and none that contradict each other.
fn check_channels(part: &FxPart) -> Result<(), String> {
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
    Ok(())
}

fn check_material(material: &FxMaterial, shaders: &BTreeMap<String, crate::ShaderMaterialDefinition>) -> Result<(), String> {
    if let Some(shader) = &material.shader {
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
        for (uniform, value) in &material.uniforms {
            let declared =
                definition.uniforms.get(uniform).ok_or_else(|| format!("material.uniforms.{uniform} is not a uniform of \"{shader}\""))?;
            if std::mem::discriminant(declared) != std::mem::discriminant(value) || !value.valid() {
                return Err(format!("material.uniforms.{uniform} must be a finite value of the width \"{shader}\" declares"));
            }
        }
    } else if !material.uniforms.is_empty() {
        return Err("material.uniforms set a shader material's uniforms; name it in material.shader".into());
    }
    Ok(())
}

fn sheet_ok(sheet: Option<FxSheet>) -> Result<(f64, f64), String> {
    match sheet {
        None => Ok((0.0, 0.0)),
        Some(FxSheet { columns, rows }) if (1..=64).contains(&columns) && (1..=64).contains(&rows) => Ok((columns as f64, rows as f64)),
        Some(_) => Err("sheet columns and rows are 1 to 64".into()),
    }
}

/// A part's shape as its header says it.
struct Form<'a> {
    shape: f64,
    /// Its segments or stations.
    resolution: u32,
    plane: FxPlane,
    ripple_count: u32,
    /// Seconds between two draws of a ribbon's line.
    bend: f64,
    uv: FxUv,
    flags: u32,
    /// Header +3 to +5: random part, branch parent (patched by the kind), segment length; min segments, jag.
    line: [[f64; 4]; 3],
    /// Where a span ribbon ends.
    span_to: Option<&'a FxPoint>,
}

impl<'a> Form<'a> {
    fn of(part: &'a FxPart, random_part: u32) -> Result<Self, String> {
        let mut form = Self {
            shape: SHAPE_QUAD,
            resolution: 1,
            plane: FxPlane::Ground,
            ripple_count: 0,
            bend: 0.0,
            uv: FxUv::Stretch,
            flags: 0,
            line: [[random_part as f64, -1.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, NO_FLOOR]],
            span_to: None,
        };
        for (is_set, flag) in
            [(part.space == FxSpace::World, FLAG_WORLD), (part.align.is_some(), FLAG_ALIGN_PATH), (part.branch.is_some(), FLAG_BRANCH)]
        {
            form.flags |= if is_set { flag } else { 0 };
        }
        match &part.shape {
            FxShape::Layer { .. } => return Err("a layer is drawn as the part it names".into()),
            FxShape::Quad { plane, anchor, .. } => {
                form.plane = *plane;
                form.flags |= if *anchor == FxAnchor::Bottom { FLAG_ANCHOR_BOTTOM } else { 0 };
            }
            FxShape::Ring { segments, plane, sweep_from, ripple_count, uv, .. } => {
                (form.shape, form.resolution, form.plane, form.uv) = (SHAPE_RING, *segments, *plane, *uv);
                form.ripple_count = *ripple_count;
                form.flags |= if *sweep_from == FxSweepFrom::Middle { FLAG_SWEEP_MIDDLE } else { 0 };
            }
            FxShape::Disc { segments, plane, sweep_from, .. } => {
                (form.shape, form.resolution, form.plane) = (SHAPE_DISC, *segments, *plane);
                form.flags |= if *sweep_from == FxSweepFrom::Middle { FLAG_SWEEP_MIDDLE } else { 0 };
            }
            FxShape::Ribbon { .. } => form.ribbon(part)?,
        }
        form.check()?;
        Ok(form)
    }

    fn ribbon(&mut self, part: &'a FxPart) -> Result<(), String> {
        let FxShape::Ribbon { stations, source, to, bend_every, plane, jag, segment_length, min_segments, uv, .. } = &part.shape else {
            return Ok(());
        };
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
            self.line[0][3] = *length;
        }
        if *min_segments < 1 || *min_segments + 1 > *stations {
            return Err(format!("min_segments is 1 to stations - 1 ({})", stations.saturating_sub(1)));
        }
        self.line[1][0] = *min_segments as f64;
        if let Some(jag) = jag {
            self.jag(jag)?;
        } else if part.lift.is_some() {
            return Err("lift raises a jag's kinks; give the shape a \"jag\"".into());
        }
        if spanned {
            self.flags |= FLAG_SPAN;
            if to.is_none() {
                return Err("a span ribbon runs from the part's point to the shape's \"to\": give it a point such as \"$target\"".into());
            }
        } else if to.is_some() {
            return Err("\"to\" ends a span ribbon; a trail ribbon follows its own point".into());
        }
        if !(2..=MAX_FX_STATIONS).contains(stations) {
            return Err(format!("stations is 2 to {MAX_FX_STATIONS}"));
        }
        // 0 draws the line once: one draw lasts longer than any piece.
        let every = if *bend_every == 0.0 { DRAWN_ONCE } else { *bend_every };
        (self.shape, self.resolution, self.plane, self.uv) = (SHAPE_RIBBON, *stations, *plane, *uv);
        self.bend = every;
        self.span_to = to.as_ref();
        Ok(())
    }

    fn jag(&mut self, jag: &FxJag) -> Result<(), String> {
        self.flags |= FLAG_JAG;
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
        self.line[1][1..4].copy_from_slice(&[swing[0], swing[1], jag.slide]);
        self.line[2] = [lift[0], lift[1], swell, floor];
        Ok(())
    }

    fn check(&self) -> Result<(), String> {
        if matches!(self.shape, SHAPE_RING | SHAPE_DISC) && !(3..=MAX_FX_SEGMENTS).contains(&self.resolution) {
            return Err(format!("segments is 3 to {MAX_FX_SEGMENTS}"));
        }
        if self.ripple_count > 64 {
            return Err("ripple_count is at most 64".into());
        }
        if matches!(self.uv, FxUv::Tile(units) if !(units > 0.0 && units.is_finite())) {
            return Err("uv tile is world units above 0".into());
        }
        Ok(())
    }

    /// The part's first texels.
    fn header(&self, part: &FxPart, (sheet_columns, sheet_rows): (f64, f64)) -> [[f64; 4]; 6] {
        let plane = match self.plane {
            FxPlane::Ground => PLANE_GROUND,
            FxPlane::Upright => PLANE_UPRIGHT,
            FxPlane::Camera => PLANE_CAMERA,
        };
        let tile = match self.uv {
            FxUv::Stretch => 0.0,
            FxUv::Tile(units) => units,
        };
        let (path, ease) = match &part.path {
            None | Some(FxPath::Still) => (PATH_STILL, FxEase::Linear),
            Some(FxPath::Line { ease, .. }) => (PATH_LINE, *ease),
            Some(FxPath::Throw { .. }) => (PATH_THROW, FxEase::Linear),
            Some(FxPath::Bezier { ease, .. }) => (PATH_BEZIER, *ease),
            Some(FxPath::Circle { .. }) => (PATH_CIRCLE, FxEase::Linear),
            Some(FxPath::Fall { .. }) => (PATH_FALL, FxEase::Linear),
        };
        let [random, segments, lift] = self.line;
        [
            [self.shape, part.count as f64, self.resolution as f64, self.flags as f64],
            [plane, self.ripple_count as f64, self.bend, tile],
            [path, ease.index() as f64, sheet_columns, sheet_rows],
            random,
            segments,
            lift,
        ]
    }
}

struct Emitter<'a> {
    texels: &'a mut Vec<[f32; 4]>,
    params: &'a BTreeMap<String, Param>,
    life: Option<f64>,
    ribbon: bool,
    /// A ribbon or a ring: it has stations for per-station jitter.
    stations: bool,
    /// Where the part's point headers and its channel addresses start.
    points_at: usize,
    slots_at: usize,
}

impl<'a> Emitter<'a> {
    /// Writes the part's header, with every point and channel still at its default.
    fn begin(texels: &'a mut Vec<[f32; 4]>, part: &FxPart, form: &Form, sheet: (f64, f64), kind: &'a Around<'_>) -> Self {
        for texel in form.header(part, sheet) {
            texels.push(texel.map(|v| v as f32));
        }
        let points_at = texels.len();
        texels.extend(std::iter::repeat_n([POINT_ZERO as f32, 0.0, 0.0, 0.0], POINTS));
        let slots_at = texels.len();
        texels.extend(SLOT_DEFAULTS.iter().map(|default| [-1.0, *default as f32, 0.0, 0.0]));
        let (ribbon, stations) = (form.shape == SHAPE_RIBBON, matches!(form.shape, SHAPE_RIBBON | SHAPE_RING));
        Self { texels, params: kind.params, life: kind.life, ribbon, stations, points_at, slots_at }
    }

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

    /// Compiles one component of a channel and gives `slot` its address.
    fn fill(&mut self, channel: &FxChannel, slot: usize, component: usize, width: usize, label: &str) -> Result<(), String> {
        let address = self.channel(channel, slot, component, width).map_err(|e| format!("{label}: {e}"))?;
        self.texels[self.slots_at + slot][0] = address as f32;
        Ok(())
    }

    fn scalar(&mut self, channel: Option<&FxChannel>, slot: usize, label: &str) -> Result<(), String> {
        let Some(channel) = channel else { return Ok(()) };
        if channel.width().map_err(|e| format!("{label}: {e}"))? != 1 {
            return Err(format!("{label} is one number over age, not a vector"));
        }
        self.fill(channel, slot, 0, 1, label)
    }

    fn vector(&mut self, channel: Option<&FxChannel>, slot: usize, width: usize, label: &str) -> Result<(), String> {
        let Some(channel) = channel else { return Ok(()) };
        let given = channel.width().map_err(|e| format!("{label}: {e}"))?;
        if given != width && given != 1 {
            return Err(format!("{label} takes {width} numbers, not {given}"));
        }
        for component in 0..width {
            self.fill(channel, slot + component, component, width, label)?;
        }
        Ok(())
    }

    fn channels(&mut self, part: &FxPart) -> Result<(), String> {
        self.scalar(part.alpha.as_ref(), S_ALPHA, "alpha")?;
        self.scalar(part.frame.as_ref(), S_FRAME, "frame")?;
        if part.size.is_some() {
            // One value for both sides, random ones included.
            self.scalar(part.size.as_ref(), S_WIDTH, "size")?;
            self.texels[self.slots_at + S_HEIGHT][0] = self.texels[self.slots_at + S_WIDTH][0];
        } else {
            self.scalar(part.width.as_ref(), S_WIDTH, "width")?;
            self.scalar(part.height.as_ref(), S_HEIGHT, "height")?;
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
            self.scalar(channel.as_ref(), slot, label)?;
        }
        self.scalar(part.branch.as_ref().map(|branch| &branch.at), S_AT, "branch.at")?;
        self.vector(part.color.as_ref(), S_COLOR, 3, "color")?;
        self.vector(part.uv_scroll.as_ref(), S_UV, 2, "uv_scroll")
    }

    fn point(&mut self, point: Option<&FxPoint>, index: usize, label: &str) -> Result<(), String> {
        let Some(point) = point else { return Ok(()) };
        let slot = P_FIRST + index * 3;
        let mut header = [POINT_ZERO, 0.0, 0.0, 0.0];
        let channels = match &point.spec {
            FxPointSpec::Param(name) => {
                let param = self
                    .params
                    .get(name)
                    .ok_or_else(|| format!("{label}: \"${name}\" is not a parameter of this kind; declare it in \"params\""))?;
                if param.width != 3 {
                    return Err(format!("{label}: \"${name}\" is a number; a point parameter is a vector [x, y, z]"));
                }
                header = [POINT_PARAM, param.offset as f64, 0.0, 0.0];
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
        self.texels[self.points_at + index] = header.map(|v| v as f32);
        for (component, channel) in channels.into_iter().enumerate() {
            let Some(channel) = channel else { continue };
            if channel.width().map_err(|e| format!("{label}: {e}"))? != 1 {
                return Err(format!("{label}: each of its fields is one number"));
            }
            self.fill(channel, slot + component, 0, 1, label)?;
        }
        Ok(())
    }

    /// The points and numbers of the part's path.
    fn path(&mut self, path: Option<&FxPath>) -> Result<(), String> {
        match path {
            None | Some(FxPath::Still) => {}
            Some(FxPath::Line { to, arrive, .. }) => {
                self.point(Some(to), POINT_TO, "path.to")?;
                self.scalar(Some(arrive), S_ARRIVE, "path.arrive")?;
            }
            Some(FxPath::Throw { to, arrive, height }) => {
                self.point(Some(to), POINT_TO, "path.to")?;
                self.scalar(Some(arrive), S_ARRIVE, "path.arrive")?;
                self.scalar(Some(height), S_PATH_HEIGHT, "path.height")?;
            }
            Some(FxPath::Bezier { c1, c2, to, arrive, .. }) => {
                self.point(Some(c1), POINT_C1, "path.c1")?;
                self.point(Some(c2), POINT_C2, "path.c2")?;
                self.point(Some(to), POINT_TO, "path.to")?;
                self.scalar(Some(arrive), S_ARRIVE, "path.arrive")?;
            }
            Some(FxPath::Circle { radius, angle, center }) => {
                self.scalar(Some(radius), S_PATH_RADIUS, "path.radius")?;
                self.scalar(Some(angle), S_PATH_ANGLE, "path.angle")?;
                self.point(center.as_ref(), POINT_CENTER, "path.center")?;
                if center.is_none() {
                    // The centre defaults to the part's start: mark it so, rather than the piece's point.
                    self.texels[self.points_at + POINT_CENTER][0] = POINT_START as f32;
                }
            }
            Some(FxPath::Fall { velocity, gravity, drag }) => {
                self.point(Some(velocity), POINT_VELOCITY, "path.velocity")?;
                self.scalar(gravity.as_ref(), S_GRAVITY, "path.gravity")?;
                self.scalar(drag.as_ref(), S_DRAG, "path.drag")?;
            }
        }
        Ok(())
    }
}
