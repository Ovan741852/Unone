//! Writing the subset: its cmap and the font file.

use anyhow::{Result, bail};

/// A cmap with a format 4 subtable for the BMP and, when a character lies
/// beyond it, a format 12 subtable for all characters.
pub(super) fn cmap(mapping: &[(u32, u16)]) -> Result<Vec<u8>> {
    let bmp: Vec<(u32, u16)> = mapping.iter().copied().filter(|(codepoint, _)| *codepoint < 0xFFFF).collect();
    let mut subtables = vec![format4(&bmp)?];
    let full = mapping.iter().any(|(codepoint, _)| *codepoint > 0xFFFF);
    if full {
        subtables.push(format12(mapping));
    }
    let records: &[(u16, u16, usize)] = if full { &[(0, 3, 0), (0, 4, 1), (3, 1, 0), (3, 10, 1)] } else { &[(0, 3, 0), (3, 1, 0)] };
    let mut offsets = Vec::new();
    let mut offset = 4 + 8 * records.len();
    for subtable in &subtables {
        offsets.push(offset);
        offset += subtable.len();
    }
    let mut table = Vec::with_capacity(offset);
    table.extend_from_slice(&0u16.to_be_bytes());
    table.extend_from_slice(&(records.len() as u16).to_be_bytes());
    for &(platform, encoding, index) in records {
        table.extend_from_slice(&platform.to_be_bytes());
        table.extend_from_slice(&encoding.to_be_bytes());
        table.extend_from_slice(&(offsets[index] as u32).to_be_bytes());
    }
    for subtable in subtables {
        table.extend_from_slice(&subtable);
    }
    Ok(table)
}

/// Format 4: one delta segment per run of consecutive characters with
/// consecutive glyphs. If that exceeds the 64 KiB subtable limit, nearby runs
/// merge into glyph-array segments with growing gaps until it fits.
fn format4(map: &[(u32, u16)]) -> Result<Vec<u8>> {
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for index in 0..map.len() {
        let continues = index > 0 && map[index].0 == map[index - 1].0 + 1 && map[index].1.wrapping_sub(map[index - 1].1) == 1;
        if continues {
            runs.last_mut().expect("run").1 = index;
        } else {
            runs.push((index, index));
        }
    }
    for gap in std::iter::once(None).chain((0..17).map(|bits| Some((1u32 << bits) - 1))) {
        let mut segments: Vec<Vec<(usize, usize)>> = Vec::new();
        for &run in &runs {
            match (segments.last_mut(), gap) {
                (Some(segment), Some(gap)) if map[run.0].0 - map[segment.last().expect("run").1].0 - 1 <= gap => segment.push(run),
                _ => segments.push(vec![run]),
            }
        }
        let array: usize =
            segments.iter().filter(|s| s.len() > 1).map(|s| (map[s.last().expect("run").1].0 - map[s[0].0].0 + 1) as usize).sum();
        let count = segments.len() + 1;
        let length = 16 + count * 8 + array * 2;
        if length > 0xFFFF {
            continue;
        }
        return Ok(format4_table(map, &segments, length, array));
    }
    bail!(coded!("UI_FONT_SUBSET_CMAP_OVERFLOW", "too many characters for a format 4 cmap; set \"subset\": false for this face"))
}

/// Format 4 with these segments: a lone run is a delta segment, merged runs
/// read a glyph array (`array` glyphs in all).
fn format4_table(map: &[(u32, u16)], segments: &[Vec<(usize, usize)>], length: usize, array: usize) -> Vec<u8> {
    let count = segments.len() + 1;
    let mut ends = Vec::with_capacity(count);
    let mut starts = Vec::with_capacity(count);
    let mut deltas = Vec::with_capacity(count);
    let mut range_offsets = Vec::with_capacity(count);
    let mut glyphs: Vec<u16> = Vec::with_capacity(array);
    for (index, segment) in segments.iter().enumerate() {
        let (first, last) = (map[segment[0].0], map[segment.last().expect("run").1]);
        starts.push(first.0 as u16);
        ends.push(last.0 as u16);
        if segment.len() == 1 {
            deltas.push(first.1.wrapping_sub(first.0 as u16));
            range_offsets.push(0u16);
        } else {
            deltas.push(0);
            range_offsets.push((2 * (count - index + glyphs.len())) as u16);
            let mut codepoint = first.0;
            for &(from, to) in segment {
                while codepoint < map[from].0 {
                    glyphs.push(0);
                    codepoint += 1;
                }
                for &(_, glyph) in &map[from..=to] {
                    glyphs.push(glyph);
                    codepoint += 1;
                }
            }
        }
    }
    starts.push(0xFFFF);
    ends.push(0xFFFF);
    deltas.push(1);
    range_offsets.push(0);
    let selector = (usize::BITS - 1 - count.leading_zeros()) as u16;
    let search = 2u16 << selector;
    let mut table = Vec::with_capacity(length);
    for value in [4u16, length as u16, 0, (count * 2) as u16, search, selector, (count * 2) as u16 - search] {
        table.extend_from_slice(&value.to_be_bytes());
    }
    for value in ends {
        table.extend_from_slice(&value.to_be_bytes());
    }
    table.extend_from_slice(&0u16.to_be_bytes());
    for column in [starts, deltas, range_offsets, glyphs] {
        for value in column {
            table.extend_from_slice(&value.to_be_bytes());
        }
    }
    debug_assert_eq!(table.len(), length);
    table
}

/// Format 12: one group per run of consecutive characters and glyphs.
fn format12(map: &[(u32, u16)]) -> Vec<u8> {
    let mut groups: Vec<(u32, u32, u32)> = Vec::new();
    for &(codepoint, glyph) in map {
        match groups.last_mut() {
            Some(group) if codepoint == group.1 + 1 && u32::from(glyph) == group.2 + (codepoint - group.0) => group.1 = codepoint,
            _ => groups.push((codepoint, codepoint, u32::from(glyph))),
        }
    }
    let mut table = Vec::with_capacity(16 + groups.len() * 12);
    table.extend_from_slice(&12u16.to_be_bytes());
    table.extend_from_slice(&0u16.to_be_bytes());
    table.extend_from_slice(&((16 + groups.len() * 12) as u32).to_be_bytes());
    table.extend_from_slice(&0u32.to_be_bytes());
    table.extend_from_slice(&(groups.len() as u32).to_be_bytes());
    for (start, end, glyph) in groups {
        for value in [start, end, glyph] {
            table.extend_from_slice(&value.to_be_bytes());
        }
    }
    table
}

fn checksum(data: &[u8]) -> u32 {
    data.chunks(4).fold(0u32, |sum, chunk| {
        let mut word = [0u8; 4];
        word[..chunk.len()].copy_from_slice(chunk);
        sum.wrapping_add(u32::from_be_bytes(word))
    })
}

/// Writes a TrueType file: sorted table directory, 4-byte aligned tables and
/// the head checksum adjustment.
pub(super) fn assemble(mut tables: Vec<([u8; 4], Vec<u8>)>) -> Vec<u8> {
    tables.sort_by_key(|table| table.0);
    let count = tables.len();
    let selector = usize::BITS - 1 - count.leading_zeros();
    let search = 16usize << selector;
    let mut font = Vec::new();
    font.extend_from_slice(&0x0001_0000u32.to_be_bytes());
    for value in [count as u16, search as u16, selector as u16, (count * 16 - search) as u16] {
        font.extend_from_slice(&value.to_be_bytes());
    }
    let mut offset = 12 + count * 16;
    let mut head_offset = None;
    for (tag, data) in &tables {
        font.extend_from_slice(tag);
        font.extend_from_slice(&checksum(data).to_be_bytes());
        font.extend_from_slice(&(offset as u32).to_be_bytes());
        font.extend_from_slice(&(data.len() as u32).to_be_bytes());
        if tag == b"head" {
            head_offset = Some(offset);
        }
        offset += data.len().div_ceil(4) * 4;
    }
    for (_, data) in &tables {
        font.extend_from_slice(data);
        font.resize(font.len().div_ceil(4) * 4, 0);
    }
    if let Some(at) = head_offset {
        let adjustment = 0xB1B0_AFBAu32.wrapping_sub(checksum(&font));
        font[at + 8..at + 12].copy_from_slice(&adjustment.to_be_bytes());
    }
    font
}
