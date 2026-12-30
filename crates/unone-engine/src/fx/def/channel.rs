//! A number or colour over a piece's age: how a kind writes it, and what each form means.
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::FxEase;
use crate::fx::MAX_FX_KEYS;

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

impl FxBase {
    /// The one of "value", "keys" and "speed" a channel object gives.
    fn parse(object: &Map<String, Value>) -> Result<Self, String> {
        let forms = ["value", "keys", "speed"].iter().filter(|form| object.contains_key(**form)).count();
        if forms != 1 {
            return Err(format!("give exactly one of \"value\", \"keys\" or \"speed\"; {CHANNEL_FORMS}"));
        }
        if let Some(value) = object.get("value") {
            return Ok(Self::Value(FxValue::parse(value)?));
        }
        if let Some(speed) = object.get("speed") {
            return Ok(Self::Speed(FxValue::parse(speed)?));
        }
        let keys = object["keys"].as_array().ok_or("\"keys\" takes [[age, value, ease?], ...]")?;
        if keys.is_empty() || keys.len() > MAX_FX_KEYS {
            return Err(format!("\"keys\" takes 1 to {MAX_FX_KEYS} keys, not {}", keys.len()));
        }
        let mut parsed: Vec<FxKey> = Vec::with_capacity(keys.len());
        for key in keys {
            parsed.push(FxKey::parse(key, parsed.last().map(|last| last.age))?);
        }
        Ok(Self::Keys(parsed))
    }
}

impl FxKey {
    /// A key that follows one of age `previous`.
    fn parse(key: &Value, previous: Option<f64>) -> Result<Self, String> {
        let items = key
            .as_array()
            .filter(|items| (2..=3).contains(&items.len()))
            .ok_or_else(|| format!("a key is [age in seconds, value] or [age, value, ease], not {key}"))?;
        let age = number(&items[0], "a key's age (seconds)")?;
        if age < 0.0 {
            return Err(format!("a key's age is seconds from birth and cannot be {age}"));
        }
        if let Some(previous) = previous
            && age < previous
        {
            return Err(format!("key ages must not go down: {previous} then {age}"));
        }
        let ease = match items.get(2) {
            None => FxEase::Linear,
            Some(Value::String(name)) => FxEase::parse(name)
                .ok_or_else(|| format!("unknown ease \"{name}\": use linear, smooth, ease_in, ease_out, ease_back, arch or step"))?,
            Some(other) => return Err(format!("a key's third item is an ease name, not {other}")),
        };
        Ok(Self { age, value: FxValue::parse(&items[1])?, ease })
    }
}

/// The seconds a channel's keys repeat over.
fn looped(value: &Value, base: &FxBase) -> Result<f64, String> {
    let seconds = number(value, "\"loop\" (seconds)")?;
    if seconds <= 0.0 {
        return Err("\"loop\" is the seconds its keys repeat over and must be above 0".into());
    }
    if !matches!(base, FxBase::Keys(_)) {
        return Err("\"loop\" repeats keys; use it with \"keys\"".into());
    }
    Ok(seconds)
}

/// A number of `owner`, which must be there unless it has a default.
fn field(object: &Map<String, Value>, name: &str, default: Option<f64>, owner: &str) -> Result<f64, String> {
    match (object.get(name), default) {
        (Some(value), _) => number(value, &format!("{owner}.{name}")),
        (None, Some(default)) => Ok(default),
        (None, None) => Err(format!("{owner} needs \"{name}\"")),
    }
}

impl FxWave {
    fn parse(value: &Value) -> Result<Self, String> {
        let Value::Object(wave) = value else { return Err("\"wave\" takes {\"amount\", \"period\", \"phase\"?}".into()) };
        if let Some(key) = wave.keys().find(|key| !["amount", "period", "phase"].contains(&key.as_str())) {
            return Err(format!("wave has amount, period and phase, not \"{key}\""));
        }
        let period = field(wave, "period", None, "wave")?;
        if period <= 0.0 {
            return Err("wave.period is seconds and must be above 0".into());
        }
        Ok(Self { amount: field(wave, "amount", None, "wave")?, period, phase: field(wave, "phase", Some(0.0), "wave")? })
    }
}

impl FxJitter {
    fn parse(value: &Value) -> Result<Self, String> {
        let Value::Object(jitter) = value else { return Err("\"jitter\" takes {\"amount\", \"every\", \"per_station\"?}".into()) };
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
        Ok(Self { amount: field(jitter, "amount", None, "jitter")?, every, per_station })
    }
}

/// [u, multiplier] pairs along a ribbon, from its head to its tail.
fn over_length(value: &Value) -> Result<Vec<(f64, f64)>, String> {
    let points = value
        .as_array()
        .filter(|points| !points.is_empty() && points.len() <= MAX_FX_KEYS)
        .ok_or_else(|| format!("\"over_length\" takes 1 to {MAX_FX_KEYS} [u, multiplier] pairs"))?;
    let mut parsed: Vec<(f64, f64)> = Vec::new();
    for point in points {
        let pair = point.as_array().filter(|pair| pair.len() == 2).ok_or("over_length takes [[u, multiplier], ...]")?;
        let u = number(&pair[0], "over_length's u")?;
        if !(0.0..=1.0).contains(&u) || parsed.last().is_some_and(|(last, _)| u < *last) {
            return Err("over_length's u goes from 0 (head) to 1 (tail) and must not go down".into());
        }
        parsed.push((u, number(&pair[1], "over_length's multiplier")?));
    }
    Ok(parsed)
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
        let base = FxBase::parse(object)?;
        let looped = object.get("loop").map(|value| looped(value, &base)).transpose()?;
        let wave = object.get("wave").map(FxWave::parse).transpose()?;
        let jitter = object.get("jitter").map(FxJitter::parse).transpose()?;
        let over_length = object.get("over_length").map(over_length).transpose()?;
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
