//! A variable font's static instance: each kept glyph redrawn at the
//! face's variation as a simple quadratic glyph, and the bounds, maxima and
//! metrics that follow from the redrawn glyphs.

use anyhow::{Result, ensure};
use ttf_parser::{GlyphId, OutlineBuilder};

use super::{Source, be16, component_positions};

/// A glyph redrawn as a simple TrueType glyph.
pub(super) struct Drawn {
    pub(super) data: Vec<u8>,
    /// xMin, yMin, xMax, yMax.
    pub(super) bounds: [i16; 4],
    pub(super) points: usize,
    pub(super) contours: usize,
}

/// Contours as ttf-parser draws them: each on-curve point, each quadratic
/// control point, and the implied on-curve midpoints between two controls.
#[derive(Default)]
struct Contours {
    contours: Vec<Vec<(f32, f32, bool)>>,
    cubic: bool,
}

impl OutlineBuilder for Contours {
    fn move_to(&mut self, x: f32, y: f32) {
        self.contours.push(vec![(x, y, true)]);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        if let Some(contour) = self.contours.last_mut() {
            contour.push((x, y, true));
        }
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        if let Some(contour) = self.contours.last_mut() {
            contour.extend([(x1, y1, false), (x, y, true)]);
        }
    }
    fn curve_to(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32) {
        self.cubic = true;
    }
    fn close(&mut self) {}
}

/// The on-curve flags of a glyph's stored points, contour by contour, with
/// composites expanded in drawing order. `None` when they cannot be read.
pub(super) fn stored_points(source: &Source, gid: usize, depth: usize) -> Option<Vec<Vec<bool>>> {
    let data = source.glyph(gid).ok()?;
    if data.is_empty() {
        return Some(Vec::new());
    }
    let contours = be16(data, 0).ok()? as i16;
    if contours < 0 {
        if depth > 8 {
            return None;
        }
        let mut all = Vec::new();
        for position in component_positions(data).ok()? {
            all.extend(stored_points(source, be16(data, position).ok()? as usize, depth + 1)?);
        }
        return Some(all);
    }
    let ends: Vec<usize> = (0..contours as usize).map(|index| be16(data, 10 + index * 2).map(usize::from)).collect::<Result<_>>().ok()?;
    let total = ends.last().map_or(0, |end| end + 1);
    let mut at = 12 + contours as usize * 2 + be16(data, 10 + contours as usize * 2).ok()? as usize;
    let mut flags = Vec::with_capacity(total);
    while flags.len() < total {
        let flag = *data.get(at)?;
        at += 1;
        let repeat = if flag & 0x08 != 0 {
            at += 1;
            *data.get(at - 1)? as usize
        } else {
            0
        };
        flags.extend(std::iter::repeat_n(flag & 0x01 != 0, repeat + 1));
    }
    flags.truncate(total);
    let mut start = 0;
    Some(
        ends.iter()
            .map(|&end| {
                let contour = flags.get(start..=end).unwrap_or_default().to_vec();
                start = end + 1;
                contour
            })
            .collect(),
    )
}

/// What ttf-parser emits for a contour of stored points with these flags:
/// each entry is a stored point's index (`None` for an implied midpoint) and
/// whether it is on the curve. Mirrors its glyf outline builder.
fn emitted(flags: &[bool]) -> Vec<(Option<usize>, bool)> {
    let mut out = Vec::new();
    let (mut first_on, mut first_off, mut last_off): (Option<Option<usize>>, Option<usize>, Option<usize>) = (None, None, None);
    for (index, &on) in flags.iter().enumerate() {
        if first_on.is_none() {
            if on {
                first_on = Some(Some(index));
                out.push((Some(index), true));
            } else if first_off.is_some() {
                first_on = Some(None);
                last_off = Some(index);
                out.push((None, true));
            } else {
                first_off = Some(index);
            }
        } else {
            match (last_off, on) {
                (Some(control), true) => {
                    last_off = None;
                    out.extend([(Some(control), false), (Some(index), true)]);
                }
                (Some(control), false) => {
                    last_off = Some(index);
                    out.extend([(Some(control), false), (None, true)]);
                }
                (None, true) => out.push((Some(index), true)),
                (None, false) => last_off = Some(index),
            }
        }
    }
    if let (Some(_), Some(last)) = (first_off, last_off) {
        last_off = None;
        out.extend([(Some(last), false), (None, true)]);
    }
    match (first_on, first_off, last_off) {
        (Some(start), Some(control), _) | (Some(start), None, Some(control)) => out.extend([(Some(control), false), (start, true)]),
        (Some(start), None, None) => out.push((start, true)),
        _ => {}
    }
    out
}

/// Redraws a glyph at the face's current variation as a simple glyph without
/// instructions. Given the stored points of the glyph, it writes exactly
/// those points (varied and rounded), so implied midpoints stay implied as
/// the font had them; a contour that does not line up falls back to writing
/// what was drawn. `None` is an empty glyph (a space).
pub(super) fn draw(face: &ttf_parser::Face, glyph: GlyphId, stored: Option<Vec<Vec<bool>>>) -> Result<Option<Drawn>> {
    let mut drawing = Contours::default();
    if face.outline_glyph(glyph, &mut drawing).is_none() {
        return Ok(None);
    }
    ensure!(!drawing.cubic, coded!("UI_FONT_SUBSET_UNSUPPORTED", "glyph {} has cubic curves", glyph.0));
    let stored = stored.filter(|stored| stored.len() == drawing.contours.len());
    let mut contours: Vec<Vec<(i16, i16, bool)>> = Vec::new();
    for (index, contour) in drawing.contours.into_iter().enumerate() {
        let points = match stored.as_ref().and_then(|stored| stored_contour(&contour, &stored[index])) {
            Some(points) => points,
            None => drawn_contour(contour),
        };
        if !points.is_empty() {
            contours.push(points);
        }
    }
    if contours.is_empty() {
        return Ok(None);
    }
    Ok(Some(encode(&contours)))
}

fn round((x, y, on): (f32, f32, bool)) -> (i32, i32, bool) {
    (x.round().clamp(-32768.0, 32767.0) as i32, y.round().clamp(-32768.0, 32767.0) as i32, on)
}

/// The stored points of a contour, varied and rounded, when what was drawn
/// lines up with what the stored flags emit.
fn stored_contour(contour: &[(f32, f32, bool)], flags: &[bool]) -> Option<Vec<(i16, i16, bool)>> {
    let template = emitted(flags);
    if !(template.len() == contour.len() && template.iter().zip(contour).all(|(t, d)| t.1 == d.2)) {
        return None;
    }
    let points: Option<Vec<(i16, i16, bool)>> = (0..flags.len())
        .map(|point| {
            let at = template.iter().position(|t| t.0 == Some(point))?;
            let (x, y, _) = round(contour[at]);
            Some((x as i16, y as i16, flags[point]))
        })
        .collect();
    points.filter(|points| !points.is_empty())
}

/// What was drawn, rounded, without the closing point and the implied
/// midpoints.
fn drawn_contour(mut contour: Vec<(f32, f32, bool)>) -> Vec<(i16, i16, bool)> {
    let same = |a: f32, b: f32| (a - b).abs() < 1e-3;
    // The closing segment ends where the contour began.
    if contour.len() > 1 {
        let (first, last) = (contour[0], contour[contour.len() - 1]);
        if last.2 && same(first.0, last.0) && same(first.1, last.1) {
            contour.pop();
        }
    }
    let rounded: Vec<(i32, i32, bool)> = contour.iter().map(|&point| round(point)).collect();
    // An on-curve point exactly halfway between two control points (after
    // rounding) is implied and need not be written. The first point stays,
    // so the contour starts where it did.
    let count = rounded.len();
    (0..count)
        .filter(|&index| {
            let (x, y, on) = rounded[index];
            let (before, after) = (rounded[(index + count - 1) % count], rounded[(index + 1) % count]);
            index == 0 || !(on && !before.2 && !after.2 && before.0 + after.0 == 2 * x && before.1 + after.1 == 2 * y)
        })
        .map(|index| (rounded[index].0 as i16, rounded[index].1 as i16, rounded[index].2))
        .collect()
}

/// The glyph bytes of these contours: header, end points, no instructions,
/// then flags (short and repeated encodings) and x and y deltas.
fn encode(contours: &[Vec<(i16, i16, bool)>]) -> Drawn {
    let all = || contours.iter().flatten();
    let bounds = [
        all().map(|p| p.0).min().unwrap(),
        all().map(|p| p.1).min().unwrap(),
        all().map(|p| p.0).max().unwrap(),
        all().map(|p| p.1).max().unwrap(),
    ];
    let mut data = Vec::new();
    data.extend_from_slice(&(contours.len() as i16).to_be_bytes());
    for value in bounds {
        data.extend_from_slice(&value.to_be_bytes());
    }
    let mut end = 0usize;
    for contour in contours {
        end += contour.len();
        data.extend_from_slice(&((end - 1) as u16).to_be_bytes());
    }
    data.extend_from_slice(&0u16.to_be_bytes());
    // Flags with short and repeated encodings, then x and y deltas.
    let (mut flags, mut xs, mut ys) = (Vec::new(), Vec::new(), Vec::new());
    let (mut x, mut y) = (0i32, 0i32);
    for &(px, py, on) in all() {
        let mut flag = u8::from(on);
        for (delta, short, same_or_positive, out) in [(i32::from(px) - x, 0x02, 0x10, &mut xs), (i32::from(py) - y, 0x04, 0x20, &mut ys)] {
            if delta == 0 {
                flag |= same_or_positive;
            } else if delta.abs() <= 255 {
                flag |= short | if delta > 0 { same_or_positive } else { 0 };
                out.push(delta.unsigned_abs() as u8);
            } else {
                out.extend_from_slice(&(delta as i16).to_be_bytes());
            }
        }
        (x, y) = (i32::from(px), i32::from(py));
        flags.push(flag);
    }
    let mut index = 0;
    while index < flags.len() {
        let run = flags[index..].iter().take(256).take_while(|&&flag| flag == flags[index]).count();
        if run > 1 {
            data.extend_from_slice(&[flags[index] | 0x08, (run - 1) as u8]);
        } else {
            data.push(flags[index]);
        }
        index += run;
    }
    data.extend_from_slice(&xs);
    data.extend_from_slice(&ys);
    Drawn { data, bounds, points: end, contours: contours.len() }
}

/// The redrawn glyphs' bounds in head and their maxima in maxp; an instance
/// has no composites or glyph instructions.
pub(super) fn write_maxima(head: &mut [u8], maxp: &mut [u8], drawn: &[Option<Drawn>]) {
    let boxes: Vec<[i16; 4]> = drawn.iter().flatten().map(|drawn| drawn.bounds).collect();
    if !boxes.is_empty() {
        let bounds = [
            boxes.iter().map(|b| b[0]).min(),
            boxes.iter().map(|b| b[1]).min(),
            boxes.iter().map(|b| b[2]).max(),
            boxes.iter().map(|b| b[3]).max(),
        ];
        for (index, value) in bounds.into_iter().flatten().enumerate() {
            head[36 + index * 2..38 + index * 2].copy_from_slice(&value.to_be_bytes());
        }
    }
    if maxp.len() >= 32 {
        let points = drawn.iter().flatten().map(|drawn| drawn.points).max().unwrap_or(0);
        let contours = drawn.iter().flatten().map(|drawn| drawn.contours).max().unwrap_or(0);
        for (at, value) in [(6, points), (8, contours), (10, 0), (12, 0), (28, 0), (30, 0)] {
            maxp[at..at + 2].copy_from_slice(&(value.min(0xFFFF) as u16).to_be_bytes());
        }
    }
}

/// An instance's advances (HVAR/VVAR or the phantom points) and side
/// bearings (from the redrawn boxes).
pub(super) fn instance_metrics(
    source: &Source,
    face: &ttf_parser::Face,
    order: &[u16],
    drawn: &[Option<Drawn>],
    horizontal: &mut [(u16, u16)],
    mut vertical: Option<&mut [(u16, u16)]>,
) -> Result<()> {
    for (index, (&old, drawn)) in order.iter().zip(drawn).enumerate() {
        let advance = face.glyph_hor_advance(GlyphId(old)).unwrap_or(horizontal[index].0);
        horizontal[index] = (advance, drawn.as_ref().map_or(0, |drawn| drawn.bounds[0] as u16));
        if let Some(values) = vertical.as_deref_mut() {
            // Keep each glyph's vertical origin (top of its box plus the top bearing).
            let original = source.glyph(old as usize)?;
            let side = match (drawn, original.len() >= 10) {
                (Some(drawn), true) => {
                    ((be16(original, 8)? as i16 as i32 + values[index].1 as i16 as i32) - drawn.bounds[3] as i32) as i16 as u16
                }
                _ => values[index].1,
            };
            values[index] = (face.glyph_ver_advance(GlyphId(old)).unwrap_or(values[index].0), side);
        }
    }
    Ok(())
}
