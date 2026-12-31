//! UI text: measuring with the same shaping resvg rasters, wrapping and
//! ellipsis.
use std::{collections::HashMap, sync::{Mutex, PoisonError}};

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

/// What a text is measured with.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Typeface<'a> {
    pub(super) family: &'a str,
    pub(super) size: f64,
    pub(super) weight: u16,
    pub(super) spacing: f64,
}

impl Typeface<'_> {
    /// A width `text` certainly stays within, without laying it out; None for letters nobody can say that of.
    fn at_most(&self, text: &str) -> Option<f64> {
        text.chars().try_fold(0., |width, letter| {
            let ems = match letter {
                ' '..='~' | '\u{a1}'..='\u{24f}' => 2.,
                '\u{3000}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{ac00}'..='\u{d7a3}' | '\u{ff01}'..='\u{ff60}' => 1.3,
                _ => return None,
            };
            Some(width + ems * self.size + self.spacing.max(0.))
        })
    }
}

/// The widths of texts that were measured, by typeface: a page shows the same words again and again.
#[derive(Default)]
pub(super) struct Widths(Mutex<Vec<Measured>>);

struct Measured {
    family: String,
    size: f64,
    weight: u16,
    spacing: f64,
    widths: HashMap<String, f64>,
}

impl Widths {
    /// So many texts of a typeface, and so many typefaces, are remembered before it starts over.
    const TEXTS: usize = 4096;
    const TYPEFACES: usize = 64;

    pub(super) fn of(&self, options: &resvg::usvg::Options<'_>, text: &str, face: Typeface) -> R<f64> {
        let known = |all: &[Measured]| all.iter().position(|one| face == Typeface { family: &one.family, size: one.size, weight: one.weight, spacing: one.spacing });
        let lock = || self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let found = {
            let all = lock();
            known(&all).and_then(|at| all[at].widths.get(text).copied())
        };
        if let Some(width) = found {
            return Ok(width);
        }
        let width = measure_text(options, text, face.family, face.size, face.weight, face.spacing)?;
        let mut all = lock();
        let at = known(&all).unwrap_or_else(|| {
            if all.len() >= Self::TYPEFACES {
                all.clear();
            }
            all.push(Measured { family: face.family.to_owned(), size: face.size, weight: face.weight, spacing: face.spacing, widths: HashMap::new() });
            all.len() - 1
        });
        let widths = &mut all[at].widths;
        if widths.len() >= Self::TEXTS {
            widths.clear();
        }
        widths.insert(text.to_owned(), width);
        Ok(width)
    }

    /// The width of `text`, or one that is certainly no smaller when that fits into `room` as well.
    pub(super) fn within(&self, options: &resvg::usvg::Options<'_>, text: &str, face: Typeface, room: f64) -> R<f64> {
        match face.at_most(text) {
            Some(most) if most <= room => Ok(most),
            _ => self.of(options, text, face),
        }
    }
}

/// How many letters the first line of a text is guessed to hold; its width tells the rest.
const FIRST_GUESS: usize = 8;
/// After so many guesses the rest is halved each time, whatever widths the letters have.
const GUESSES: usize = 6;

/// The longest beginning of `text` that is no wider than `width`, as bytes and as letters. Measuring lays the text out, so
/// the letters measured tell how many more to try, and the search begins at `guess`: the same words are then asked for
/// again when a text grows letter by letter (Widths answers those at once).
pub(super) fn fit_prefix<F: FnMut(&str) -> R<f64>>(text: &str, width: f64, guess: usize, measure: &mut F) -> R<(usize, usize)> {
    let ends: Vec<_> = text
        .grapheme_indices(true)
        .map(|(at, g)| at + g.len())
        .collect();
    let (mut low, mut high, mut tried) = (0, ends.len(), 0);
    let mut next = guess;
    while low < high {
        let count = if tried < GUESSES { next.clamp(low + 1, high) } else { (low + high).div_ceil(2) };
        tried += 1;
        let measured = measure(&text[..ends[count - 1]])?;
        if measured <= width {
            low = count;
        } else {
            high = count - 1;
        }
        next = if measured > 0. { (count as f64 * width / measured) as usize } else { high };
    }
    Ok(if low == 0 { (0, 0) } else { (ends[low - 1], low) })
}

pub(crate) fn wrap_lines<F: FnMut(&str) -> R<f64>>(
    text: &str,
    width: f64,
    wrap: bool,
    measure: &mut F,
) -> R<Vec<String>> {
    let mut out = Vec::new();
    let mut guess = FIRST_GUESS;
    for paragraph in text.split('\n') {
        let mut rest = paragraph.trim_end_matches('\r');
        if !wrap || rest.is_empty() {
            out.push(rest.to_owned());
            continue;
        }
        while !rest.is_empty() {
            let (fit, letters) = fit_prefix(rest, width, guess, measure)?;
            if fit == rest.len() {
                out.push(rest.trim_end().to_owned());
                break;
            }
            guess = letters;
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
            let (mut fit, _) = fit_prefix(line, width - measure(ellipsis)?, FIRST_GUESS, measure)?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_beginning_of_a_text_breaks_as_halving_found_it() {
        let halving = |text: &str, width: f64, measure: &dyn Fn(&str) -> f64| {
            use unicode_segmentation::UnicodeSegmentation;
            let ends: Vec<_> = text.grapheme_indices(true).map(|(at, g)| at + g.len()).collect();
            (0..=ends.len()).rev().find(|&n| n == 0 || measure(&text[..ends[n - 1]]) <= width).map_or(0, |n| if n == 0 { 0 } else { ends[n - 1] })
        };
        let wide = |c: char| if c == 'i' { 0.2 } else if c == 'W' { 1.7 } else if c.is_ascii() { 0.6 } else { 1. };
        let measure = |text: &str| text.chars().map(wide).sum::<f64>();
        let text = "iiiiiiiiiiWWWWWWWW 中文字 iiiWiWiWiiiii 一二三四五六七八九十 WWWWiiiiiiiiiiiiiiiiiii";
        for at in text.char_indices().map(|(at, _)| at) {
            for width in [0.1, 1., 3.3, 7., 12.5, 60.] {
                for guess in [0, 1, 8, 99] {
                    assert_eq!(fit_prefix(&text[at..], width, guess, &mut |t: &str| Ok(measure(t))).unwrap().0, halving(&text[at..], width, &measure));
                }
            }
        }
    }
}
