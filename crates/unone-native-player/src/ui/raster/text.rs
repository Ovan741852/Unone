//! The markup of text leaves, styled and unstyled.
use unone_engine::{UiStyle, UiTextAlign, UiTextOverflow, UiTextWrap, UiVerticalAlign};

use super::{LeafBox, Rasterizer, svg_rgb};
use crate::R;
use crate::ui::text::{Typeface, ellipsize, escape, wrap_lines};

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

/// A styled text as it stands in its content box.
pub(in crate::ui) struct Block {
    pub(in crate::ui) lines: Vec<String>,
    pub(in crate::ui) top: f64,
    pub(in crate::ui) line_height: f64,
    /// The x of every line, and which part of it is there.
    x: f64,
    anchor: &'static str,
}

impl Rasterizer {
    /// Wraps, ellipsizes and aligns a styled text; None when there is nothing to show or no room.
    pub(in crate::ui) fn block(&self, text: &str, style: &UiStyle, leaf: &LeafBox) -> R<Option<Block>> {
        let [_, _, w, h] = leaf.content;
        if text.is_empty() {
            return Ok(None);
        }
        if self.fonts.is_empty() {
            return Err(
                "UI_FONT_UNAVAILABLE: package a licensed font via presentation.ui.fonts".into(),
            );
        }
        if w <= 0. || h <= 0. {
            return Ok(None);
        }
        let face = self.typeface(style, leaf.unit);
        let mut lines = wrap_lines(text, w, style.wrap == Some(UiTextWrap::Word), &mut |value: &str| self.widths.within(self.fonts.options(), value, face, w))?;
        if style.overflow == Some(UiTextOverflow::Ellipsis) {
            ellipsize(&mut lines, w, &mut |value: &str| self.widths.of(self.fonts.options(), value, face))?;
        }
        let line_height = face.size * style.line_height.unwrap_or(1.2);
        let (top, x, anchor) = block_origin(style, leaf.content, lines.len() as f64 * line_height);
        Ok(Some(Block { lines, top, line_height, x, anchor }))
    }

    fn typeface<'a>(&'a self, style: &'a UiStyle, unit: f64) -> Typeface<'a> {
        Typeface {
            family: style.font_family.as_deref().unwrap_or(self.fonts.family()),
            size: style.font_size.unwrap_or(2.) * unit,
            weight: style.font_weight.unwrap_or(400),
            spacing: style.letter_spacing.unwrap_or(0.) * unit,
        }
    }

    /// A styled leaf's text: wrapped, ellipsized and aligned in the content
    /// box, with an optional sharp shadow drawn first.
    pub(super) fn styled_text_markup(&self, svg: &mut String, text: &str, style: &UiStyle, leaf: &LeafBox) -> R<()> {
        let unit = leaf.unit;
        let Some(Block { lines, top, line_height, x: tx, anchor }) = self.block(text, style, leaf)? else { return Ok(()) };
        let Typeface { family, size, weight, spacing } = self.typeface(style, unit);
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
                    svg_rgb(fill),
                    fill[3],
                    escape(line)
                );
            }
        }
        Ok(())
    }

    /// An unstyled leaf's text: white, centred in the whole leaf, sized so
    /// its lines fill the height.
    pub(super) fn plain_text_markup(&self, svg: &mut String, text: &str, leaf: &LeafBox) -> R<()> {
        if text.is_empty() {
            return Ok(());
        }
        if self.fonts.is_empty() {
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
                "<text x='{}' y='{cy}' xml:space='preserve' text-anchor='middle' dominant-baseline='central' font-family='{}' font-size='{size}' fill='white'>{}</text>",
                x + w / 2.,
                escape(self.fonts.family()),
                escape(line)
            );
        }
        Ok(())
    }
}
