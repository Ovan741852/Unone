//! Letters on the GPU: each is painted once, into a free place of one texture, and drawn from there wherever it stands.
//!
//! A full texture is packed again: a new one, as large as the page asks for, gets the letters the page shows and those
//! that were used last, carried over by the GPU. No letter is painted twice for it, and the others make room.
use std::collections::{HashMap, HashSet};

use super::{quads::{Sheet, Sheets}, raster::{Cover, Letter}, shelves::Shelves};
use crate::staging::{Piece, fill};

type Gpu<'a> = (&'a wgpu::Device, &'a wgpu::Queue);

/// The sides of the texture. A byte a pixel: from one megabyte to sixteen.
const LEAST: u32 = 1024;
const MOST: u32 = 4096;

/// Where a letter is in the texture, and its first pixel as seen from where it stands.
#[derive(Clone, Copy)]
pub(super) struct Cell {
    pub(super) at: [u32; 2],
    pub(super) size: [u32; 2],
    pub(super) corner: [i32; 2],
    /// The turn a page last showed it.
    used: u64,
}

impl Cell {
    fn area(&self) -> u64 {
        area(self.size)
    }
}

/// What a page that was laid out before the packing has to know.
pub(super) struct Packed {
    /// What the page on the screen is drawn from until the next one is laid out.
    pub(super) before: Sheet,
    /// The numbers the cells have now; None for a letter that is gone.
    pub(super) numbers: Vec<Option<usize>>,
}

pub(super) struct Cells {
    sheet: Sheet,
    shelves: Shelves,
    /// By number.
    cells: Vec<Cell>,
    /// None for a letter without room: its words are left to a tile.
    numbers: HashMap<Letter, Option<usize>>,
    turn: u64,
}

impl Cells {
    pub(super) fn new(device: &wgpu::Device, sheets: &Sheets) -> Self {
        let side = LEAST.min(device.limits().max_texture_dimension_2d);
        Self { sheet: sheet(device, sheets, side), shelves: Shelves::new(side - 1), cells: Vec::new(), numbers: HashMap::new(), turn: 0 }
    }

    pub(super) fn sheet(&self) -> &Sheet {
        &self.sheet
    }

    pub(super) fn side(&self) -> u32 {
        self.sheet.texture.width()
    }

    pub(super) fn knows(&self, letter: &Letter) -> bool {
        self.numbers.contains_key(letter)
    }

    /// The number of its cell; None when there is no room for it.
    pub(super) fn number(&self, letter: &Letter) -> Option<usize> {
        *self.numbers.get(letter)?
    }

    pub(super) fn cell(&self, number: usize) -> Cell {
        self.cells[number]
    }

    /// Words with these cells leave the page.
    pub(super) fn leave(&mut self, numbers: impl Iterator<Item = usize>) {
        self.turn += 1;
        for number in numbers { self.cells[number].used = self.turn; }
    }

    /// Gives painted letters their cells. `shown` are the numbers the page needs besides.
    pub(super) fn add(&mut self, gpu: Gpu, sheets: &Sheets, painted: Vec<(Letter, Cover)>, shown: impl FnOnce() -> HashSet<usize>) -> Option<Packed> {
        let mut places = self.places(&painted);
        let mut packed = None;
        if places.iter().any(Option::is_none) {
            packed = self.pack(gpu, sheets, painted.iter().map(|(_, cover)| area(cover.size)).sum(), &shown());
            if packed.is_some() { places = self.places(&painted); }
        }
        let pieces = painted.iter().zip(&places).filter(|((_, cover), _)| !cover.pixels.is_empty());
        let pieces: Vec<_> = pieces.filter_map(|((_, cover), at)| Some(Piece { level: 0, origin: (*at)?, size: cover.size, row_bytes: cover.size[0], rows: cover.size[1], data: &cover.pixels })).collect();
        fill(gpu.0, gpu.1, &self.sheet.texture, &pieces);
        for ((letter, cover), at) in painted.into_iter().zip(places) {
            let number = at.map(|at| {
                self.cells.push(Cell { at, size: cover.size, corner: cover.corner, used: self.turn });
                self.cells.len() - 1
            });
            self.numbers.insert(letter, number);
        }
        packed
    }

    fn places(&mut self, painted: &[(Letter, Cover)]) -> Vec<Option<[u32; 2]>> {
        painted.iter().map(|(_, cover)| place(&mut self.shelves, cover.size)).collect()
    }

    /// Makes room for `more` pixels beside the `shown` cells. None when that cannot be had.
    fn pack(&mut self, gpu: Gpu, sheets: &Sheets, more: u64, shown: &HashSet<usize>) -> Option<Packed> {
        let most = MOST.min(gpu.0.limits().max_texture_dimension_2d);
        let asked = more + shown.iter().map(|number| self.cells[*number].area()).sum::<u64>();
        // Half of it stays free for what comes, as long as it can be larger.
        let mut side = LEAST.min(most);
        while side < most && asked * 2 > area([side; 2]) { side = (side * 2).min(most); }
        if asked * 4 > area([side; 2]) * 3 { return None; }
        let (shelves, at) = self.keep(side, asked, shown);
        let sheet = sheet(gpu.0, sheets, side);
        let mut carry = gpu.0.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("ui letters") });
        let (mut cells, mut numbers) = (Vec::new(), Vec::with_capacity(self.cells.len()));
        for (cell, at) in self.cells.iter().zip(at) {
            numbers.push(at.map(|at| {
                let [width, height] = cell.size;
                if area(cell.size) > 0 {
                    carry.copy_texture_to_texture(self.sheet.window(cell.at), sheet.window(at), wgpu::Extent3d { width, height, depth_or_array_layers: 1 });
                }
                cells.push(Cell { at, ..*cell });
                cells.len() - 1
            }));
        }
        gpu.1.submit([carry.finish()]);
        // A letter that found no room may find some now.
        self.numbers.retain(|_, number| {
            *number = number.and_then(|number| numbers[number]);
            number.is_some()
        });
        (self.shelves, self.cells) = (shelves, cells);
        Some(Packed { before: std::mem::replace(&mut self.sheet, sheet), numbers })
    }

    /// Places for the cells that stay in a texture of that side: the shown ones, then those used last, while half of it
    /// stays free.
    fn keep(&self, side: u32, asked: u64, shown: &HashSet<usize>) -> (Shelves, Vec<Option<[u32; 2]>>) {
        let mut others: Vec<usize> = (0..self.cells.len()).filter(|number| !shown.contains(number)).collect();
        others.sort_by_key(|number| std::cmp::Reverse(self.cells[*number].used));
        let mut taken = asked;
        others.retain(|number| {
            taken += self.cells[*number].area();
            taken * 2 <= area([side; 2])
        });
        let mut stay: Vec<usize> = shown.iter().copied().collect();
        // Rows of letters of one height leave the least between them.
        for part in [&mut stay, &mut others] { part.sort_by_key(|number| (std::cmp::Reverse(self.cells[*number].size[1]), *number)); }
        let (mut shelves, mut at) = (Shelves::new(side - 1), vec![None; self.cells.len()]);
        for number in stay.into_iter().chain(others) { at[number] = place(&mut shelves, self.cells[number].size); }
        (shelves, at)
    }
}

fn sheet(device: &wgpu::Device, sheets: &Sheets, side: u32) -> Sheet {
    sheets.sheet(device, wgpu::TextureFormat::R8Unorm, [side; 2])
}

/// Room for a letter, with a free pixel on every side: its edge fades out into it where the GPU stretches it.
fn place(shelves: &mut Shelves, size: [u32; 2]) -> Option<[u32; 2]> {
    Some(shelves.take(size)?.map(|at| at + 1))
}

/// The pixels a letter takes, with the gap beside and below it.
fn area([width, height]: [u32; 2]) -> u64 {
    if width == 0 || height == 0 { return 0; }
    u64::from(width + 1) * u64::from(height + 1)
}
