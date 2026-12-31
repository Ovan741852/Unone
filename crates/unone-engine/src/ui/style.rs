//! Portable leaf styling: typography, padding, background and border.
use serde::{Deserialize, Serialize};

use super::UiTextShadow;

/// Shared UI styling uses vertical design units (one unit is 1% of viewport
/// height), including horizontal padding and letter spacing. Styles are local
/// to one leaf: components do not create implicit style inheritance.
#[derive(Debug, Default, Clone, Copy, Deserialize, Serialize, PartialEq)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct UiInsets {
    #[serde(default)]
    pub left: f64,
    #[serde(default)]
    pub top: f64,
    #[serde(default)]
    pub right: f64,
    #[serde(default)]
    pub bottom: f64,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum UiTextAlign {
    Start,
    Center,
    End,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum UiVerticalAlign {
    Top,
    Middle,
    Bottom,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum UiTextWrap {
    None,
    Word,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum UiTextOverflow {
    Clip,
    Ellipsis,
}

/// Portable style data. Web and native hosts draw sharp text_shadow (native
/// clips the shadow pass to the unshifted content rectangle); editable
/// text_input is unsupported natively.
/// Fonts name installed host families, not files
/// or URLs. An explicit font_size is never inferred from the node's box and is
/// never silently shrunk to fit it. A styled text leaf defaults to font_size=2,
/// weight=400, line_height=1.2, centered/middle, no-wrap and clipped overflow.
/// Absence of the entire style object preserves the legacy presentation path.
#[derive(Debug, Default, Clone, Deserialize, Serialize, PartialEq)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct UiStyle {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_shadow: Option<UiTextShadow>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_family: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_weight: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_height: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub letter_spacing: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[f64; 4]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_align: Option<UiTextAlign>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vertical_align: Option<UiVerticalAlign>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wrap: Option<UiTextWrap>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overflow: Option<UiTextOverflow>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub padding: Option<UiInsets>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<[f64; 4]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border_color: Option<[f64; 4]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border_width: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border_radius: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f64>,
}

impl UiStyle {
    pub fn validate(&self) -> Result<(), String> {
        if let Some(shadow) = self.text_shadow {
            shadow.validate()?;
        }
        let range = |name: &str, value: Option<f64>, min: f64, max: f64, inclusive_min: bool| {
            if value.is_some_and(|v| !v.is_finite() || v > max || if inclusive_min { v < min } else { v <= min }) {
                Err(format!("UI_STYLE_INVALID: {name} must be finite and {} {min} and <= {max}", if inclusive_min { ">=" } else { ">" }))
            } else {
                Ok(())
            }
        };
        if self.font_family.as_ref().is_some_and(|name| {
            name.trim().is_empty()
                || name.len() > 256
                || name.chars().any(char::is_control)
                || name.contains("://")
                || name.contains([';', '{', '}'])
        }) {
            return Err("UI_STYLE_INVALID: font_family must name installed font families (1..256 bytes), not a URL or stylesheet".into());
        }
        range("font_size", self.font_size, 0.0, 100.0, false)?;
        if self.font_weight.is_some_and(|weight| !(100..=900).contains(&weight)) {
            return Err("UI_STYLE_INVALID: font_weight must be an integer from 100 to 900".into());
        }
        range("line_height", self.line_height, 0.5, 4.0, true)?;
        range("letter_spacing", self.letter_spacing, -10.0, 10.0, true)?;
        range("border_width", self.border_width, 0.0, 100.0, true)?;
        range("border_radius", self.border_radius, 0.0, 100.0, true)?;
        range("opacity", self.opacity, 0.0, 1.0, true)?;
        if let Some(padding) = self.padding {
            for (name, value) in [
                ("padding.left", padding.left),
                ("padding.top", padding.top),
                ("padding.right", padding.right),
                ("padding.bottom", padding.bottom),
            ] {
                range(name, Some(value), 0.0, 100.0, true)?;
            }
        }
        for (name, color) in [("color", self.color), ("background", self.background), ("border_color", self.border_color)] {
            if color.is_some_and(|rgba| rgba.iter().any(|v| !v.is_finite() || !(0.0..=1.0).contains(v))) {
                return Err(format!("UI_STYLE_INVALID: {name} must contain four finite RGBA values in 0..1"));
            }
        }
        if self.overflow == Some(UiTextOverflow::Ellipsis) && self.wrap == Some(UiTextWrap::Word) {
            return Err("UI_STYLE_INVALID: ellipsis requires wrap=none (or omitted wrap)".into());
        }
        Ok(())
    }

    /// Brings a style `validate` refuses into its ranges, for a released player
    /// that goes on: a number to the nearest accepted one, anything else to
    /// its default. A text without room for its letters becomes tiny.
    pub(super) fn mend(&mut self) {
        let clamp = |value: &mut Option<f64>, min: f64, max: f64| *value = value.filter(|v| !v.is_nan()).map(|v| v.clamp(min, max));
        clamp(&mut self.font_size, Self::SMALLEST_FONT, 100.0);
        clamp(&mut self.line_height, 0.5, 4.0);
        clamp(&mut self.letter_spacing, -10.0, 10.0);
        clamp(&mut self.border_width, 0.0, 100.0);
        clamp(&mut self.border_radius, 0.0, 100.0);
        clamp(&mut self.opacity, 0.0, 1.0);
        self.font_weight = self.font_weight.map(|weight| weight.clamp(100, 900));
        if let Some(padding) = &mut self.padding {
            for side in [&mut padding.left, &mut padding.top, &mut padding.right, &mut padding.bottom] {
                *side = if side.is_nan() { 0.0 } else { side.clamp(0.0, 100.0) };
            }
        }
        for color in [&mut self.color, &mut self.background, &mut self.border_color].into_iter().flatten() {
            for channel in color {
                *channel = if channel.is_nan() { 0.0 } else { channel.clamp(0.0, 1.0) };
            }
        }
        if self.overflow == Some(UiTextOverflow::Ellipsis) && self.wrap == Some(UiTextWrap::Word) {
            self.overflow = None;
        }
        self.text_shadow = self.text_shadow.filter(|shadow| shadow.validate().is_ok());
        // What is left has no nearest value: a font family that names no font.
        if self.validate().is_err() {
            self.font_family = None;
        }
    }

    const SMALLEST_FONT: f64 = 0.05;

    pub(super) fn has_text_fields(&self) -> bool {
        self.text_shadow.is_some()
            || self.font_family.is_some()
            || self.font_size.is_some()
            || self.font_weight.is_some()
            || self.line_height.is_some()
            || self.letter_spacing.is_some()
            || self.color.is_some()
            || self.text_align.is_some()
            || self.vertical_align.is_some()
            || self.wrap.is_some()
            || self.overflow.is_some()
    }
}
