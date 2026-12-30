//! UI text: measuring with the same shaping resvg rasters, wrapping and
//! ellipsis.
use unicode_script::{Script, UnicodeScript};
use unicode_segmentation::UnicodeSegmentation;

use crate::R;

pub(crate) fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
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
pub(super) fn ellipsize<F: FnMut(&str) -> R<f64>>(lines: &mut [String], width: f64, measure: &mut F) -> R<()> {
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
