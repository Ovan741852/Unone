//! Leaves that are only words, drawn letter by letter from `cells`. A text that is being written, a number that counts and
//! a page that comes again then cost a few numbers.
//!
//! Words that stand still are painted at their very size, which is the sharpest they can be. While words grow or shrink,
//! every frame would ask for letters of a size nobody sees again: they take the nearest of a few sizes, stretched by the
//! GPU, and are painted at their own once they keep it.
use std::collections::{BTreeMap, HashSet};

use super::{cells::{Cell, Cells}, looks::{Look, Tiled, bare_words}, quads::{Instance, Sheet, Sheets}, raster::{LeafBox, Letter, Painted, Rasterizer, Standing}};
use crate::{R, beside::Allowance};

type Gpu<'a> = (&'a wgpu::Device, &'a wgpu::Queue);

/// Words that kept their size for so many frames stand still. A game that moves them every other frame is no rest.
const STILL: u32 = 8;

struct Placed {
    /// The number of its cell.
    cell: usize,
    at: [f32; 2],
    stretch: f32,
    colour: [f32; 4],
    shadow: bool,
}

/// The words of a leaf as they were last laid out.
struct Written {
    look: Look,
    words: Words,
    /// Where the leaf's corner lay in its window.
    inset: [f64; 2],
    /// Laid out while they changed their size, so many frames ago.
    rough: Option<u32>,
}

impl Written {
    fn rested(&self) -> bool {
        self.rough.is_some_and(|frames| frames >= STILL)
    }

    /// The numbers of its letters' cells.
    fn cells(&self) -> impl Iterator<Item = usize> {
        let placed = if let Words::Placed(placed) = &self.words { placed.as_slice() } else { &[] };
        placed.iter().map(|letter| letter.cell)
    }
}

enum Words {
    /// Some of their letters are not on the GPU yet.
    Laid(Vec<Standing>),
    Placed(Vec<Placed>),
    /// Some of them are more than letters: the leaf needs a tile.
    Tile,
}

#[derive(Default)]
pub(super) struct Letters {
    /// Made when there are words.
    cells: Option<Cells>,
    /// What the page on the screen is drawn from when the letters of the next one are in a newer texture.
    before: Option<Sheet>,
    /// By the slot of their leaf.
    written: BTreeMap<String, Written>,
}

/// The letters of each leaf with its place in the tree, and the leaves that need a tile.
pub(super) type Laid<'a> = (Vec<(usize, Vec<Instance>)>, Vec<Tiled<'a>>);

impl Letters {
    /// Counts a frame. True when words that changed their size have kept it since, and want to be painted at it.
    pub(super) fn rest(&mut self) -> bool {
        for written in self.written.values_mut() {
            if let Some(frames) = &mut written.rough { *frames += 1; }
        }
        self.written.values().any(Written::rested)
    }

    /// Draws the words among `leaves` as letters. None when the frame's allowance did not reach for all of them: the
    /// next frame goes on from there.
    pub(super) fn lay<'a>(&mut self, gpu: Gpu, sheets: &Sheets, raster: &Rasterizer, leaves: Vec<Tiled<'a>>, surface: [u32; 2], allowance: &mut Allowance, uploaded: &mut u64) -> R<Option<Laid<'a>>> {
        let (words, mut others): (Vec<_>, Vec<_>) = leaves.into_iter().partition(|item| bare_words(item.leaf.node));
        if words.is_empty() {
            self.before = None;
            return Ok(Some((Vec::new(), others)));
        }
        let laid = self.write(raster, &words, surface, allowance)?;
        let painted = self.paint(gpu, sheets, raster, allowance, uploaded);
        if !(laid && painted) {
            return Ok(None);
        }
        self.place();
        self.before = None;
        let mut laid = Vec::with_capacity(words.len());
        for item in words {
            match self.instances(&item, surface) {
                Some(letters) => laid.push((item.leaf.index, letters)),
                None => others.push(item),
            }
        }
        others.sort_by_key(|item| item.leaf.index);
        Ok(Some((laid, others)))
    }

    pub(super) fn textures(&self) -> impl Iterator<Item = &wgpu::Texture> + Clone {
        self.before.iter().chain(self.cells.as_ref().map(Cells::sheet)).map(|sheet| &sheet.texture)
    }

    /// What the page on the screen is drawn from.
    pub(super) fn sheet(&self) -> Option<&Sheet> {
        self.before.as_ref().or_else(|| self.cells.as_ref().map(Cells::sheet))
    }

    /// Lays out the words that look different from before, and forgets those of other leaves. False when some are left to
    /// a later frame.
    fn write(&mut self, raster: &Rasterizer, words: &[Tiled], surface: [u32; 2], allowance: &mut Allowance) -> R<bool> {
        let mut before = std::mem::take(&mut self.written);
        let (mut stale, mut gone) = (Vec::new(), Vec::new());
        for item in words {
            let was = before.remove(&item.leaf.slot);
            if let Some(written) = was.as_ref() && written.look == item.look && !written.rested() {
                self.written.extend(was.map(|written| (item.leaf.slot.clone(), written)));
                continue;
            }
            let size = if was.as_ref().is_some_and(|written| item.look.is_resized(&written.look)) { Painted::Near } else { Painted::Own };
            gone.extend(was);
            stale.push((item, size));
        }
        if let Some(cells) = &mut self.cells { cells.leave(gone.iter().chain(before.values()).flat_map(Written::cells)); }
        let standing = allowance.share(&stale, |(item, size)| raster.letters(&item.leaf, surface, *size));
        let whole = standing.iter().all(Option::is_some);
        for ((item, size), standing) in stale.into_iter().zip(standing) {
            let Some(standing) = standing else { continue };
            let words = standing?.map_or(Words::Tile, Words::Laid);
            let rough = (size == Painted::Near).then_some(0);
            self.written.insert(item.leaf.slot.clone(), Written { look: item.look.clone(), words, inset: item.leaf.inset(), rough });
        }
        Ok(whole)
    }

    /// Paints the letters that are not on the GPU. False when some are left to a later frame.
    fn paint(&mut self, gpu: Gpu, sheets: &Sheets, raster: &Rasterizer, allowance: &mut Allowance, uploaded: &mut u64) -> bool {
        let Self { cells, written, before } = self;
        let cells = cells.get_or_insert_with(|| Cells::new(gpu.0, sheets));
        let mut seen = HashSet::new();
        let laid = written.values().filter_map(|written| if let Words::Laid(standing) = &written.words { Some(standing) } else { None });
        let missing: Vec<Letter> = laid.clone().flatten().map(|one| &one.letter).filter(|letter| !cells.knows(letter) && seen.insert(*letter)).cloned().collect();
        if missing.is_empty() { return true; }
        let covers = allowance.share(&missing, |letter| raster.paint_letter(letter));
        let whole = covers.iter().all(Option::is_some);
        // A letter whose font cannot be read covers nothing.
        let painted: Vec<_> = missing.into_iter().zip(covers).filter_map(|(letter, cover)| Some((letter, cover?.unwrap_or_default()))).collect();
        *uploaded += painted.iter().map(|(_, cover)| cover.pixels.len() as u64).sum::<u64>();
        let shown: HashSet<usize> = laid.flatten().filter_map(|one| cells.number(&one.letter)).chain(written.values().flat_map(Written::cells)).collect();
        let Some(packed) = allowance.spend(|| cells.add(gpu, sheets, painted, || shown)) else { return whole };
        before.get_or_insert(packed.before);
        // Words that lost a letter are laid out again.
        written.retain(|_, written| {
            let Words::Placed(placed) = &mut written.words else { return true };
            placed.iter_mut().all(|letter| packed.numbers[letter.cell].map(|number| letter.cell = number).is_some())
        });
        whole
    }

    /// Words with all their letters on the GPU need no look at them again.
    fn place(&mut self) {
        let Some(cells) = &self.cells else { return };
        for written in self.written.values_mut() {
            if let Words::Laid(standing) = &written.words {
                let placed = |one: &Standing| Some(Placed { cell: cells.number(&one.letter)?, at: one.at, stretch: one.stretch, colour: one.colour, shadow: one.shadow });
                written.words = standing.iter().map(placed).collect::<Option<_>>().map_or(Words::Tile, Words::Placed);
            }
        }
    }

    /// The letters of a leaf where it is now, cut at its content box. None when it needs a tile.
    fn instances(&self, item: &Tiled, surface: [u32; 2]) -> Option<Vec<Instance>> {
        let Written { words: Words::Placed(letters), inset, .. } = self.written.get(&item.leaf.slot)? else { return None };
        let cells = self.cells.as_ref()?;
        // A moved leaf stays on whole pixels, so words stay sharp.
        let [x, y] = item.leaf.pixel(*inset);
        let moved = [x + inset[0] - item.leaf.corner[0], y + inset[1] - item.leaf.corner[1]];
        let [left, top, width, height] = LeafBox::new(item.leaf.index, item.leaf.node, surface[0], surface[1]).content;
        let cut = [left + moved[0], top + moved[1], width, height];
        let side = f64::from(cells.side());
        let one = |letter: &Placed| {
            let Cell { at, size, corner, .. } = cells.cell(letter.cell);
            if size[0] == 0 { return None; }
            let [w, h] = size.map(f64::from);
            let [u, v] = at.map(f64::from);
            let stretch = f64::from(letter.stretch);
            let [first, top] = [0, 1].map(|axis| f64::from(letter.at[axis]) + f64::from(corner[axis]) * stretch);
            // Half a pixel more on every side: a stretched letter's edge fades out there.
            let dest = [x + first - stretch / 2., y + top - stretch / 2., (w + 1.) * stretch, (h + 1.) * stretch];
            let [left, above, right, below] = [u - 0.5, v - 0.5, u + w + 0.5, v + h + 0.5].map(|at| at / side);
            // A shadow shows through letters that are half gone, so it goes sooner.
            let strength = if letter.shadow { item.strength * item.strength } else { item.strength };
            Some(Instance::letter(surface, dest, [left, above, right, below], cut, letter.colour, strength))
        };
        Some(letters.iter().filter_map(one).collect())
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
    fn gpu_words_that_grow_and_shrink_are_painted_in_a_few_sizes_and_at_their_own_once_they_rest() {
        on_gpu(|surface, draw| {
            let at = |size: f64| page(&json!({"font_size": size}), &[("MWQ 中", 5.), ("still", 31.)]);
            let (mut moving, size) = (surface(), |step: u32| 30. + 3. * f64::from(step).sin());
            for step in 0..200 { draw(&mut moving, &at(size(step))); }
            let letters = |surface: &Surface| surface.picture_memory()["letters"].clone();
            let held = letters(&moving);
            let uploaded: u64 = (200..260).map(|step| { draw(&mut moving, &at(size(step))); moving.upload_bytes() }).sum();
            assert_eq!(letters(&moving), held, "one texture of the least size");
            assert!(uploaded < 60 * 20 * 100, "the letters' rectangles and no letter: {uploaded}");
            let (rough, whole) = (draw(&mut moving, &at(31.3)), draw(&mut surface(), &at(31.3)));
            let light = |pixels: &[u8]| pixels.chunks_exact(4).map(|pixel| (f64::from(pixel[0]) / 255.).powf(2.2)).sum::<f64>();
            assert!((light(&rough) / light(&whole) - 1.).abs() < 0.03, "as large and as strong: {} {}", light(&rough), light(&whole));
            assert!((0..super::STILL).any(|_| draw(&mut moving, &at(31.3)) == whole), "sharp once it rests");
        });
    }

    #[test]
    #[ignore = "requires a native GPU and installed fonts; run explicitly on a verified host"]
    fn gpu_a_full_texture_carries_over_what_the_page_shows() {
        on_gpu(|surface, draw| {
            let mut kept = surface();
            let at = |step: u32| page(&json!({"font_size": 50}), &[("KEPT", 1.), (&char::from_u32(0x4e00 + step).unwrap().to_string(), 40.)]);
            for step in 0..600 {
                draw(&mut kept, &at(step));
                assert!(step == 0 || kept.upload_bytes() < 40_000, "step {step} painted one letter: {}", kept.upload_bytes());
                if step % 100 == 99 { assert_eq!(draw(&mut kept, &at(step)), draw(&mut surface(), &at(step)), "step {step}"); }
            }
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
