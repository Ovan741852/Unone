//! Cuts a TrueType-outline (`glyf`) font down to the glyphs a set of
//! characters needs. Export tooling, not an engine capability.
//!
//! Glyphs are renumbered in character order (.notdef first, composite parts
//! after the glyphs that use them); `cmap`, `glyf`/`loca`, `hmtx`/`hhea`,
//! `vmtx`/`vhea`, `maxp` and `post` (version 3, no glyph names) are rebuilt.
//! `name` (copyright and license), `OS/2`, the hinting programs, `gasp`,
//! `meta` and `STAT` are kept. Every other table refers to old glyph numbers
//! or to outlines this subsetter does not rewrite; it is dropped and reported,
//! most notably the OpenType layout tables (GSUB, GPOS, GDEF, kern). Callers
//! must refuse text that cannot render without them.
//!
//! A variable TrueType font becomes a static instance: its `wght` axis is set
//! to the face's weight (other axes stay at their defaults), every kept glyph
//! is redrawn from the varied outline as a simple quadratic glyph (composites
//! flattened, glyph instructions not kept), advances follow HVAR/VVAR or the
//! phantom points, and the variation tables are dropped.
//!
//! CFF outlines, collections and color glyphs are refused with
//! `UI_FONT_SUBSET_UNSUPPORTED` rather than written incompletely.

use anyhow::{Context, Result, anyhow, bail, ensure};
use std::borrow::Cow;
use std::collections::BTreeSet;
use ttf_parser::GlyphId;

mod instance;
mod write;

use instance::{Drawn, draw, instance_metrics, stored_points, write_maxima};
use write::{assemble, cmap};

pub(crate) struct Subset {
    pub bytes: Vec<u8>,
    pub glyphs: usize,
    pub original_glyphs: usize,
    /// Requested characters the font has, now mapped by the subset.
    pub characters: usize,
    pub dropped_tables: Vec<String>,
}

/// Tables copied unchanged: they never refer to glyph numbers.
const COPIED_UNCHANGED: [&[u8; 4]; 7] = [b"cvt ", b"fpgm", b"prep", b"gasp", b"name", b"meta", b"STAT"];

/// The characters a TrueType or OpenType font maps to a real glyph, from all
/// of its Unicode cmap subtables.
pub(crate) fn coverage(font: &[u8]) -> Result<BTreeSet<char>> {
    let face =
        ttf_parser::Face::parse(font, 0).map_err(|error| anyhow!(coded!("UI_FONT_INVALID", "the font cannot be parsed: {error}")))?;
    let mut chars = BTreeSet::new();
    for subtable in face.tables().cmap.into_iter().flat_map(|cmap| cmap.subtables) {
        if !subtable.is_unicode() {
            continue;
        }
        subtable.codepoints(|codepoint| {
            if subtable.glyph_index(codepoint).is_some_and(|glyph| glyph.0 != 0)
                && let Some(ch) = char::from_u32(codepoint)
            {
                chars.insert(ch);
            }
        });
    }
    Ok(chars)
}

/// Whether the font has a table with this tag (any outline format).
pub(crate) fn has_table(font: &[u8], tag: &[u8; 4]) -> bool {
    directory(font).is_ok_and(|tables| tables.iter().any(|(t, _)| t == tag))
}

/// Whether the font varies; its subsets are static instances, one per weight.
pub(crate) fn is_variable(font: &[u8]) -> bool {
    has_table(font, b"fvar")
}

/// Cuts the font down to `wanted`. A variable font becomes a static instance
/// at `weight`; a static font ignores it.
pub(crate) fn subset(font: &[u8], wanted: &BTreeSet<char>, weight: u16) -> Result<Subset> {
    let source = Source::read(font)?;
    let face = drawing_face(font, source.variable, weight)?;
    let selection = Selection::new(&source, &face, wanted)?;
    let drawn: Vec<Option<Drawn>> = if source.variable {
        selection.order.iter().map(|&old| draw(&face, GlyphId(old), stored_points(&source, old as usize, 0))).collect::<Result<_>>()?
    } else {
        Vec::new()
    };
    let outlines = Outlines::write(&source, &selection, &drawn)?;
    let mut out = metric_tables(&source, &face, &selection, &drawn, outlines.short_loca)?;
    out.push((*b"loca", outlines.loca));
    out.push((*b"glyf", outlines.glyf));
    out.push((*b"cmap", cmap(&selection.mapping)?));
    out.extend(carried_tables(&source, &selection.mapping, weight)?);
    let written: BTreeSet<[u8; 4]> = out.iter().map(|(tag, _)| *tag).collect();
    let dropped_tables = source.tables.iter().filter(|(tag, _)| !written.contains(tag)).map(|(tag, _)| tag_name(tag)).collect();
    let bytes = assemble(out);
    verify(&bytes, &selection)?;
    Ok(Subset {
        bytes,
        glyphs: selection.order.len(),
        original_glyphs: source.num_glyphs,
        characters: selection.mapping.len(),
        dropped_tables,
    })
}

/// The font being cut: its tables, checked to be ones subsetting supports.
struct Source<'a> {
    tables: Vec<([u8; 4], &'a [u8])>,
    head: &'a [u8],
    maxp: &'a [u8],
    hhea: &'a [u8],
    hmtx: &'a [u8],
    loca: &'a [u8],
    glyf: &'a [u8],
    long_loca: bool,
    num_glyphs: usize,
    variable: bool,
}

impl<'a> Source<'a> {
    fn read(font: &'a [u8]) -> Result<Self> {
        let tables = directory(font)?;
        let get = |tag: &[u8; 4]| tables.iter().find(|(t, _)| t == tag).map(|(_, data)| *data);
        let need = |tag: &[u8; 4]| get(tag).with_context(|| coded!("UI_FONT_INVALID", "the font has no {} table", tag_name(tag)));
        for (tag, what) in [
            (b"CFF ", "CFF outlines"),
            (b"CFF2", "CFF2 outlines"),
            (b"COLR", "color glyphs"),
            (b"sbix", "color bitmap glyphs"),
            (b"CBDT", "color bitmap glyphs"),
            (b"SVG ", "SVG glyphs"),
        ] {
            ensure!(
                get(tag).is_none(),
                coded!(
                    "UI_FONT_SUBSET_UNSUPPORTED",
                    "the font has {what}, which subsetting does not support; set \"subset\": false for this face or package a TrueType (glyf) face"
                )
            );
        }
        let variable = get(b"fvar").is_some();
        if let Some(os2) = get(b"OS/2") {
            let fs_type = be16(os2, 8)?;
            ensure!(
                fs_type & 0x0100 == 0,
                coded!("UI_FONT_SUBSET_FORBIDDEN", "the font's OS/2 fsType forbids subsetting; set \"subset\": false for this face")
            );
            ensure!(
                fs_type & 0x0200 == 0,
                coded!(
                    "UI_FONT_SUBSET_FORBIDDEN",
                    "the font's OS/2 fsType allows bitmap embedding only; set \"subset\": false for this face"
                )
            );
        }
        let head = need(b"head")?;
        ensure!(head.len() >= 54, coded!("UI_FONT_INVALID", "head table is truncated"));
        let maxp = need(b"maxp")?;
        let num_glyphs = be16(maxp, 4)? as usize;
        ensure!(num_glyphs > 0, coded!("UI_FONT_INVALID", "the font has no glyphs"));
        let hhea = need(b"hhea")?;
        let hmtx = need(b"hmtx")?;
        let loca = need(b"loca")?;
        let glyf = need(b"glyf")?;
        let long_loca = be16(head, 50)? != 0;
        Ok(Self { tables, head, maxp, hhea, hmtx, loca, glyf, long_loca, num_glyphs, variable })
    }

    fn table(&self, tag: &[u8; 4]) -> Option<&'a [u8]> {
        self.tables.iter().find(|(t, _)| t == tag).map(|(_, data)| *data)
    }

    /// Glyph `gid`'s bytes in glyf.
    fn glyph(&self, gid: usize) -> Result<&'a [u8]> {
        let (start, end) = if self.long_loca {
            (be32(self.loca, gid * 4)? as usize, be32(self.loca, gid * 4 + 4)? as usize)
        } else {
            (be16(self.loca, gid * 2)? as usize * 2, be16(self.loca, gid * 2 + 2)? as usize * 2)
        };
        ensure!(start <= end && end <= self.glyf.len(), coded!("UI_FONT_INVALID", "loca points outside glyf for glyph {gid}"));
        Ok(&self.glyf[start..end])
    }
}

/// The face the glyphs are drawn from: a variable font set to `weight` on
/// its wght axis.
fn drawing_face(font: &[u8], variable: bool, weight: u16) -> Result<ttf_parser::Face<'_>> {
    let mut face =
        ttf_parser::Face::parse(font, 0).map_err(|error| anyhow!(coded!("UI_FONT_INVALID", "the font cannot be parsed: {error}")))?;
    if variable {
        let wght = ttf_parser::Tag::from_bytes(b"wght");
        if let Some(axis) = face.variation_axes().into_iter().find(|axis| axis.tag == wght) {
            let value = f32::from(weight);
            ensure!(
                (axis.min_value..=axis.max_value).contains(&value),
                coded!(
                    "UI_FONT_SUBSET_WEIGHT_OUT_OF_RANGE",
                    "weight {weight} lies outside the font's wght axis ({}..{}); declare a weight the font covers",
                    axis.min_value,
                    axis.max_value
                )
            );
            face.set_variation(wght, value).with_context(|| coded!("UI_FONT_INVALID", "the variation axes cannot be set"))?;
        }
    }
    Ok(face)
}

/// The glyphs a subset keeps, renumbered, and the characters it maps.
struct Selection {
    /// Each old glyph's new number; u16::MAX for one not kept.
    new_id: Vec<u16>,
    /// The kept glyphs' old numbers, in new order.
    order: Vec<u16>,
    /// (character, new glyph), sorted.
    mapping: Vec<(u32, u16)>,
}

impl Selection {
    /// .notdef, then the glyphs of `wanted` in character order, then (for a
    /// static font) the parts of composites.
    fn new(source: &Source, face: &ttf_parser::Face, wanted: &BTreeSet<char>) -> Result<Self> {
        let mut selection = Self { new_id: vec![u16::MAX; source.num_glyphs], order: Vec::new(), mapping: Vec::new() };
        selection.add(0)?;
        let mut mapping = Vec::new();
        for &ch in wanted {
            // U+FFFF ends every format 4 table and is a noncharacter.
            if ch as u32 == 0xFFFF {
                continue;
            }
            if let Some(glyph) = face.glyph_index(ch).filter(|glyph| glyph.0 != 0) {
                mapping.push((ch as u32, glyph.0));
            }
        }
        let mapping: Vec<(u32, u16)> =
            mapping.into_iter().map(|(cp, old)| selection.add(old).map(|new| (cp, new))).collect::<Result<_>>()?;
        selection.mapping = mapping;
        // Composite glyphs pull in their components, transitively. An instance
        // draws composites flattened, so it needs no components.
        let mut next = 0;
        while next < selection.order.len() && !source.variable {
            let data = source.glyph(selection.order[next] as usize)?;
            for position in component_positions(data)? {
                selection.add(be16(data, position)?)?;
            }
            next += 1;
        }
        selection.mapping.sort_unstable();
        Ok(selection)
    }

    /// Keeps glyph `gid`, numbering it next if it is new; returns its number.
    fn add(&mut self, gid: u16) -> Result<u16> {
        ensure!((gid as usize) < self.new_id.len(), coded!("UI_FONT_INVALID", "glyph {gid} is out of range"));
        if self.new_id[gid as usize] == u16::MAX {
            self.new_id[gid as usize] = self.order.len() as u16;
            self.order.push(gid);
        }
        Ok(self.new_id[gid as usize])
    }
}

/// The kept glyphs' glyf and loca tables.
struct Outlines {
    glyf: Vec<u8>,
    loca: Vec<u8>,
    short_loca: bool,
}

impl Outlines {
    /// Each kept glyph (an instance's redrawn one) with its composite parts
    /// renumbered, 4-byte aligned.
    fn write(source: &Source, selection: &Selection, drawn: &[Option<Drawn>]) -> Result<Self> {
        let mut glyf_out = Vec::new();
        let mut offsets = Vec::with_capacity(selection.order.len() + 1);
        for (index, &old) in selection.order.iter().enumerate() {
            offsets.push(glyf_out.len());
            let data: Cow<[u8]> = if source.variable {
                drawn[index].as_ref().map_or(Cow::Borrowed(&[][..]), |drawn| Cow::Borrowed(drawn.data.as_slice()))
            } else {
                Cow::Borrowed(source.glyph(old as usize)?)
            };
            let start = glyf_out.len();
            glyf_out.extend_from_slice(&data);
            for position in component_positions(&data)? {
                let renumbered = selection.new_id[be16(&data, position)? as usize];
                glyf_out[start + position..start + position + 2].copy_from_slice(&renumbered.to_be_bytes());
            }
            while glyf_out.len() % 4 != 0 {
                glyf_out.push(0);
            }
        }
        offsets.push(glyf_out.len());
        let short_loca = glyf_out.len() / 2 <= 0xFFFF;
        let mut loca_out = Vec::with_capacity(offsets.len() * if short_loca { 2 } else { 4 });
        for offset in offsets {
            if short_loca {
                loca_out.extend_from_slice(&((offset / 2) as u16).to_be_bytes());
            } else {
                loca_out.extend_from_slice(&(offset as u32).to_be_bytes());
            }
        }
        Ok(Self { glyf: glyf_out, loca: loca_out, short_loca })
    }
}

/// head, maxp and the metrics tables for the kept glyphs. An instance takes
/// its bounds, maxima and metrics from the redrawn glyphs.
fn metric_tables(
    source: &Source,
    face: &ttf_parser::Face,
    selection: &Selection,
    drawn: &[Option<Drawn>],
    short_loca: bool,
) -> Result<Vec<([u8; 4], Vec<u8>)>> {
    let mut head_out = source.head.to_vec();
    head_out[8..12].copy_from_slice(&[0; 4]);
    head_out[50..52].copy_from_slice(&(u16::from(!short_loca)).to_be_bytes());
    let mut maxp_out = source.maxp.to_vec();
    maxp_out[4..6].copy_from_slice(&(selection.order.len() as u16).to_be_bytes());
    let mut horizontal = read_metrics(source.hhea, source.hmtx, source.num_glyphs, &selection.order)
        .with_context(|| coded!("UI_FONT_INVALID", "horizontal metrics"))?;
    let mut vertical = match (source.table(b"vhea"), source.table(b"vmtx")) {
        (Some(vhea), Some(vmtx)) => Some((
            vhea,
            read_metrics(vhea, vmtx, source.num_glyphs, &selection.order).with_context(|| coded!("UI_FONT_INVALID", "vertical metrics"))?,
        )),
        _ => None,
    };
    if source.variable {
        write_maxima(&mut head_out, &mut maxp_out, drawn);
        instance_metrics(
            source,
            face,
            &selection.order,
            drawn,
            &mut horizontal,
            vertical.as_mut().map(|(_, values)| values.as_mut_slice()),
        )?;
    }
    let mut out = vec![(*b"head", head_out), (*b"maxp", maxp_out)];
    let (hhea_out, hmtx_out) = write_metrics(source.hhea, &horizontal);
    out.push((*b"hhea", hhea_out));
    out.push((*b"hmtx", hmtx_out));
    if let Some((vhea, values)) = vertical {
        let (vhea_out, vmtx_out) = write_metrics(vhea, &values);
        out.push((*b"vhea", vhea_out));
        out.push((*b"vmtx", vmtx_out));
    }
    Ok(out)
}

/// post without glyph names, OS/2 with the new character range (and an
/// instance's weight), and the tables kept unchanged.
fn carried_tables(source: &Source, mapping: &[(u32, u16)], weight: u16) -> Result<Vec<([u8; 4], Vec<u8>)>> {
    let mut out = Vec::new();
    if let Some(post) = source.table(b"post") {
        ensure!(post.len() >= 32, coded!("UI_FONT_INVALID", "post table is truncated"));
        let mut post_out = post[..32].to_vec();
        post_out[0..4].copy_from_slice(&0x0003_0000u32.to_be_bytes());
        out.push((*b"post", post_out));
    }
    if let Some(os2) = source.table(b"OS/2") {
        let mut os2_out = os2.to_vec();
        if os2_out.len() >= 68
            && let (Some(first), Some(last)) = (mapping.first(), mapping.last())
        {
            os2_out[64..66].copy_from_slice(&(first.0.min(0xFFFF) as u16).to_be_bytes());
            os2_out[66..68].copy_from_slice(&(last.0.min(0xFFFF) as u16).to_be_bytes());
        }
        if source.variable && os2_out.len() >= 6 {
            os2_out[4..6].copy_from_slice(&weight.to_be_bytes());
        }
        out.push((*b"OS/2", os2_out));
    }
    for tag in COPIED_UNCHANGED {
        // STAT describes the axes an instance no longer has.
        if source.variable && tag == b"STAT" {
            continue;
        }
        if let Some(data) = source.table(tag) {
            out.push((*tag, data.to_vec()));
        }
    }
    Ok(out)
}

/// The subset must parse and map every kept character to its new glyph.
fn verify(bytes: &[u8], selection: &Selection) -> Result<()> {
    let check = ttf_parser::Face::parse(bytes, 0)
        .map_err(|error| anyhow!(coded!("UI_FONT_SUBSET_FAILED", "the subset does not parse: {error}")))?;
    ensure!(check.number_of_glyphs() as usize == selection.order.len(), coded!("UI_FONT_SUBSET_FAILED", "glyph count mismatch"));
    for &(codepoint, glyph) in &selection.mapping {
        let ch = char::from_u32(codepoint).expect("mapped from a char");
        ensure!(check.glyph_index(ch).map(|g| g.0) == Some(glyph), coded!("UI_FONT_SUBSET_FAILED", "U+{codepoint:04X} lost its glyph"));
    }
    Ok(())
}

fn tag_name(tag: &[u8; 4]) -> String {
    String::from_utf8_lossy(tag).trim_end().to_string()
}

fn be16(data: &[u8], at: usize) -> Result<u16> {
    data.get(at..at + 2).map(|b| u16::from_be_bytes([b[0], b[1]])).with_context(|| coded!("UI_FONT_INVALID", "table is truncated"))
}

fn be32(data: &[u8], at: usize) -> Result<u32> {
    data.get(at..at + 4)
        .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
        .with_context(|| coded!("UI_FONT_INVALID", "table is truncated"))
}

/// The table directory of a single TrueType font.
fn directory(font: &[u8]) -> Result<Vec<([u8; 4], &[u8])>> {
    match font.get(0..4) {
        Some([0, 1, 0, 0]) | Some(b"true") => {}
        Some(b"OTTO") => bail!(coded!(
            "UI_FONT_SUBSET_UNSUPPORTED",
            "the font has CFF outlines (OTF), which subsetting does not support; set \"subset\": false for this face or package a TrueType (glyf) face"
        )),
        Some(b"ttcf") => bail!(coded!("UI_FONT_SUBSET_UNSUPPORTED", "font collections cannot be packaged; package one face")),
        _ => bail!(coded!("UI_FONT_INVALID", "not a TrueType or OpenType font")),
    }
    let count = be16(font, 4)? as usize;
    (0..count)
        .map(|index| {
            let record = 12 + index * 16;
            let tag: [u8; 4] =
                font.get(record..record + 4).with_context(|| coded!("UI_FONT_INVALID", "table directory is truncated"))?.try_into()?;
            let offset = be32(font, record + 8)? as usize;
            let length = be32(font, record + 12)? as usize;
            let data = font
                .get(offset..offset.checked_add(length).with_context(|| coded!("UI_FONT_INVALID"))?)
                .with_context(|| coded!("UI_FONT_INVALID", "table {} lies outside the file", tag_name(&tag)))?;
            Ok((tag, data))
        })
        .collect()
}

/// Byte offsets of the component glyph numbers in a composite glyph.
fn component_positions(glyph: &[u8]) -> Result<Vec<usize>> {
    if glyph.len() < 10 || (be16(glyph, 0)? as i16) >= 0 {
        return Ok(Vec::new());
    }
    let mut positions = Vec::new();
    let mut at = 10;
    loop {
        let flags = be16(glyph, at)?;
        be16(glyph, at + 2)?;
        positions.push(at + 2);
        at += 4 + if flags & 0x0001 != 0 { 4 } else { 2 };
        at += if flags & 0x0008 != 0 {
            2
        } else if flags & 0x0040 != 0 {
            4
        } else if flags & 0x0080 != 0 {
            8
        } else {
            0
        };
        if flags & 0x0020 == 0 {
            break;
        }
    }
    Ok(positions)
}

/// The (advance, side bearing) of each glyph in `order` from `hhea`+`hmtx`
/// (or `vhea`+`vmtx`, same layout).
fn read_metrics(header: &[u8], table: &[u8], num_glyphs: usize, order: &[u16]) -> Result<Vec<(u16, u16)>> {
    ensure!(header.len() >= 36, "header is truncated");
    let long = (be16(header, 34)? as usize).min(num_glyphs);
    ensure!(long >= 1, "no long metrics");
    let metric = |gid: usize| -> Result<(u16, u16)> {
        if gid < long {
            Ok((be16(table, gid * 4)?, be16(table, gid * 4 + 2)?))
        } else {
            Ok((be16(table, (long - 1) * 4)?, be16(table, long * 4 + (gid - long) * 2)?))
        }
    };
    order.iter().map(|&gid| metric(gid as usize)).collect()
}

/// Rebuilds the header and metrics table, writing one long metric per glyph
/// until the trailing advances repeat.
fn write_metrics(header: &[u8], values: &[(u16, u16)]) -> (Vec<u8>, Vec<u8>) {
    let last = values.last().expect("subset keeps .notdef").0;
    let repeated = values.iter().rev().take_while(|(advance, _)| *advance == last).count();
    let long_out = values.len() - repeated + 1;
    let mut header_out = header.to_vec();
    header_out[34..36].copy_from_slice(&(long_out as u16).to_be_bytes());
    let widest = values.iter().map(|(advance, _)| *advance).max().unwrap_or(0);
    header_out[10..12].copy_from_slice(&widest.to_be_bytes());
    let mut table_out = Vec::with_capacity(long_out * 4 + (values.len() - long_out) * 2);
    for (index, (advance, side)) in values.iter().enumerate() {
        if index < long_out {
            table_out.extend_from_slice(&advance.to_be_bytes());
        }
        table_out.extend_from_slice(&side.to_be_bytes());
    }
    (header_out, table_out)
}

/// A small TrueType font built in code for tests: simple and composite
/// glyphs, a character beyond the BMP and a glyph no character maps.
#[cfg(test)]
pub(crate) mod fixture {
    #[derive(Default)]
    pub(crate) struct Options {
        pub fs_type: u16,
        /// Arabic alef, so layout-dependent text can be tested.
        pub arabic: bool,
        /// A wght axis (100..900, default 400): at 900 'A' raises its apex by
        /// 100 units and widens its advance by 40.
        pub variable: bool,
        pub extra_tables: Vec<([u8; 4], Vec<u8>)>,
    }

    /// Characters and the glyph each maps to; glyph 4 ('文') is a composite of
    /// glyphs 3 ('中') and 2 ('Z'), and the last glyph is mapped by nothing.
    pub(crate) const CHARACTERS: [(char, u16); 6] = [('A', 1), ('Z', 2), ('中', 3), ('文', 4), ('字', 5), ('\u{20000}', 6)];

    fn simple(points: &[(i16, i16)]) -> Vec<u8> {
        curved(&points.iter().map(|&(x, y)| (x, y, true)).collect::<Vec<_>>())
    }

    /// One contour; `false` marks a quadratic control point.
    fn curved(points: &[(i16, i16, bool)]) -> Vec<u8> {
        let (xs, ys): (Vec<i16>, Vec<i16>) = points.iter().map(|&(x, y, _)| (x, y)).unzip();
        let mut glyph = Vec::new();
        for value in [1, *xs.iter().min().unwrap(), *ys.iter().min().unwrap(), *xs.iter().max().unwrap(), *ys.iter().max().unwrap()] {
            glyph.extend_from_slice(&value.to_be_bytes());
        }
        glyph.extend_from_slice(&(points.len() as u16 - 1).to_be_bytes());
        glyph.extend_from_slice(&0u16.to_be_bytes());
        glyph.extend(points.iter().map(|&(_, _, on)| u8::from(on)));
        for column in [&xs, &ys] {
            let mut previous = 0i16;
            for &value in column.iter() {
                glyph.extend_from_slice(&(value - previous).to_be_bytes());
                previous = value;
            }
        }
        glyph
    }

    fn composite(parts: &[(u16, i16, i16)]) -> Vec<u8> {
        let mut glyph = Vec::new();
        for value in [-1i16, 0, 0, 700, 700] {
            glyph.extend_from_slice(&value.to_be_bytes());
        }
        for (index, &(component, dx, dy)) in parts.iter().enumerate() {
            let more = if index + 1 < parts.len() { 0x0020 } else { 0 };
            glyph.extend_from_slice(&(0x0001u16 | 0x0002 | more).to_be_bytes());
            glyph.extend_from_slice(&component.to_be_bytes());
            glyph.extend_from_slice(&dx.to_be_bytes());
            glyph.extend_from_slice(&dy.to_be_bytes());
        }
        glyph
    }

    fn fields(values: &[(i64, usize)]) -> Vec<u8> {
        values.iter().flat_map(|&(value, size)| value.to_be_bytes()[8 - size..].to_vec()).collect()
    }

    pub(crate) fn font(options: Options) -> Vec<u8> {
        let mut glyphs = vec![
            simple(&[(50, 0), (50, 700), (450, 700), (450, 0)]),
            simple(&[(0, 0), (250, 700), (500, 0)]),
            simple(&[(10, 0), (10, 100), (490, 600), (490, 700)]),
            simple(&[(100, 100), (100, 600), (600, 600), (600, 100)]),
            composite(&[(3, 0, 0), (2, 50, 20)]),
            // Two control points in a row imply an on-curve point between them.
            curved(&[(20, 20, true), (20, 680, false), (680, 680, false), (680, 20, true)]),
            simple(&[(0, 0), (0, 500), (500, 500), (500, 0), (250, 250)]),
        ];
        let mut characters = CHARACTERS.to_vec();
        if options.arabic {
            characters.push(('\u{0627}', glyphs.len() as u16));
            glyphs.push(simple(&[(200, 0), (200, 700), (260, 700), (260, 0)]));
        }
        glyphs.push(simple(&[(5, 5), (5, 50), (50, 50)]));
        let count = glyphs.len() as i64;
        let mut glyf = Vec::new();
        let mut loca = Vec::new();
        for glyph in &glyphs {
            loca.extend_from_slice(&(glyf.len() as u32).to_be_bytes());
            glyf.extend_from_slice(glyph);
            glyf.resize(glyf.len().div_ceil(4) * 4, 0);
        }
        loca.extend_from_slice(&(glyf.len() as u32).to_be_bytes());
        let mut hmtx = Vec::new();
        for gid in 0..count as u16 {
            hmtx.extend_from_slice(&(500 + gid * 10).to_be_bytes());
            hmtx.extend_from_slice(&gid.to_be_bytes());
        }
        let head = fields(&[
            (0x0001_0000, 4),
            (0x0001_0000, 4),
            (0, 4),
            (0x5F0F_3CF5, 4),
            (0x000B, 2),
            (1000, 2),
            (0, 8),
            (0, 8),
            (0, 2),
            (0, 2),
            (700, 2),
            (700, 2),
            (0, 2),
            (8, 2),
            (2, 2),
            (1, 2),
            (0, 2),
        ]);
        assert_eq!(head.len(), 54);
        let hhea = fields(&[
            (0x0001_0000, 4),
            (880, 2),
            (-120, 2),
            (0, 2),
            (600, 2),
            (0, 2),
            (0, 2),
            (600, 2),
            (1, 2),
            (0, 2),
            (0, 2),
            (0, 2),
            (0, 2),
            (0, 2),
            (0, 2),
            (0, 2),
            (count, 2),
        ]);
        assert_eq!(hhea.len(), 36);
        let maxp = fields(&[
            (0x0001_0000, 4),
            (count, 2),
            (8, 2),
            (1, 2),
            (8, 2),
            (2, 2),
            (2, 2),
            (0, 2),
            (0, 2),
            (0, 2),
            (0, 2),
            (0, 2),
            (0, 2),
            (2, 2),
            (1, 2),
        ]);
        let mut os2 = vec![0u8; 96];
        os2[0..2].copy_from_slice(&4u16.to_be_bytes());
        os2[4..6].copy_from_slice(&400u16.to_be_bytes());
        os2[6..8].copy_from_slice(&5u16.to_be_bytes());
        os2[8..10].copy_from_slice(&options.fs_type.to_be_bytes());
        let mut post = vec![0u8; 32];
        post[0..4].copy_from_slice(&0x0003_0000u32.to_be_bytes());
        let family: Vec<u8> = "Fixture".encode_utf16().flat_map(u16::to_be_bytes).collect();
        let mut name = fields(&[(0, 2), (1, 2), (18, 2), (3, 2), (1, 2), (0x409, 2), (1, 2), (family.len() as i64, 2), (0, 2)]);
        name.extend_from_slice(&family);
        let mut mapping: Vec<(u32, u16)> = characters.iter().map(|&(ch, gid)| (ch as u32, gid)).collect();
        mapping.sort_unstable();
        let mut tables = vec![
            (*b"head", head),
            (*b"hhea", hhea),
            (*b"maxp", maxp),
            (*b"hmtx", hmtx),
            (*b"loca", loca),
            (*b"glyf", glyf),
            (*b"cmap", super::cmap(&mapping).unwrap()),
            (*b"OS/2", os2),
            (*b"post", post),
            (*b"name", name),
        ];
        if options.variable {
            // fvar: one wght axis, 100..900, default 400, named by name ID 256.
            let fvar = fields(&[
                (1, 2),
                (0, 2),
                (16, 2),
                (2, 2),
                (1, 2),
                (20, 2),
                (0, 2),
                (8, 2),
                (i64::from(u32::from_be_bytes(*b"wght")), 4),
                (100 << 16, 4),
                (400 << 16, 4),
                (900 << 16, 4),
                (0, 2),
                (256, 2),
            ]);
            // gvar: glyph 1 ('A': three points, then four phantom points) has one
            // tuple peaking at wght=900 with private "all points" numbers.
            let words = |values: &[i64]| -> Vec<u8> {
                let mut packed = vec![0x40 | (values.len() as u8 - 1)];
                packed.extend(fields(&values.iter().map(|&v| (v, 2)).collect::<Vec<_>>()));
                packed
            };
            let mut serialized = vec![0u8];
            serialized.extend(words(&[0, 0, 0, 0, 40, 0, 0]));
            serialized.extend(words(&[0, 100, 0, 0, 0, 0, 0]));
            let mut variation = fields(&[(1, 2), (10, 2), (serialized.len() as i64, 2), (0xA000, 2), (0x4000, 2)]);
            variation.extend(serialized);
            variation.resize(variation.len().div_ceil(4) * 4, 0);
            let array = 20 + (count as usize + 1) * 4;
            let mut gvar = fields(&[(1, 2), (0, 2), (1, 2), (0, 2), (array as i64, 4), (count, 2), (1, 2), (array as i64, 4)]);
            for gid in 0..=count {
                gvar.extend(fields(&[(if gid >= 2 { variation.len() as i64 } else { 0 }, 4)]));
            }
            gvar.extend(variation);
            tables.extend([(*b"fvar", fvar), (*b"gvar", gvar)]);
        }
        tables.extend(options.extra_tables);
        super::assemble(tables)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ttf_parser::{Face, GlyphId, OutlineBuilder};

    struct Path(Vec<String>);
    impl OutlineBuilder for Path {
        fn move_to(&mut self, x: f32, y: f32) {
            self.0.push(format!("M{x},{y}"));
        }
        fn line_to(&mut self, x: f32, y: f32) {
            self.0.push(format!("L{x},{y}"));
        }
        fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
            self.0.push(format!("Q{x1},{y1},{x},{y}"));
        }
        fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
            self.0.push(format!("C{x1},{y1},{x2},{y2},{x},{y}"));
        }
        fn close(&mut self) {
            self.0.push("Z".into());
        }
    }

    fn drawing(face: &Face, ch: char) -> (Vec<String>, Option<u16>) {
        let glyph = face.glyph_index(ch).unwrap();
        let mut path = Path(Vec::new());
        face.outline_glyph(glyph, &mut path);
        (path.0, face.glyph_hor_advance(glyph))
    }

    #[test]
    fn subset_maps_only_requested_characters_and_draws_them_identically() {
        let original = fixture::font(fixture::Options::default());
        let wanted: BTreeSet<char> = ['A', '文', '\u{20000}', '缺'].into();
        let result = subset(&original, &wanted, 400).unwrap();
        assert_eq!(coverage(&result.bytes).unwrap(), ['A', '文', '\u{20000}'].into(), "only requested characters the font has stay mapped");
        // .notdef, A, 文, U+20000, then 文's components 中 and Z (kept as glyphs, not characters).
        assert_eq!((result.glyphs, result.original_glyphs, result.characters), (6, 8, 3));
        assert!(result.bytes.len() < original.len());
        assert!(result.dropped_tables.is_empty(), "{:?}", result.dropped_tables);
        let (before, after) = (Face::parse(&original, 0).unwrap(), Face::parse(&result.bytes, 0).unwrap());
        for ch in wanted.iter().copied().filter(|ch| *ch != '缺') {
            assert_eq!(drawing(&before, ch), drawing(&after, ch), "{ch} keeps its outline and advance");
        }
        let mut path = Path(Vec::new());
        after.outline_glyph(GlyphId(0), &mut path);
        assert!(!path.0.is_empty(), ".notdef keeps its outline");
        assert_eq!(
            after.names().into_iter().find_map(|name| name.to_string()),
            Some("Fixture".into()),
            "name table (license, copyright) is kept"
        );
    }

    #[test]
    fn subset_is_deterministic_and_drops_layout_tables_it_cannot_renumber() {
        let font =
            fixture::font(fixture::Options { extra_tables: vec![(*b"GSUB", vec![0; 10]), (*b"kern", vec![0; 4])], ..Default::default() });
        let wanted: BTreeSet<char> = ['A', '字'].into();
        let first = subset(&font, &wanted, 400).unwrap();
        assert_eq!(first.bytes, subset(&font, &wanted, 400).unwrap().bytes);
        assert_eq!(first.dropped_tables, ["GSUB", "kern"]);
        assert_eq!(coverage(&first.bytes).unwrap(), wanted);
    }

    #[test]
    fn unsupported_or_forbidden_fonts_are_refused_explicitly() {
        let wanted: BTreeSet<char> = ['A'].into();
        let mut cff = fixture::font(fixture::Options::default());
        cff[0..4].copy_from_slice(b"OTTO");
        let color = fixture::font(fixture::Options { extra_tables: vec![(*b"COLR", vec![0; 14])], ..Default::default() });
        let forbidden = fixture::font(fixture::Options { fs_type: 0x0100, ..Default::default() });
        for (font, code) in [
            (cff, "UI_FONT_SUBSET_UNSUPPORTED"),
            (color, "UI_FONT_SUBSET_UNSUPPORTED"),
            (forbidden, "UI_FONT_SUBSET_FORBIDDEN"),
            (b"not a font".to_vec(), "UI_FONT_INVALID"),
        ] {
            let message = subset(&font, &wanted, 400).err().unwrap().to_string();
            assert!(message.contains(code), "{message}");
        }
    }

    #[test]
    fn variable_fonts_become_static_instances_at_the_declared_weight() {
        let font = fixture::font(fixture::Options { variable: true, ..Default::default() });
        assert!(is_variable(&font));
        let original = Face::parse(&font, 0).unwrap();
        let wanted: BTreeSet<char> = ['A', '文', '字'].into();
        let (apex, _) = drawing(&original, 'A');
        assert!(apex.contains(&"L250,700".to_string()), "{apex:?}");
        for (weight, y, advance) in [(400, 700, 510), (650, 750, 530), (900, 800, 550)] {
            let result = subset(&font, &wanted, weight).unwrap();
            assert!(!is_variable(&result.bytes) && !has_table(&result.bytes, b"gvar"), "an instance does not vary");
            assert!(result.dropped_tables.contains(&"fvar".to_string()) && result.dropped_tables.contains(&"gvar".to_string()));
            let instance = Face::parse(&result.bytes, 0).unwrap();
            let (path, width) = drawing(&instance, 'A');
            let expected: Vec<String> =
                apex.iter().map(|step| if step == "L250,700" { format!("L250,{y}") } else { step.clone() }).collect();
            assert_eq!((path, width), (expected, Some(advance)), "weight {weight}");
            assert_eq!(instance.weight().to_number(), weight, "OS/2 names the instance's weight");
            // Composites come out flattened; curves keep their implied points.
            for ch in ['文', '字'] {
                assert_eq!(drawing(&instance, ch), drawing(&original, ch), "{ch} at weight {weight}");
            }
        }
        let curve = draw(&original, original.glyph_index('字').unwrap(), None).unwrap().unwrap();
        assert_eq!(curve.points, 4, "the implied midpoint between two control points is not written");
        let message = subset(&font, &wanted, 950).err().unwrap().to_string();
        assert!(message.contains("UI_FONT_SUBSET_WEIGHT_OUT_OF_RANGE"), "{message}");
    }

    /// UNONE_FONT_SUBSET_FONT=<font.ttf> UNONE_FONT_SUBSET_TEXT=<utf-8 file>
    /// [UNONE_FONT_SUBSET_OUT=<subset.ttf>] cargo test -p unone-cli --bin game
    /// real_font -- --ignored --nocapture
    #[test]
    #[ignore = "needs a real font and text named by environment variables"]
    fn real_font_subset_draws_every_kept_character_identically() {
        let font = std::fs::read(std::env::var("UNONE_FONT_SUBSET_FONT").unwrap()).unwrap();
        let text = std::fs::read_to_string(std::env::var("UNONE_FONT_SUBSET_TEXT").unwrap()).unwrap();
        let wanted: BTreeSet<char> = text.chars().chain((0x20u8..0x7F).map(char::from)).collect();
        let started = std::time::Instant::now();
        let result = subset(&font, &wanted, 400).unwrap();
        let elapsed = started.elapsed();
        let (before, after) = (Face::parse(&font, 0).unwrap(), Face::parse(&result.bytes, 0).unwrap());
        let kept = coverage(&result.bytes).unwrap();
        assert_eq!(kept, coverage(&font).unwrap().intersection(&wanted).copied().collect());
        for &ch in &kept {
            assert_eq!(drawing(&before, ch), drawing(&after, ch), "U+{:04X}", ch as u32);
            let (old, new) = (before.glyph_index(ch).unwrap(), after.glyph_index(ch).unwrap());
            assert_eq!(before.glyph_ver_advance(old), after.glyph_ver_advance(new), "U+{:04X} vertical advance", ch as u32);
        }
        if let Ok(out) = std::env::var("UNONE_FONT_SUBSET_OUT") {
            std::fs::write(out, &result.bytes).unwrap();
        }
        println!(
            "{} -> {} bytes, {} -> {} glyphs, {} characters, dropped {:?}, {elapsed:?}",
            font.len(),
            result.bytes.len(),
            result.original_glyphs,
            result.glyphs,
            result.characters,
            result.dropped_tables
        );
    }

    /// Steps of a drawing with their coordinates, for comparisons with a tolerance.
    #[derive(Default)]
    struct Steps(Vec<(char, Vec<f32>)>);
    impl OutlineBuilder for Steps {
        fn move_to(&mut self, x: f32, y: f32) {
            self.0.push(('M', vec![x, y]));
        }
        fn line_to(&mut self, x: f32, y: f32) {
            self.0.push(('L', vec![x, y]));
        }
        fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
            self.0.push(('Q', vec![x1, y1, x, y]));
        }
        fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
            self.0.push(('C', vec![x1, y1, x2, y2, x, y]));
        }
        fn close(&mut self) {
            self.0.push(('Z', Vec::new()));
        }
    }

    /// UNONE_FONT_SUBSET_FONT=<variable.ttf> UNONE_FONT_SUBSET_REFERENCE=<static instance by another tool>
    /// UNONE_FONT_SUBSET_WEIGHT=<wght> UNONE_FONT_SUBSET_TEXT=<utf-8 file> cargo test -p unone-cli --bin game
    /// real_variable -- --ignored --nocapture
    #[test]
    #[ignore = "needs a real variable font, a reference instance and text named by environment variables"]
    fn real_variable_font_instance_matches_a_reference_instance() {
        let font = std::fs::read(std::env::var("UNONE_FONT_SUBSET_FONT").unwrap()).unwrap();
        let reference = std::fs::read(std::env::var("UNONE_FONT_SUBSET_REFERENCE").unwrap()).unwrap();
        let weight: u16 = std::env::var("UNONE_FONT_SUBSET_WEIGHT").unwrap().parse().unwrap();
        let text = std::fs::read_to_string(std::env::var("UNONE_FONT_SUBSET_TEXT").unwrap()).unwrap();
        let wanted: BTreeSet<char> = text.chars().chain((0x20u8..0x7F).map(char::from)).collect();
        let started = std::time::Instant::now();
        let result = subset(&font, &wanted, weight).unwrap();
        let elapsed = started.elapsed();
        let (expected, actual) = (Face::parse(&reference, 0).unwrap(), Face::parse(&result.bytes, 0).unwrap());
        let (mut compared, mut largest) = (0, 0f32);
        for ch in coverage(&result.bytes).unwrap() {
            let (want, got) = (expected.glyph_index(ch).unwrap(), actual.glyph_index(ch).unwrap());
            let (mut a, mut b) = (Steps::default(), Steps::default());
            expected.outline_glyph(want, &mut a);
            actual.outline_glyph(got, &mut b);
            if std::env::var("UNONE_FONT_SUBSET_DEBUG").is_ok() && a.0.len() == b.0.len() && a.0.iter().zip(&b.0).any(|(x, y)| x.0 != y.0) {
                println!(
                    "REF {:?}
OUR {:?}",
                    a.0, b.0
                );
            }
            assert_eq!(
                a.0.iter().map(|s| s.0).collect::<String>(),
                b.0.iter().map(|s| s.0).collect::<String>(),
                "U+{:04X} steps",
                ch as u32
            );
            for (x, y) in a.0.iter().zip(&b.0) {
                for (p, q) in x.1.iter().zip(&y.1) {
                    largest = largest.max((p - q).abs());
                }
            }
            let advances = (expected.glyph_hor_advance(want).unwrap() as i32, actual.glyph_hor_advance(got).unwrap() as i32);
            assert!((advances.0 - advances.1).abs() <= 1, "U+{:04X} advance {advances:?}", ch as u32);
            compared += 1;
        }
        assert!(largest <= 1.0, "largest coordinate difference {largest}");
        if let Ok(out) = std::env::var("UNONE_FONT_SUBSET_OUT") {
            std::fs::write(out, &result.bytes).unwrap();
        }
        println!("{compared} characters within {largest} units of the reference");
        println!(
            "{} -> {} bytes, {} -> {} glyphs, {} characters, dropped {:?}, {elapsed:?}",
            font.len(),
            result.bytes.len(),
            result.original_glyphs,
            result.glyphs,
            result.characters,
            result.dropped_tables
        );
    }

    #[test]
    fn format4_merges_sparse_runs_into_glyph_arrays_when_segments_overflow() {
        // 12,000 characters two codepoints apart would need 12,000 delta
        // segments (96 KB), more than a format 4 subtable can hold; one glyph
        // array over their 24,000 codepoints (48 KB) fits.
        let mapping: Vec<(u32, u16)> = (0..12_000u32).map(|i| (0x4E00 + i * 2, 1 + i as u16)).collect();
        let table = cmap(&mapping).unwrap();
        let parsed = ttf_parser::cmap::Table::parse(&table).unwrap();
        let windows = parsed.subtables.into_iter().find(|s| s.platform_id == ttf_parser::PlatformId::Windows).unwrap();
        for &(codepoint, glyph) in &mapping {
            assert_eq!(windows.glyph_index(codepoint), Some(GlyphId(glyph)));
            assert_eq!(windows.glyph_index(codepoint + 1), None);
        }
        // Three apart, neither encoding fits (96 KB of segments, 72 KB of array).
        let sparse: Vec<(u32, u16)> = (0..12_000u32).map(|i| (0x4E00 + i * 3, 1 + i as u16)).collect();
        assert!(cmap(&sparse).unwrap_err().to_string().contains("UI_FONT_SUBSET_CMAP_OVERFLOW"));
        let beyond: Vec<(u32, u16)> = vec![(0x41, 1), (0x20000, 2), (0x20001, 3)];
        let table = cmap(&beyond).unwrap();
        let parsed = ttf_parser::cmap::Table::parse(&table).unwrap();
        assert_eq!(parsed.subtables.len(), 4);
        let full = parsed.subtables.into_iter().find(|s| s.platform_id == ttf_parser::PlatformId::Windows && s.encoding_id == 10).unwrap();
        assert_eq!((full.glyph_index(0x41), full.glyph_index(0x20001)), (Some(GlyphId(1)), Some(GlyphId(3))));
    }
}
