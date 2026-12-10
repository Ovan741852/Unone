//! UI text: measuring with the same shaping resvg rasters, wrapping and
//! ellipsis, and the text markup of styled and unstyled leaves.
use unicode_script::{Script, UnicodeScript};
use unicode_segmentation::UnicodeSegmentation;
use unone_engine::{UiStyle, UiTextAlign, UiTextOverflow, UiTextWrap, UiVerticalAlign};

use super::raster::{LeafBox, Rasterizer};
use crate::R;

pub(crate) fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

pub(super) fn rgba(color: [f64; 4]) -> String {
    format!(
        "rgb({},{},{})",
        color[0] * 255.,
        color[1] * 255.,
        color[2] * 255.
    )
}

fn text_tag(text: &str, family: &str, size: f64, weight: u16, spacing: f64) -> String {
    format!(
        "<text x='0' y='0' xml:space='preserve' font-family='{}' font-size='{size}' font-weight='{weight}' letter-spacing='{spacing}'>{}</text>",
        escape(family),
        escape(text)
    )
}

/// Use the same shaped text that resvg will rasterize, including fallback faces
/// and spacing, rather than estimating line width from character count.
pub(crate) fn measure_text(
    options: &resvg::usvg::Options<'_>,
    text: &str,
    family: &str,
    size: f64,
    weight: u16,
    spacing: f64,
) -> R<f64> {
    if text.is_empty() {
        return Ok(0.);
    }
    let source = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' width='1' height='1'>{}</svg>",
        text_tag(text, family, size, weight, spacing)
    );
    let tree = resvg::usvg::Tree::from_str(&source, options)
        .map_err(|e| format!("UI_TEXT_LAYOUT_FAILED: {e}"))?;
    Ok(tree
        .root()
        .children()
        .first()
        .map_or(0., |node| node.bounding_box().width() as f64))
}

pub(super) fn fit_prefix<F: FnMut(&str) -> R<f64>>(text: &str, width: f64, measure: &mut F) -> R<usize> {
    let ends: Vec<_> = text
        .grapheme_indices(true)
        .map(|(at, g)| at + g.len())
        .collect();
    let (mut low, mut high) = (0, ends.len());
    while low < high {
        let mid = (low + high).div_ceil(2);
        if measure(&text[..ends[mid - 1]])? <= width {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    Ok(if low == 0 { 0 } else { ends[low - 1] })
}

pub(crate) fn wrap_lines<F: FnMut(&str) -> R<f64>>(
    text: &str,
    width: f64,
    wrap: bool,
    measure: &mut F,
) -> R<Vec<String>> {
    let mut out = Vec::new();
    for paragraph in text.split('\n') {
        let mut rest = paragraph.trim_end_matches('\r');
        if !wrap || rest.is_empty() {
            out.push(rest.to_owned());
            continue;
        }
        while !rest.is_empty() {
            let fit = fit_prefix(rest, width, measure)?;
            if fit == rest.len() {
                out.push(rest.trim_end().to_owned());
                break;
            }
            let fit = if fit == 0 {
                rest.graphemes(true).next().unwrap().len()
            } else {
                fit
            };
            let cjk = |text: &str| {
                text.chars().any(|c| {
                    matches!(
                        c.script(),
                        Script::Han | Script::Hiragana | Script::Katakana | Script::Hangul
                    )
                })
            };
            let boundary = rest[..fit]
                .grapheme_indices(true)
                .rev()
                .find_map(|(at, g)| {
                    let end = at + g.len();
                    (g.chars().any(char::is_whitespace)
                        || cjk(g)
                        || cjk(rest[end..].graphemes(true).next().unwrap_or("")))
                    .then_some(end)
                });
            let end = boundary.unwrap_or(fit);
            out.push(rest[..end].trim_end().to_owned());
            rest = rest[end..].trim_start();
        }
    }
    Ok(out)
}

/// Cut each line wider than `width` to the longest prefix that fits with "…".
fn ellipsize<F: FnMut(&str) -> R<f64>>(lines: &mut [String], width: f64, measure: &mut F) -> R<()> {
    for line in lines {
        if measure(line)? > width {
            let ellipsis = "…";
            if measure(ellipsis)? > width {
                line.clear();
                continue;
            }
            let mut fit = fit_prefix(line, width - measure(ellipsis)?, measure)?;
            // Kerning can make a combined suffix differ from isolated widths.
            while fit > 0 && measure(&format!("{}…", &line[..fit]))? > width {
                fit = line[..fit]
                    .grapheme_indices(true)
                    .next_back()
                    .map_or(0, |(at, _)| at);
            }
            *line = format!("{}…", line[..fit].trim_end());
        }
    }
    Ok(())
}

/// Where a text block of `block_height` starts in `rect`, and the x and
/// text-anchor its lines use.
fn block_origin(style: &UiStyle, rect: [f64; 4], block_height: f64) -> (f64, f64, &'static str) {
    let [x, y, w, h] = rect;
    let top = match style.vertical_align.unwrap_or(UiVerticalAlign::Middle) {
        UiVerticalAlign::Top => y,
        UiVerticalAlign::Middle => y + (h - block_height) / 2.,
        UiVerticalAlign::Bottom => y + h - block_height,
    };
    let (tx, anchor) = match style.text_align.unwrap_or(UiTextAlign::Center) {
        UiTextAlign::Start => (x, "start"),
        UiTextAlign::Center => (x + w / 2., "middle"),
        UiTextAlign::End => (x + w, "end"),
    };
    (top, tx, anchor)
}

impl Rasterizer {
    /// A styled leaf's text: wrapped, ellipsized, aligned in `rect` (the
    /// content box), with an optional sharp shadow drawn first.
    pub(super) fn styled_text(
        &self,
        svg: &mut String,
        text: &str,
        style: &UiStyle,
        rect: [f64; 4],
        unit: f64,
    ) -> R<()> {
        if text.is_empty() {
            return Ok(());
        }
        if self.options.fontdb.faces().next().is_none() {
            return Err(
                "UI_FONT_UNAVAILABLE: package a licensed font via presentation.ui.fonts".into(),
            );
        }
        let [_, _, w, h] = rect;
        if w <= 0. || h <= 0. {
            return Ok(());
        }
        let family = style.font_family.as_deref().unwrap_or(&self.family);
        let size = style.font_size.unwrap_or(2.) * unit;
        let weight = style.font_weight.unwrap_or(400);
        let spacing = style.letter_spacing.unwrap_or(0.) * unit;
        let line_height = size * style.line_height.unwrap_or(1.2);
        let mut measure =
            |value: &str| measure_text(&self.options, value, family, size, weight, spacing);
        let mut lines = wrap_lines(text, w, style.wrap == Some(UiTextWrap::Word), &mut measure)?;
        if style.overflow == Some(UiTextOverflow::Ellipsis) {
            ellipsize(&mut lines, w, &mut measure)?;
        }
        let block_height = lines.len() as f64 * line_height;
        let (top, tx, anchor) = block_origin(style, rect, block_height);
        let color = style.color.unwrap_or([1., 1., 1., 1.]);
        // A sharp shadow is the same glyph layout drawn first, offset and in the
        // shadow color. It shares the content clip; Web clips each pass to its
        // own translated rectangle, so a large offset can differ at the edges.
        let shadow = style.text_shadow.map(|s| (s.offset_x * unit, s.offset_y * unit, s.color));
        for (dx, dy, fill) in shadow.into_iter().chain(std::iter::once((0., 0., color))) {
            for (index, line) in lines.iter().enumerate() {
                let cy = top + line_height * (index as f64 + 0.5) + dy;
                *svg += &format!(
                    "<text x='{}' y='{cy}' xml:space='preserve' text-anchor='{anchor}' dominant-baseline='central' font-family='{}' font-size='{size}' font-weight='{weight}' letter-spacing='{spacing}' fill='{}' fill-opacity='{}'>{}</text>",
                    tx + dx,
                    escape(family),
                    rgba(fill),
                    fill[3],
                    escape(line)
                );
            }
        }
        Ok(())
    }

    /// An unstyled leaf's text: white, centred in the whole leaf, sized so
    /// its lines fill the height.
    pub(super) fn plain_text(&self, svg: &mut String, text: &str, leaf: &LeafBox) -> R<()> {
        if text.is_empty() {
            return Ok(());
        }
        if self.options.fontdb.faces().next().is_none() {
            return Err("UI_FONT_UNAVAILABLE: package a licensed font via presentation.ui.font_source".into());
        }
        let LeafBox { x, y, w, h, .. } = *leaf;
        let lines: Vec<_> = text.lines().collect();
        let size = (h / (lines.len().max(1) as f64 * 1.2)).min(h * 0.72);
        for (i, line) in lines.iter().enumerate() {
            let cy = y
                + h / 2.
                + (i as f64 - (lines.len() - 1) as f64 / 2.) * size * 1.2;
            *svg += &format!(
                "<text x='{}' y='{cy}' text-anchor='middle' dominant-baseline='central' font-family='{}' font-size='{size}' fill='white'>{}</text>",
                x + w / 2.,
                escape(&self.family),
                escape(line)
            );
        }
        Ok(())
    }
}
