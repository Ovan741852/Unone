//! Leaves that are only words, drawn letter by letter. Each letter is painted once into an atlas and drawn from there
//! wherever it stands, so a text that is being written, a number that counts and a page that comes again cost a few
//! numbers. When an atlas is full, a new one gets the letters the next page shows and takes its place once it has all.
use std::collections::{BTreeMap, HashMap, HashSet};

use super::{looks::{Look, Tiled, bare_words}, quads::{Instance, Sheet, Sheets}, raster::{LeafBox, Letter, Rasterizer, Standing}, shelves::Shelves};
use crate::{R, beside::Allowance, staging::{Piece, fill}};

const SIDE: u32 = 2048;

/// Where a letter is in the atlas, and its first pixel as seen from where it stands.
#[derive(Clone, Copy)]
struct Cell {
    at: [u32; 2],
    size: [u32; 2],
    corner: [i32; 2],
}

struct Placed {
    cell: Cell,
    at: [i32; 2],
    colour: [f32; 4],
    shadow: bool,
}

/// The words of a leaf as they were last laid out.
struct Written {
    look: Look,
    words: Words,
    /// Where the leaf's corner lay in its window.
    inset: [f64; 2],
}

enum Words {
    /// Some of their letters are not in the atlas yet.
    Laid(Vec<Standing>),
    Placed(Vec<Placed>),
    /// Some of them are more than letters: the leaf needs a tile.
    Tile,
}

/// What the atlas lacks of the page.
struct Lacks {
    /// Words or letters for which this frame had no time.
    time: bool,
    /// Letters that found no room.
    room: bool,
}

struct Atlas {
    sheet: Sheet,
    shelves: Shelves,
    /// None for a letter without room: its words are left to a tile.
    cells: HashMap<Letter, Option<Cell>>,
    /// By the slot of their leaf.
    written: BTreeMap<String, Written>,
}

#[derive(Default)]
pub(super) struct Letters {
    /// What the page is drawn from; made when there are words.
    shown: Option<Atlas>,
    /// While it is filled the page before stays, and that one still needs its letters.
    next: Option<Atlas>,
}

/// The letters of each leaf with its place in the tree, and the leaves that need a tile.
pub(super) type Laid<'a> = (Vec<(usize, Vec<Instance>)>, Vec<Tiled<'a>>);

impl Letters {
    /// Draws the words among `leaves` as letters. None when the frame's allowance did not reach for all of them: the
    /// next frame goes on from there.
    pub(super) fn lay<'a>(&mut self, gpu: (&wgpu::Device, &wgpu::Queue), sheets: &Sheets, raster: &Rasterizer, leaves: Vec<Tiled<'a>>, surface: [u32; 2], allowance: &mut Allowance, uploaded: &mut u64) -> R<Option<Laid<'a>>> {
        let (words, mut others): (Vec<_>, Vec<_>) = leaves.into_iter().partition(|item| bare_words(item.leaf.node));
        if words.is_empty() {
            return Ok(Some((Vec::new(), others)));
        }
        if self.next.is_none() {
            let shown = self.shown.get_or_insert_with(|| Atlas::new(gpu.0, sheets));
            let lacks = shown.write(gpu, raster, &words, surface, allowance, uploaded)?;
            if lacks.room {
                self.next = Some(Atlas::new(gpu.0, sheets));
            } else if lacks.time {
                return Ok(None);
            }
        }
        if let Some(next) = &mut self.next {
            if next.write(gpu, raster, &words, surface, allowance, uploaded)?.time {
                return Ok(None);
            }
            self.shown = self.next.take();
        }
        let atlas = self.shown.as_ref().expect("made above");
        let mut laid = Vec::with_capacity(words.len());
        for item in words {
            match atlas.instances(&item, surface) {
                Some(letters) => laid.push((item.leaf.index, letters)),
                None => others.push(item),
            }
        }
        others.sort_by_key(|item| item.leaf.index);
        Ok(Some((laid, others)))
    }

    pub(super) fn textures(&self) -> impl Iterator<Item = &wgpu::Texture> + Clone {
        self.shown.iter().chain(&self.next).map(|atlas| &atlas.sheet.texture)
    }

    pub(super) fn sheet(&self) -> Option<&Sheet> {
        self.shown.as_ref().map(|atlas| &atlas.sheet)
    }
}

impl Atlas {
    fn new(device: &wgpu::Device, sheets: &Sheets) -> Self {
        let side = SIDE.min(device.limits().max_texture_dimension_2d);
        Self { sheet: sheets.sheet(device, wgpu::TextureFormat::R8Unorm, [side, side]), shelves: Shelves::new(side), cells: HashMap::new(), written: BTreeMap::new() }
    }

    /// Lays out the words that look different from before, paints the letters the atlas lacks, and forgets the words of
    /// other leaves.
    fn write(&mut self, gpu: (&wgpu::Device, &wgpu::Queue), raster: &Rasterizer, words: &[Tiled], surface: [u32; 2], allowance: &mut Allowance, uploaded: &mut u64) -> R<Lacks> {
        let mut before = std::mem::take(&mut self.written);
        let mut stale = Vec::new();
        for item in words {
            match before.remove(&item.leaf.slot).filter(|written| written.look == item.look) {
                Some(written) => { self.written.insert(item.leaf.slot.clone(), written); }
                None => stale.push(item),
            }
        }
        let standing = allowance.share(&stale, |item| raster.letters(&item.leaf, surface));
        let whole = standing.iter().all(Option::is_some);
        for (item, standing) in stale.into_iter().zip(standing) {
            let Some(standing) = standing else { continue };
            let words = standing?.map_or(Words::Tile, Words::Laid);
            self.written.insert(item.leaf.slot.clone(), Written { look: item.look.clone(), words, inset: item.leaf.inset() });
        }
        let mut lacks = self.paint(gpu, raster, allowance, uploaded);
        lacks.time |= !whole;
        if !lacks.time { self.place(); }
        Ok(lacks)
    }

    /// Paints the letters the atlas lacks.
    fn paint(&mut self, gpu: (&wgpu::Device, &wgpu::Queue), raster: &Rasterizer, allowance: &mut Allowance, uploaded: &mut u64) -> Lacks {
        let mut seen = HashSet::new();
        let laid = self.written.values().filter_map(|written| if let Words::Laid(standing) = &written.words { Some(standing) } else { None });
        let missing: Vec<Letter> = laid.flatten().map(|one| &one.letter).filter(|letter| !self.cells.contains_key(letter) && seen.insert(*letter)).cloned().collect();
        let covers = allowance.share(&missing, |letter| raster.paint_letter(letter));
        let mut lacks = Lacks { time: covers.iter().any(Option::is_none), room: false };
        let mut painted = Vec::new();
        for (letter, cover) in missing.into_iter().zip(&covers) {
            let Some(Some(cover)) = cover else { continue };
            let Some(at) = self.shelves.take(cover.size) else {
                lacks.room = true;
                self.cells.insert(letter, None);
                continue;
            };
            if !cover.pixels.is_empty() {
                painted.push(Piece { level: 0, origin: at, size: cover.size, row_bytes: cover.size[0], rows: cover.size[1], data: &cover.pixels });
            }
            *uploaded += cover.pixels.len() as u64;
            self.cells.insert(letter, Some(Cell { at, size: cover.size, corner: cover.corner }));
        }
        allowance.spend(|| fill(gpu.0, gpu.1, &self.sheet.texture, &painted));
        lacks
    }

    /// Words with all their letters in the atlas need no look at them again.
    fn place(&mut self) {
        for written in self.written.values_mut() {
            if let Words::Laid(standing) = &written.words {
                let placed = |one: &Standing| Some(Placed { cell: (*self.cells.get(&one.letter)?)?, at: one.at, colour: one.colour, shadow: one.shadow });
                written.words = standing.iter().map(placed).collect::<Option<_>>().map_or(Words::Tile, Words::Placed);
            }
        }
    }

    /// The letters of a leaf where it is now, cut at its content box. None when it needs a tile.
    fn instances(&self, item: &Tiled, surface: [u32; 2]) -> Option<Vec<Instance>> {
        let Written { words: Words::Placed(letters), inset, .. } = self.written.get(&item.leaf.slot)? else { return None };
        // A moved leaf stays on whole pixels, so words stay sharp.
        let [x, y] = item.leaf.pixel(*inset);
        let moved = [x + inset[0] - item.leaf.corner[0], y + inset[1] - item.leaf.corner[1]];
        let [left, top, width, height] = LeafBox::new(item.leaf.index, item.leaf.node, surface[0], surface[1]).content;
        let cut = [left + moved[0], top + moved[1], width, height];
        let side = f64::from(self.shelves.side());
        let one = |letter: &Placed| {
            let Cell { at, size, corner } = letter.cell;
            let [w, h] = size.map(f64::from);
            let [u, v] = at.map(f64::from);
            let dest = [x + f64::from(letter.at[0] + corner[0]), y + f64::from(letter.at[1] + corner[1]), w, h];
            // A shadow shows through letters that are half gone, so it goes sooner.
            let strength = if letter.shadow { item.strength * item.strength } else { item.strength };
            Instance::letter(surface, dest, [u / side, v / side, (u + w) / side, (v + h) / side], cut, letter.colour, strength)
        };
        Some(letters.iter().filter(|letter| letter.cell.size[0] > 0).map(one).collect())
    }
}

#[cfg(test)]
pub(super) mod tests {
    use serde_json::{Value, json};
    use unone_engine::UiTree;

    use super::super::{Surface, tests::{drawn_over_blue, empty_package}};

    fn page(style: &Value, words: &[(&str, f64)]) -> UiTree {
        let leaves: Vec<_> = words.iter().enumerate().map(|(at, (text, x))|
            json!({"kind": "text", "id": format!("w{at}"), "text": text, "rect": {"x": x, "y": 70 - 30 * at, "width": 55, "height": 24}, "style": style})).collect();
        UiTree::from_json(json!({"kind": "screen", "id": "s", "node": "s", "children": leaves})).unwrap()
    }

    /// Runs `check` with a new surface maker and what draws a page on it.
    fn on_gpu(check: impl FnOnce(&dyn Fn() -> Surface, &dyn Fn(&mut Surface, &UiTree) -> Vec<u8>)) {
        pollster::block_on(async {
            let package = empty_package(json!({}));
            let adapter = wgpu::Instance::default().request_adapter(&wgpu::RequestAdapterOptions::default()).await.unwrap();
            let (device, queue) = adapter.request_device(&wgpu::DeviceDescriptor::default()).await.unwrap();
            let surface = || Surface::new(&device.clone().into(), wgpu::TextureFormat::Rgba8UnormSrgb, &package).unwrap();
            let draw = |surface: &mut Surface, tree: &UiTree| {
                surface.prepare(&device, &queue, Some(tree), &Default::default(), 512, 256, &package).unwrap();
                pollster::block_on(drawn_over_blue(&device, &queue, surface))
            };
            check(&surface, &draw);
        });
    }

    /// How much light the pixel lacks or has too much where the two are farthest apart, of 1.
    pub(in crate::ui) fn apart(a: &[u8], b: &[u8]) -> f64 {
        let light = |value: &u8| (f64::from(*value) / 255.).powf(2.2);
        a.iter().zip(b).map(|(a, b)| (light(a) - light(b)).abs()).fold(0., f64::max)
    }

    /// A letter stands up to an eighth of a pixel beside its place, each way, and the raster tells quarters of a pixel
    /// apart, so an edge covers so much more or less of one.
    pub(in crate::ui) const EDGE: f64 = 0.4;

    #[test]
    #[ignore = "requires a native GPU and installed fonts; run explicitly on a verified host"]
    fn gpu_letters_look_as_the_words_rastered_whole() {
        on_gpu(|surface, draw| {
            for style in [json!({"font_size": 12, "color": [1, 0.8, 0.3, 1]}), json!({"font_size": 12, "font_weight": 700, "text_align": "end", "letter_spacing": 1.3}),
                json!({"font_size": 30, "padding": {"left": 3, "right": 20, "top": 9, "bottom": 4}})] {
                let words = [("AWAY 中文字", 10.3), ("12, 34!", 31.7)];
                let letters = draw(&mut surface(), &page(&style, &words));
                // Something behind the words, however faint, has them rastered.
                let mut rastered = style.clone();
                rastered["background"] = json!([0, 0, 0, 1e-6]);
                let rastered = draw(&mut surface(), &page(&rastered, &words));
                let drawn = letters.chunks_exact(4).filter(|pixel| pixel[0] > 60).count();
                assert!(drawn > 300, "{style}: {drawn}");
                assert!(apart(&letters, &rastered) < EDGE, "{style}: {}", apart(&letters, &rastered));
            }
        });
    }

    #[test]
    #[ignore = "requires a native GPU and installed fonts; run explicitly on a verified host"]
    fn gpu_the_page_before_stays_until_the_letters_of_the_next_are_painted() {
        on_gpu(|surface, draw| {
            let line = |from: u32| (from..from + 90).filter_map(char::from_u32).collect::<String>();
            let (first, second) = (page(&json!({"font_size": 9}), &[("Before", 10.)]), page(&json!({"font_size": 9}), &[(&line(0x4e00), 1.), (&line(0x5e00), 2.)]));
            let mut patient = surface();
            patient.whole_at_once(false);
            let [before, after] = [&first, &second].map(|tree| draw(&mut surface(), tree));
            assert_eq!(draw(&mut patient, &first), before, "nothing to stay: the first page is there at once");
            let shown = (0..100).map(|_| draw(&mut patient, &second)).find(|shown| *shown != before);
            assert_eq!(shown, Some(after), "whole");
        });
    }

    #[test]
    #[ignore = "requires a native GPU and installed fonts; run explicitly on a verified host"]
    fn gpu_a_letter_is_painted_once_until_the_atlas_is_full() {
        on_gpu(|surface, draw| {
            let style = json!({"font_size": 12});
            let mut written = surface();
            draw(&mut written, &page(&style, &[("Written one by", 10.)]));
            let first = written.upload_bytes();
            draw(&mut written, &page(&style, &[("Written one by o", 10.)]));
            assert!(written.upload_bytes() < first, "few letters: {} after {first}", written.upload_bytes());
            // Ever other sizes fill the atlas, and the page still shows its words.
            for step in 0..60 {
                draw(&mut written, &page(&json!({"font_size": 60. + f64::from(step) / 7.}), &[("MWQ", 0.), ("&%#", 0.)]));
            }
            // One that finds no more room is filled beside what the page is drawn from.
            written.whole_at_once(false);
            for step in 0..60 {
                let large = page(&json!({"font_size": 70. + f64::from(step) / 7.}), &[("MWQ", 0.), ("&%#", 0.)]);
                let whole = draw(&mut surface(), &large);
                assert!((0..100).any(|_| draw(&mut written, &large) == whole), "page {step} never came");
            }
            written.whole_at_once(true);
            let again = draw(&mut written, &page(&style, &[("Written one by o", 10.)]));
            assert_eq!(apart(&again, &draw(&mut surface(), &page(&style, &[("Written one by o", 10.)]))), 0.);
        });
    }
}
