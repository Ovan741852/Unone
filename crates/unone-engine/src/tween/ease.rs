//! The curves between two keys. Only additions and multiplications: libm results differ between platforms, and a tweened
//! number can reach gameplay and observations (docs/luau-determinism.md).

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Ease {
    #[default]
    Linear,
    Smooth,
    In,
    Out,
    InOut,
    Back,
    Anticipate,
    Spring,
    Bounce,
    Arch,
    Step,
}

/// Every ease by the name a key gives, in the order errors list them. A name `api.fx` keys also take draws the same
/// curve there.
pub(crate) const EASES: [(&str, Ease); 11] = [
    ("linear", Ease::Linear),
    ("smooth", Ease::Smooth),
    ("ease_in", Ease::In),
    ("ease_out", Ease::Out),
    ("ease_in_out", Ease::InOut),
    ("ease_back", Ease::Back),
    ("anticipate", Ease::Anticipate),
    ("spring", Ease::Spring),
    ("bounce", Ease::Bounce),
    ("arch", Ease::Arch),
    ("step", Ease::Step),
];

/// cos of `turns` whole turns, for 0 or more: folded into the first quarter turn, then its Taylor series, within 1e-9.
fn cos_turns(turns: f64) -> f64 {
    let turn = turns - turns.floor();
    let half = if turn > 0.5 { 1.0 - turn } else { turn };
    let (quarter, sign) = if half > 0.25 { (0.5 - half, -1.0) } else { (half, 1.0) };
    let angle = std::f64::consts::TAU * quarter;
    let (mut term, mut sum) = (1.0, 1.0);
    for n in 1..9 {
        let k = 2.0 * f64::from(n);
        term *= -(angle * angle) / (k * (k - 1.0));
        sum += term;
    }
    sign * sum
}

impl Ease {
    /// The ease `name`; `what` says whose it is.
    pub fn named(name: &str, what: &str) -> Result<Self, String> {
        Self::parse(name).ok_or_else(|| {
            let known: Vec<&str> = EASES.iter().map(|(name, _)| *name).collect();
            super::def::invalid(format!("{what}: \"{name}\" is not an ease; use {}", known.join(", ")))
        })
    }

    pub fn parse(name: &str) -> Option<Self> {
        EASES.iter().find(|(known, _)| *known == name).map(|(_, ease)| *ease)
    }

    /// The share of the way at share `t` of the time: 0 at 0 and 1 at 1, but `arch` comes back to 0.
    pub fn at(self, t: f64) -> f64 {
        let t = t.clamp(0.0, 1.0);
        let left = 1.0 - t;
        match self {
            Self::Linear => t,
            Self::Smooth => t * t * (3.0 - 2.0 * t),
            Self::In => t * t * t,
            Self::Out => 1.0 - left * left * left,
            Self::InOut if t < 0.5 => 4.0 * t * t * t,
            Self::InOut => 1.0 - 4.0 * left * left * left,
            Self::Back => 1.0 - 2.70158 * left * left * left + 1.70158 * left * left,
            Self::Anticipate => 2.70158 * t * t * t - 1.70158 * t * t,
            // Past the end, short of it, then there; each swing smaller.
            Self::Spring => 1.0 - left * left * left * cos_turns(1.75 * t),
            Self::Bounce => {
                let (from, floor) = if t < 4.0 / 11.0 {
                    (0.0, 0.0)
                } else if t < 8.0 / 11.0 {
                    (6.0 / 11.0, 0.75)
                } else if t < 10.0 / 11.0 {
                    (9.0 / 11.0, 0.9375)
                } else {
                    (10.5 / 11.0, 0.984375)
                };
                7.5625 * (t - from) * (t - from) + floor
            }
            // sin of a half turn: cos a quarter turn earlier.
            Self::Arch => cos_turns((0.5 * t - 0.25).abs()),
            Self::Step if t >= 1.0 => 1.0,
            Self::Step => 0.0,
        }
    }
}
