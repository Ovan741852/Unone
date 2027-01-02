//! A paragraph as one leaf for each of its lines. A text that is being written letter by letter then draws the line it
//! writes at, and the lines above keep the pixels they have.
use std::borrow::Cow;

use unone_engine::{UiNode, UiRect, UiStyle, UiTextWrap, UiVerticalAlign};

use super::{looks::bare_words, page::Leaf, raster::{LeafBox, Rasterizer}};
use crate::R;

/// The leaves, with every bare text of several lines in those of its lines that show.
pub(super) fn by_line<'a>(raster: &Rasterizer, leaves: Vec<Leaf<'a>>, surface: [u32; 2]) -> R<Vec<Leaf<'a>>> {
    let mut all = Vec::with_capacity(leaves.len());
    for leaf in leaves {
        match lines(raster, &leaf.node, surface)? {
            Some(lines) => all.extend(lines.into_iter().map(|line| Leaf { node: Cow::Owned(line), ..leaf }).filter(Leaf::shows)),
            None => all.push(leaf),
        }
    }
    Ok(all)
}

fn lines(raster: &Rasterizer, leaf: &UiNode, surface: [u32; 2]) -> R<Option<Vec<UiNode>>> {
    let UiNode::Text { id, text, style: Some(style), .. } = leaf else { return Ok(None) };
    if !(style.wrap == Some(UiTextWrap::Word) || text.contains('\n')) || !bare_words(leaf) || style.border_radius.is_some_and(|radius| radius > 0.) {
        return Ok(None);
    }
    let place = LeafBox::new(0, leaf, surface[0], surface[1]);
    let block = raster.block(text, style, &place)?;
    let Some(block) = block.filter(|block| block.lines.len() > 1) else { return Ok(None) };
    let lines = (0..).zip(block.lines).filter(|(_, line)| !line.is_empty());
    let one = |(at, line)| {
        let middle = block.top + block.line_height * (f64::from(at) + 0.5);
        let (rect, style) = alone(style, &place, middle, block.line_height / 2., surface);
        UiNode::Text { id: id.clone(), rect, text: line, style: Some(style) }
    };
    Ok(Some(lines.map(one).collect()))
}

/// The box and the style of one line around the height `middle`, `half` of a line's height to each side. The box reaches
/// beyond the line as far as letters do, and never out of the paragraph's.
fn alone(style: &UiStyle, place: &LeafBox, middle: f64, half: f64, surface: [u32; 2]) -> (UiRect, UiStyle) {
    let size = style.font_size.unwrap_or(2.) * place.unit;
    let shadow = style.text_shadow.map_or(0., |shadow| shadow.offset_y.abs() * place.unit);
    let [x, y, w, h] = place.content;
    let (top, bottom) = ((middle - half - size / 2. - shadow).max(y), (middle + half + size / 2. + shadow).min(y + h));
    let [width, height] = surface.map(|side| f64::from(side) / 100.);
    let style = UiStyle {
        // From the top, half a line down to the letters' middle.
        vertical_align: Some(UiVerticalAlign::Top),
        line_height: Some(2. * (middle - top) / size),
        padding: None,
        wrap: Some(UiTextWrap::None),
        overflow: None,
        ..style.clone()
    };
    (UiRect { x: x / width, y: 100. - bottom / height, width: w / width, height: (bottom - top) / height }, style)
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use unone_engine::UiTree;

    use super::{*, super::{looks::live_leaves, page::Page, tests::installed_font_raster}};

    const SURFACE: [u32; 2] = [400, 300];

    /// The leaves laid over each other, as strong as each is.
    fn painted(raster: &Rasterizer, leaves: &[&UiNode]) -> Vec<u8> {
        let mut picture = vec![0; (SURFACE[0] * SURFACE[1]) as usize];
        for leaf in live_leaves(leaves.iter().map(|leaf| (*leaf, false)).collect(), SURFACE) {
            let pixels = raster.leaf(leaf.index, leaf.node, SURFACE, leaf.origin, leaf.size).unwrap();
            for (at, pixel) in pixels.chunks_exact(4).enumerate() {
                let (x, y) = (at as u32 % leaf.size[0] + leaf.origin[0] as u32, at as u32 / leaf.size[0] + leaf.origin[1] as u32);
                let under = &mut picture[(y * SURFACE[0] + x) as usize];
                *under = pixel[3].max(*under);
            }
        }
        picture
    }

    #[test]
    fn a_paragraph_in_lines_looks_like_the_paragraph() {
        let Some(raster) = installed_font_raster() else { return };
        for (align, vertical, height, shadow) in [("start", "top", 1.5, false), ("center", "middle", 1.2, false), ("end", "bottom", 1., true), ("start", "top", 1.2, true)] {
            let mut style = json!({"font_size": 5, "wrap": "word", "text_align": align, "vertical_align": vertical, "line_height": height, "padding": {"left": 2, "right": 3, "top": 1, "bottom": 1}});
            if shadow { style["text_shadow"] = json!({"offset_x": 0.3, "offset_y": 0.4, "color": [0, 0, 0, 1]}); }
            let tree = UiTree::from_json(json!({"kind": "screen", "id": "s", "node": "s", "children": [
                {"kind": "text", "id": "p", "text": "Many plain words that need gjy\n\nmore than one line to Ä stand in", "rect": {"x": 10.1, "y": 10.3, "width": 40, "height": 60}, "style": style}]})).unwrap();
            let lines = by_line(&raster, Page::of(&tree, &Default::default()).leaves, SURFACE).unwrap();
            assert!(lines.len() > 2, "{}", lines.len());
            let (whole, apart) = (painted(&raster, &[&tree.children[0]]), painted(&raster, &lines.iter().map(|line| &*line.node).collect::<Vec<_>>()));
            let differ = whole.iter().zip(&apart).filter(|(a, b)| a.abs_diff(**b) > 2).count();
            // Where a letter of one line meets the shadow of another they are laid over each other in two steps.
            assert!(differ * 50 <= whole.iter().filter(|alpha| **alpha > 0).count(), "{align} {vertical}: {differ}");
        }
    }

    #[test]
    fn a_letter_more_changes_only_its_line() {
        let Some(raster) = installed_font_raster() else { return };
        let written = |text: &str| {
            let tree = UiTree::from_json(json!({"kind": "screen", "id": "s", "node": "s", "children": [
                {"kind": "text", "id": "p", "text": text, "rect": {"x": 10, "y": 10, "width": 40, "height": 60}, "style": {"font_size": 5, "wrap": "word", "vertical_align": "top"}}]})).unwrap();
            by_line(&raster, Page::of(&tree, &Default::default()).leaves, SURFACE).unwrap().into_iter().map(|line| line.node.into_owned()).collect::<Vec<_>>()
        };
        let (before, after) = (written("Many plain words that need more than on"), written("Many plain words that need more than one"));
        assert_eq!(before.len(), after.len());
        assert!(before.len() > 1 && before[..before.len() - 1] == after[..after.len() - 1] && before.last() != after.last());
    }
}
