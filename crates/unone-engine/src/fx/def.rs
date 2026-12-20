//! Effect kinds as a scene declares them (`fx_kinds`). Channels and points are read from JSON by hand so that a
//! wrong one is reported with what the field accepts, not as "data did not match any variant".
use crate::{Geometry3DAddress, Geometry3DBlend, Geometry3DFilter, ShaderUniform};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::BTreeMap, num::NonZeroU32};

/// One effect: parts drawn together that share one id, one clock and one life.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct FxKind {
    /// `"engine"` (simulation time) or a clock of the game's own, such as `"battle"`, which `api.fx.clock` can pause,
    /// slow or set.
    pub clock: String,
    /// The most pieces of this kind alive at once. When full, an emit stops the oldest piece of the kind.
    pub max_alive: NonZeroU32,
    /// Seconds of age, `"$param"`, or `"held"` (until `api.fx.finish`).
    pub life: FxLife,
    /// Seconds of birth and death fade; every part is multiplied by it.
    pub fade: FxFade,
    /// Parameters `"$name"` reads: a number or a vector `[x, y, z]`, with its default. At most 32 floats.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<String, FxParam>,
    /// A kind emitted where this one is when its fixed life ends by itself (not after finish or stop).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub then: Option<String>,
    pub parts: BTreeMap<String, FxPart>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(untagged)]
pub enum FxLife {
    Seconds(f64),
    /// `"held"` or `"$param"`.
    Word(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct FxFade {
    #[serde(rename = "in")]
    pub fade_in: f64,
    pub out: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(untagged)]
pub enum FxParam {
    Number(f64),
    Vector([f64; 3]),
}

impl FxParam {
    pub fn floats(&self) -> usize {
        match self {
            Self::Number(_) => 1,
            Self::Vector(_) => 3,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct FxPart {
    pub shape: FxShape,
    /// Instances of this part, each with its own `random` values (at most 256).
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub count: u32,
    #[serde(default, skip_serializing_if = "is_default")]
    pub space: FxSpace,
    /// Where the part sits relative to the piece's point.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<FxPoint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<FxPath>,
    /// `"path"` turns the part with its point's direction of motion.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align: Option<FxAlign>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub texture: Option<String>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub material: FxMaterial,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alpha: Option<FxChannel>,
    /// Linear RGB, `[r, g, b]` or keys of them; above 1 glows under additive blending.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<FxChannel>,
    /// Texture scroll `[u, v]` in texture widths.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uv_scroll: Option<FxChannel>,
    /// Flipbook cell of the shape's `sheet`, counted from 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<FxChannel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<FxChannel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<FxChannel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<FxChannel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spin: Option<FxChannel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tilt: Option<FxChannel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roll: Option<FxChannel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<FxChannel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<FxChannel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sweep: Option<FxChannel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ripple: Option<FxChannel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length: Option<FxChannel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bend: Option<FxChannel>,
    /// How far a jag lifts its kinks along its lift axis (span ribbons with a `jag`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lift: Option<FxChannel>,
    /// How much of a span ribbon is drawn, 0 to 1 from its start; the rest folds onto the front.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reveal: Option<FxChannel>,
    /// Starts the part at a station of another span ribbon of the kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<FxBranch>,
}

/// A part that leaves from a station of span ribbon `of`: station `round(at * n)` of its n segments (0 its start, 1 its
/// end). The part's relative points are measured from there, in the frame of that line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct FxBranch {
    pub of: String,
    pub at: FxChannel,
}

/// A span ribbon whose kinks swing to alternate sides, and lift, each by a random share drawn per kink.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct FxJag {
    /// The share of `bend` each kink swings by, drawn in [min, max] (default [0.4, 1]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub swing: Option<[f64; 2]>,
    /// The share of `lift` each kink lifts by, drawn in [min, max] (default: `swing`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lift: Option<[f64; 2]>,
    /// How far a kink may slide along the line, as a share of a segment (0 to 1).
    #[serde(default, skip_serializing_if = "is_default")]
    pub slide: f64,
    /// The power of the swell `sin(pi * u)` that holds the ends still (default 1; below 1 is fuller).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub swell: Option<f64>,
    /// The lowest height a kink may have along the project's up axis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floor: Option<f64>,
}

fn one() -> u32 {
    1
}
fn is_one(value: &u32) -> bool {
    *value == 1
}
fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum FxSpace {
    /// Follows the piece when `api.fx.update` moves or turns it.
    #[default]
    Piece,
    /// Stays where the piece was born.
    World,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum FxAlign {
    Path,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum FxPlane {
    /// Perpendicular to the up axis.
    Ground,
    /// Stands on the up axis, turned to the camera.
    Upright,
    /// Faces the camera.
    Camera,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum FxAnchor {
    #[default]
    Center,
    Bottom,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum FxSweepFrom {
    /// Anticlockwise from `start`, which is relative to the facing.
    #[default]
    Start,
    /// Equally to both sides of the facing; `start` is not read.
    Middle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum FxRibbonSource {
    /// The part's own point over the last `length` seconds of its clock.
    Trail,
    /// From the part's point to the shape's `to`.
    Span,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum FxUv {
    /// The texture once along the ribbon or around the ring.
    #[default]
    Stretch,
    /// The texture once every this many world units.
    Tile(f64),
}

/// A texture of equal cells, for the `frame` channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct FxSheet {
    pub columns: u32,
    pub rows: u32,
}

/// What is fixed for the kind. Channels (`radius`, `width`...) are fields of the part, not of the shape.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[allow(clippy::large_enum_variant)] // Scene data, read once per scene; the size of a variant costs nothing.
pub enum FxShape {
    Quad {
        plane: FxPlane,
        #[serde(default, skip_serializing_if = "is_default")]
        anchor: FxAnchor,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sheet: Option<FxSheet>,
    },
    Ring {
        #[serde(default = "segments")]
        segments: u32,
        #[serde(default = "ground")]
        plane: FxPlane,
        #[serde(default, skip_serializing_if = "is_default")]
        sweep_from: FxSweepFrom,
        #[serde(default, skip_serializing_if = "is_zero")]
        ripple_count: u32,
        #[serde(default, skip_serializing_if = "is_default")]
        uv: FxUv,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sheet: Option<FxSheet>,
    },
    Disc {
        #[serde(default = "segments")]
        segments: u32,
        #[serde(default = "ground")]
        plane: FxPlane,
        #[serde(default, skip_serializing_if = "is_default")]
        sweep_from: FxSweepFrom,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sheet: Option<FxSheet>,
    },
    Ribbon {
        stations: u32,
        source: FxRibbonSource,
        /// Where a `span` ribbon ends; it starts at the part's point.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<FxPoint>,
        #[serde(default = "bend_every", skip_serializing_if = "is_bend_every")]
        bend_every: f64,
        /// `camera` (default) or `ground`: the width lies across the line on the ground.
        #[serde(default = "camera", skip_serializing_if = "is_camera")]
        plane: FxPlane,
        /// Kinks that swing to alternate sides (span ribbons); without it `bend` scatters them as seen from the camera.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        jag: Option<FxJag>,
        /// A span ribbon of `ceil(length / segment_length)` segments, from `min_segments` to `stations - 1`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        segment_length: Option<f64>,
        #[serde(default = "one", skip_serializing_if = "is_one")]
        min_segments: u32,
        #[serde(default, skip_serializing_if = "is_default")]
        uv: FxUv,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sheet: Option<FxSheet>,
    },
    /// Another part's shape, drawn again with its own look: the same line or outline, path and random values.
    Layer { of: String },
}

fn camera() -> FxPlane {
    FxPlane::Camera
}
fn is_camera(plane: &FxPlane) -> bool {
    *plane == FxPlane::Camera
}

fn segments() -> u32 {
    32
}
fn ground() -> FxPlane {
    FxPlane::Ground
}
fn bend_every() -> f64 {
    0.05
}
fn is_bend_every(value: &f64) -> bool {
    *value == 0.05
}
fn is_zero(value: &u32) -> bool {
    *value == 0
}

impl FxShape {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Quad { .. } => "quad",
            Self::Ring { .. } => "ring",
            Self::Disc { .. } => "disc",
            Self::Ribbon { .. } => "ribbon",
            Self::Layer { .. } => "layer",
        }
    }
    pub fn sheet(&self) -> Option<FxSheet> {
        match self {
            Self::Quad { sheet, .. } | Self::Ring { sheet, .. } | Self::Disc { sheet, .. } | Self::Ribbon { sheet, .. } => *sheet,
            Self::Layer { .. } => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum FxEase {
    #[default]
    Linear,
    /// Smoothstep: slow at both ends.
    Smooth,
    /// Cubic, slow first.
    EaseIn,
    /// Cubic, fast first.
    EaseOut,
    /// Past the end by a little, then back: a stamp or a pop.
    EaseBack,
    /// A bow: there and back, highest halfway.
    Arch,
    /// Holds, then jumps at the key.
    Step,
}

impl FxEase {
    pub fn index(self) -> u32 {
        self as u32
    }
    pub(crate) fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "linear" => Self::Linear,
            "smooth" => Self::Smooth,
            "ease_in" => Self::EaseIn,
            "ease_out" => Self::EaseOut,
            "ease_back" => Self::EaseBack,
            "arch" => Self::Arch,
            "step" => Self::Step,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[allow(clippy::large_enum_variant)] // Scene data, read once per scene.
pub enum FxPath {
    Still,
    /// Reaches `to` at `arrive` seconds, then stays.
    Line {
        to: FxPoint,
        arrive: FxChannel,
        #[serde(default, skip_serializing_if = "is_default")]
        ease: FxEase,
    },
    /// A parabola `height` high that lands exactly on `to` at `arrive`.
    Throw {
        to: FxPoint,
        arrive: FxChannel,
        height: FxChannel,
    },
    Bezier {
        c1: FxPoint,
        c2: FxPoint,
        to: FxPoint,
        arrive: FxChannel,
        #[serde(default, skip_serializing_if = "is_default")]
        ease: FxEase,
    },
    /// Around `center` (default: the part's start), at `radius`, at `angle` radians.
    Circle {
        radius: FxChannel,
        angle: FxChannel,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        center: Option<FxPoint>,
    },
    /// Ballistic from `velocity` (units per second), falling at `gravity`, slowed by `drag` per second.
    Fall {
        velocity: FxPoint,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        gravity: Option<FxChannel>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        drag: Option<FxChannel>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct FxMaterial {
    #[serde(default = "transparent", skip_serializing_if = "is_transparent")]
    pub blend: Geometry3DBlend,
    #[serde(default = "cutoff", skip_serializing_if = "is_cutoff")]
    pub alpha_cutoff: f32,
    #[serde(default = "yes", skip_serializing_if = "is_yes")]
    pub double_sided: bool,
    #[serde(default, skip_serializing_if = "is_default")]
    pub filter: Geometry3DFilter,
    #[serde(default, skip_serializing_if = "is_default")]
    pub address: Geometry3DAddress,
    /// Draw order among transparent and additive meshes and effects.
    #[serde(default, skip_serializing_if = "is_default")]
    pub order: i32,
    #[serde(default, skip_serializing_if = "is_default")]
    pub depth_bias: f32,
    /// A scene shader material whose fragment stage shades this part.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shader: Option<String>,
    /// Values of that material's uniforms for this part.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub uniforms: BTreeMap<String, ShaderUniform>,
}

fn transparent() -> Geometry3DBlend {
    Geometry3DBlend::Transparent
}
fn cutoff() -> f32 {
    0.5
}
fn yes() -> bool {
    true
}
fn is_transparent(blend: &Geometry3DBlend) -> bool {
    *blend == Geometry3DBlend::Transparent
}
fn is_cutoff(cutoff: &f32) -> bool {
    *cutoff == 0.5
}
fn is_yes(value: &bool) -> bool {
    *value
}

impl Default for FxMaterial {
    fn default() -> Self {
        Self {
            blend: Geometry3DBlend::Transparent,
            alpha_cutoff: 0.5,
            double_sided: true,
            filter: Geometry3DFilter::Linear,
            address: Geometry3DAddress::Clamp,
            order: 0,
            depth_bias: 0.0,
            shader: None,
            uniforms: BTreeMap::new(),
        }
    }
}

/// One number of a channel: a constant, a parameter, or a random value fixed for the piece and each instance.
#[derive(Debug, Clone, PartialEq)]
pub enum FxValue {
    Number(f64),
    Param(String),
    Vector(Vec<f64>),
    Random(f64, f64),
    /// From the first to the second by instance: `a + (b - a) * index / count`.
    Spread(f64, f64),
}

#[derive(Debug, Clone, PartialEq)]
pub struct FxKey {
    pub age: f64,
    pub value: FxValue,
    pub ease: FxEase,
}

#[derive(Debug, Clone, PartialEq)]
pub enum FxBase {
    Value(FxValue),
    Keys(Vec<FxKey>),
    /// Grows by this much per second of age.
    Speed(FxValue),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FxWave {
    pub amount: f64,
    pub period: f64,
    pub phase: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FxJitter {
    pub amount: f64,
    pub every: f64,
    /// Drawn again at every station of a ribbon (every segment end of a ring), not once for the part.
    pub per_station: bool,
}

/// A number (or colour) over age, as `parse` read it; `source` is what the scene wrote.
#[derive(Debug, Clone, PartialEq)]
pub struct FxChannel {
    pub source: Value,
    pub base: FxBase,
    pub looped: Option<f64>,
    pub wave: Option<FxWave>,
    pub jitter: Option<FxJitter>,
    /// `(u, multiplier)` from head 0 to tail 1 along a ribbon.
    pub over_length: Option<Vec<(f64, f64)>>,
}

const CHANNEL_FORMS: &str = "a channel is a number, \"$param\", [x, y, z], {\"random\": [min, max]}, {\"spread\": [first, end]}, or an object with one of \
\"value\", \"keys\" or \"speed\" and optional \"loop\", \"wave\", \"jitter\", \"over_length\"";

fn number(value: &Value, what: &str) -> Result<f64, String> {
    value.as_f64().filter(|n| n.is_finite()).ok_or_else(|| format!("{what} must be a finite number, not {value}"))
}

impl FxValue {
    fn parse(value: &Value) -> Result<Self, String> {
        match value {
            Value::Number(_) => Ok(Self::Number(number(value, "a value")?)),
            Value::String(text) if text.len() > 1 && text.starts_with('$') => Ok(Self::Param(text[1..].to_string())),
            Value::String(text) => {
                Err(format!("\"{text}\" is not a parameter: write \"$name\" for the kind's parameter name; {CHANNEL_FORMS}"))
            }
            Value::Array(items) => {
                if !(2..=4).contains(&items.len()) {
                    return Err(format!("a vector has 2 to 4 numbers, not {}", items.len()));
                }
                Ok(Self::Vector(items.iter().map(|item| number(item, "a vector's component")).collect::<Result<_, _>>()?))
            }
            Value::Object(object) if object.len() == 1 && object.contains_key("random") => {
                let pair = object["random"].as_array().filter(|pair| pair.len() == 2).ok_or("\"random\" takes [min, max]")?;
                Ok(Self::Random(number(&pair[0], "random's min")?, number(&pair[1], "random's max")?))
            }
            Value::Object(object) if object.len() == 1 && object.contains_key("spread") => {
                let pair = object["spread"].as_array().filter(|pair| pair.len() == 2).ok_or("\"spread\" takes [first, past last]")?;
                Ok(Self::Spread(number(&pair[0], "spread's first")?, number(&pair[1], "spread's end")?))
            }
            _ => Err(CHANNEL_FORMS.to_string()),
        }
    }
}

impl FxChannel {
    pub fn parse(source: &Value) -> Result<Self, String> {
        let plain = |base| Self { source: source.clone(), base, looped: None, wave: None, jitter: None, over_length: None };
        let Value::Object(object) = source else { return Ok(plain(FxBase::Value(FxValue::parse(source)?))) };
        if object.contains_key("random") || object.contains_key("spread") {
            return Ok(plain(FxBase::Value(FxValue::parse(source)?)));
        }
        if let Some(key) =
            object.keys().find(|key| !["value", "keys", "speed", "loop", "wave", "jitter", "over_length"].contains(&key.as_str()))
        {
            return Err(format!("unknown field \"{key}\": {CHANNEL_FORMS}"));
        }
        let forms = ["value", "keys", "speed"].iter().filter(|form| object.contains_key(**form)).count();
        if forms != 1 {
            return Err(format!("give exactly one of \"value\", \"keys\" or \"speed\"; {CHANNEL_FORMS}"));
        }
        let base = if let Some(value) = object.get("value") {
            FxBase::Value(FxValue::parse(value)?)
        } else if let Some(speed) = object.get("speed") {
            FxBase::Speed(FxValue::parse(speed)?)
        } else {
            let keys = object["keys"].as_array().ok_or("\"keys\" takes [[age, value, ease?], ...]")?;
            if keys.is_empty() || keys.len() > super::MAX_FX_KEYS {
                return Err(format!("\"keys\" takes 1 to {} keys, not {}", super::MAX_FX_KEYS, keys.len()));
            }
            let mut parsed: Vec<FxKey> = Vec::with_capacity(keys.len());
            for key in keys {
                let items = key
                    .as_array()
                    .filter(|items| (2..=3).contains(&items.len()))
                    .ok_or_else(|| format!("a key is [age in seconds, value] or [age, value, ease], not {key}"))?;
                let age = number(&items[0], "a key's age (seconds)")?;
                if age < 0.0 {
                    return Err(format!("a key's age is seconds from birth and cannot be {age}"));
                }
                if let Some(previous) = parsed.last()
                    && age < previous.age
                {
                    return Err(format!("key ages must not go down: {} then {age}", previous.age));
                }
                let ease = match items.get(2) {
                    None => FxEase::Linear,
                    Some(Value::String(name)) => FxEase::parse(name).ok_or_else(|| {
                        format!("unknown ease \"{name}\": use linear, smooth, ease_in, ease_out, ease_back, arch or step")
                    })?,
                    Some(other) => return Err(format!("a key's third item is an ease name, not {other}")),
                };
                parsed.push(FxKey { age, value: FxValue::parse(&items[1])?, ease });
            }
            FxBase::Keys(parsed)
        };
        let looped = match object.get("loop") {
            None => None,
            Some(value) => {
                let seconds = number(value, "\"loop\" (seconds)")?;
                if seconds <= 0.0 {
                    return Err("\"loop\" is the seconds its keys repeat over and must be above 0".into());
                }
                if !matches!(base, FxBase::Keys(_)) {
                    return Err("\"loop\" repeats keys; use it with \"keys\"".into());
                }
                Some(seconds)
            }
        };
        let field = |object: &serde_json::Map<String, Value>, name: &str, default: Option<f64>, owner: &str| -> Result<f64, String> {
            match (object.get(name), default) {
                (Some(value), _) => number(value, &format!("{owner}.{name}")),
                (None, Some(default)) => Ok(default),
                (None, None) => Err(format!("{owner} needs \"{name}\"")),
            }
        };
        let wave = match object.get("wave") {
            None => None,
            Some(Value::Object(wave)) => {
                if let Some(key) = wave.keys().find(|key| !["amount", "period", "phase"].contains(&key.as_str())) {
                    return Err(format!("wave has amount, period and phase, not \"{key}\""));
                }
                let period = field(wave, "period", None, "wave")?;
                if period <= 0.0 {
                    return Err("wave.period is seconds and must be above 0".into());
                }
                Some(FxWave { amount: field(wave, "amount", None, "wave")?, period, phase: field(wave, "phase", Some(0.0), "wave")? })
            }
            Some(_) => return Err("\"wave\" takes {\"amount\", \"period\", \"phase\"?}".into()),
        };
        let jitter = match object.get("jitter") {
            None => None,
            Some(Value::Object(jitter)) => {
                if let Some(key) = jitter.keys().find(|key| !["amount", "every", "per_station"].contains(&key.as_str())) {
                    return Err(format!("jitter has amount, every and per_station, not \"{key}\""));
                }
                let every = field(jitter, "every", None, "jitter")?;
                if every <= 0.0 {
                    return Err("jitter.every is seconds and must be above 0".into());
                }
                let per_station = match jitter.get("per_station") {
                    None => false,
                    Some(Value::Bool(on)) => *on,
                    Some(other) => return Err(format!("jitter.per_station is true or false, not {other}")),
                };
                Some(FxJitter { amount: field(jitter, "amount", None, "jitter")?, every, per_station })
            }
            Some(_) => return Err("\"jitter\" takes {\"amount\", \"every\", \"per_station\"?}".into()),
        };
        let over_length = match object.get("over_length") {
            None => None,
            Some(Value::Array(points)) if !points.is_empty() && points.len() <= super::MAX_FX_KEYS => {
                let mut parsed: Vec<(f64, f64)> = Vec::new();
                for point in points {
                    let pair = point.as_array().filter(|pair| pair.len() == 2).ok_or("over_length takes [[u, multiplier], ...]")?;
                    let u = number(&pair[0], "over_length's u")?;
                    if !(0.0..=1.0).contains(&u) || parsed.last().is_some_and(|(last, _)| u < *last) {
                        return Err("over_length's u goes from 0 (head) to 1 (tail) and must not go down".into());
                    }
                    parsed.push((u, number(&pair[1], "over_length's multiplier")?));
                }
                Some(parsed)
            }
            Some(_) => return Err(format!("\"over_length\" takes 1 to {} [u, multiplier] pairs", super::MAX_FX_KEYS)),
        };
        Ok(Self { source: source.clone(), base, looped, wave, jitter, over_length })
    }

    /// How many numbers its values have: 1, or the length of its vectors. Mixed widths are an error.
    pub fn width(&self) -> Result<usize, String> {
        let width = |value: &FxValue| match value {
            FxValue::Vector(items) => items.len(),
            _ => 1,
        };
        let widths: Vec<usize> = match &self.base {
            FxBase::Value(value) | FxBase::Speed(value) => vec![width(value)],
            FxBase::Keys(keys) => keys.iter().map(|key| width(&key.value)).collect(),
        };
        let first = widths[0];
        if widths.iter().any(|w| *w != first) {
            return Err("its values mix numbers and vectors".into());
        }
        Ok(first)
    }
}

impl Serialize for FxChannel {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.source.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for FxChannel {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let source = Value::deserialize(deserializer)?;
        Self::parse(&source).map_err(serde::de::Error::custom)
    }
}

#[cfg(feature = "dev-tools")]
impl schemars::JsonSchema for FxChannel {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "FxChannel".into()
    }
    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "description": "A number or colour over age: a number, \"$param\", [x, y, z], {\"random\": [min, max]}, {\"spread\": [first, end]}, or {\"value\" | \"keys\" | \"speed\": ..., \"loop\"?, \"wave\"?, \"jitter\"?, \"over_length\"?}. Keys are [[age in seconds, value, ease?], ...].",
            "anyOf": [
                {"type": "number"},
                {"type": "string", "pattern": "^\\$"},
                {"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 4},
                {"type": "object"}
            ]
        })
    }
}

/// A point relative to the piece (`forward`, `left`, `up` or `angle`, `distance`, `up`), or a Vec3 parameter in
/// world space.
#[derive(Debug, Clone, PartialEq)]
pub enum FxPointSpec {
    Param(String),
    Cartesian { forward: Option<FxChannel>, left: Option<FxChannel>, up: Option<FxChannel> },
    Polar { angle: Option<FxChannel>, distance: Option<FxChannel>, up: Option<FxChannel> },
}

#[derive(Debug, Clone, PartialEq)]
pub struct FxPoint {
    pub source: Value,
    pub spec: FxPointSpec,
}

const POINT_FORMS: &str = "a point is \"$param\" (a Vec3 parameter in world space) or relative to the piece: {\"forward\", \"left\", \"up\"} or {\"angle\", \"distance\", \"up\"}";

impl FxPoint {
    pub fn parse(source: &Value) -> Result<Self, String> {
        let spec = match source {
            Value::String(text) if text.len() > 1 && text.starts_with('$') => FxPointSpec::Param(text[1..].to_string()),
            Value::Object(object) => {
                let channel = |name: &str| object.get(name).map(FxChannel::parse).transpose().map_err(|e| format!("{name}: {e}"));
                if object.keys().all(|key| ["forward", "left", "up"].contains(&key.as_str())) {
                    FxPointSpec::Cartesian { forward: channel("forward")?, left: channel("left")?, up: channel("up")? }
                } else if object.keys().all(|key| ["angle", "distance", "up"].contains(&key.as_str())) {
                    FxPointSpec::Polar { angle: channel("angle")?, distance: channel("distance")?, up: channel("up")? }
                } else {
                    return Err(format!("{POINT_FORMS}; x, y and z are not used because the up axis is the project's"));
                }
            }
            _ => return Err(POINT_FORMS.to_string()),
        };
        Ok(Self { source: source.clone(), spec })
    }
}

impl Serialize for FxPoint {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.source.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for FxPoint {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let source = Value::deserialize(deserializer)?;
        Self::parse(&source).map_err(serde::de::Error::custom)
    }
}

#[cfg(feature = "dev-tools")]
impl schemars::JsonSchema for FxPoint {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "FxPoint".into()
    }
    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "description": "\"$param\" (a Vec3 parameter in world space), or relative to the piece: {\"forward\", \"left\", \"up\"} or {\"angle\", \"distance\", \"up\"}, each a channel.",
            "anyOf": [
                {"type": "string", "pattern": "^\\$"},
                {"type": "object", "additionalProperties": false, "properties": {"forward": {}, "left": {}, "up": {}}},
                {"type": "object", "additionalProperties": false, "properties": {"angle": {}, "distance": {}, "up": {}}}
            ]
        })
    }
}

/// How much of the world's effects may exist at once, and which way is up for them (`fx` in project.unone.json).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct FxSettings {
    /// `"y"` (default) or `"z"`: the axis ground planes are perpendicular to and gravity pulls against.
    pub up: FxUp,
    /// Pieces of all kinds alive at once. Undeclared means 8192.
    pub max_pieces: NonZeroU32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum FxUp {
    #[default]
    Y,
    Z,
}

impl Default for FxSettings {
    fn default() -> Self {
        Self { up: FxUp::Y, max_pieces: const { NonZeroU32::new(8192).unwrap() } }
    }
}
