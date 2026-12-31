//! The letters of a leaf that is only words: which they are and where each stands, and how one is painted.
use std::sync::Arc;

use resvg::{tiny_skia::{self, FillRule, Mask, Transform}, usvg};
use skrifa::{MetadataProvider, instance::Size, outline::{DrawSettings, OutlinePen}};

use super::{super::looks::{Live, at_full_strength}, LeafBox, Rasterizer};
use crate::R;

/// A letter is painted at the nearest of so many places within a pixel, each way, as browsers do across: words that
/// moved by a part of a pixel, such as a centred line with a letter more, find most of their letters painted.
const PLACES: f32 = 4.;

/// How a variable font is set: each axis and its value's bits. A font without the axis takes no notice.
type Axes = Arc<[([u8; 4], u32)]>;

/// What the pixels of a letter depend on.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(in crate::ui) struct Letter {
    font: usvg::fontdb::ID,
    glyph: u32,
    scale: [u32; 2],
    axes: Axes,
    /// Where in a pixel it stands, in `PLACES`.
    place: [u16; 2],
}

/// A letter of a leaf, and the pixel of the leaf's window it stands at.
pub(in crate::ui) struct Standing {
    pub(in crate::ui) letter: Letter,
    pub(in crate::ui) at: [i32; 2],
    pub(in crate::ui) colour: [f32; 4],
    /// Part of the words' shadow.
    pub(in crate::ui) shadow: bool,
}

/// How much of each pixel a letter covers; `corner` is its first pixel as seen from where it stands.
pub(in crate::ui) struct Cover {
    pub(in crate::ui) corner: [i32; 2],
    pub(in crate::ui) size: [u32; 2],
    pub(in crate::ui) pixels: Vec<u8>,
}

impl Rasterizer {
    /// The letters of a leaf of bare words, in the order they are drawn. None when some are more than outlines in one
    /// colour, such as emoji.
    pub(in crate::ui) fn letters(&self, leaf: &Live, surface: [u32; 2]) -> R<Option<Vec<Standing>>> {
        let (node, _) = at_full_strength(leaf.node);
        let mut words = String::new();
        self.content_markup(&mut words, leaf.index, &node, &LeafBox::new(leaf.index, &node, surface[0], surface[1]), surface[0], surface[1])?;
        let tree = self.read(&words, leaf.origin, leaf.size)?;
        let mut texts = Vec::new();
        texts_of(tree.root(), &mut texts);
        let shadows = if node.style().is_some_and(|style| style.text_shadow.is_some()) { texts.len() / 2 } else { 0 };
        let mut letters = Vec::new();
        let plain = texts.into_iter().enumerate().all(|(at, text)| stand(text, at < shadows, &mut letters).is_some());
        Ok(plain.then_some(letters))
    }

    /// Paints a letter; None when its font cannot be read. A blank covers nothing.
    pub(in crate::ui) fn paint_letter(&self, letter: &Letter) -> Option<Cover> {
        let outline = self.fonts.options().fontdb.with_face_data(letter.font, |data, face| {
            let font = skrifa::FontRef::from_index(data, face).ok()?;
            let set = font.axes().location(letter.axes.iter().map(|(axis, value)| (skrifa::Tag::new(axis), f32::from_bits(*value))));
            let mut pen = Pen::default();
            if let Some(glyph) = font.outline_glyphs().get(skrifa::GlyphId::new(letter.glyph)) {
                glyph.draw(DrawSettings::unhinted(Size::unscaled(), &set), &mut pen).ok()?;
            }
            Some(pen.0.finish())
        })??;
        Some(outline.and_then(|outline| cover(&outline, letter)).unwrap_or(Cover { corner: [0; 2], size: [0; 2], pixels: Vec::new() }))
    }
}

fn texts_of<'a>(group: &'a usvg::Group, texts: &mut Vec<&'a usvg::Text>) {
    for node in group.children() {
        match node {
            usvg::Node::Group(group) => texts_of(group, texts),
            usvg::Node::Text(text) => texts.push(text),
            _ => {}
        }
    }
}

/// Adds the letters of one text; None when it is not plain.
fn stand(text: &usvg::Text, shadow: bool, letters: &mut Vec<Standing>) -> Option<()> {
    // Letters that are pictures come out as groups.
    if text.flattened().children().iter().any(|node| !matches!(node, usvg::Node::Path(_))) { return None; }
    for span in text.layouted() {
        let fill = span.fill.as_ref()?;
        let usvg::Paint::Color(colour) = fill.paint() else { return None };
        let colour = [colour.red, colour.green, colour.blue].map(|part| f32::from(part) / 255.);
        let axes = axes(span);
        for glyph in &span.positioned_glyphs {
            let stand = text.abs_transform().pre_concat(glyph.outline_transform());
            let [(x, across), (y, down)] = [stand.tx, stand.ty].map(whole_and_part);
            let letter = Letter { font: glyph.font, glyph: glyph.id.0, scale: [stand.sx.to_bits(), stand.sy.to_bits()], axes: axes.clone(), place: [across, down] };
            letters.push(Standing { letter, at: [x, y], colour: [colour[0], colour[1], colour[2], fill.opacity().get()], shadow });
        }
    }
    Some(())
}

/// The settings the words are laid out with; the optical size follows the letters' unless the text names one.
fn axes(span: &usvg::layout::Span) -> Axes {
    let named = span.variations.iter().map(|axis| (axis.tag, axis.value.to_bits()));
    let optical = span.font_optical_sizing == usvg::FontOpticalSizing::Auto && span.variations.iter().all(|axis| &axis.tag != b"opsz");
    named.chain(optical.then(|| (*b"opsz", span.font_size.get().to_bits()))).collect()
}

/// The pixel something stands at, and where in it, in `PLACES`.
fn whole_and_part(at: f32) -> (i32, u16) {
    let at = (at * PLACES).round() as i32;
    (at.div_euclid(PLACES as i32), at.rem_euclid(PLACES as i32) as u16)
}

fn cover(outline: &tiny_skia::Path, letter: &Letter) -> Option<Cover> {
    let [sx, sy] = letter.scale.map(f32::from_bits);
    let [across, down] = letter.place.map(|place| f32::from(place) / PLACES);
    let bounds = outline.bounds().transform(Transform::from_row(sx, 0., 0., sy, across, down))?;
    let corner = [bounds.left().floor(), bounds.top().floor()];
    let size = [bounds.right().ceil() - corner[0], bounds.bottom().ceil() - corner[1]].map(|side| side as u32);
    let mut mask = Mask::new(size[0], size[1])?;
    mask.fill_path(outline, FillRule::Winding, true, Transform::from_row(sx, 0., 0., sy, across - corner[0], down - corner[1]));
    Some(Cover { corner: corner.map(|side| side as i32), size, pixels: mask.take() })
}

#[derive(Default)]
struct Pen(tiny_skia::PathBuilder);

impl OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) { self.0.move_to(x, y); }
    fn line_to(&mut self, x: f32, y: f32) { self.0.line_to(x, y); }
    fn quad_to(&mut self, ax: f32, ay: f32, x: f32, y: f32) { self.0.quad_to(ax, ay, x, y); }
    fn curve_to(&mut self, ax: f32, ay: f32, bx: f32, by: f32, x: f32, y: f32) { self.0.cubic_to(ax, ay, bx, by, x, y); }
    fn close(&mut self) { self.0.close(); }
}
