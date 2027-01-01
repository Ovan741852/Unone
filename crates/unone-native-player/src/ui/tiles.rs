//! Leaves the processor rasters, each in its own tile of a GPU atlas. A leaf rasters again only when its look (see
//! `looks`) changes. A changing leaf rasters and uploads its own small tile, not the whole screen.
//!
//! The atlas is as large as what it holds asks for. Packing it again makes a new one and lets the GPU carry over what
//! is there, so that neither growing nor shrinking rasters anything twice.
use std::collections::BTreeMap;

use super::{looks::{Look, Tiled}, quads::{Instance, Sheet, Sheets}, raster::Rasterizer, shelves::Shelves};
use crate::{R, beside::share};

pub(super) struct Tile {
    /// None: a window of the shared atlas at `at`. Some: a texture of its
    /// own, for a leaf larger than the atlas or one that found no room even
    /// after the atlas was packed again.
    own: Option<Sheet>,
    at: [u32; 2],
    capacity: [u32; 2],
    /// The look last rastered here.
    look: Option<Look>,
    /// The window rastered here: its size, and where the leaf's corner lay in it.
    size: [u32; 2],
    inset: [f64; 2],
}

impl Tile {
    fn new(own: Option<Sheet>, at: [u32; 2], capacity: [u32; 2]) -> Self {
        Self { own, at, capacity, look: None, size: capacity, inset: [0.; 2] }
    }

    fn holds(&self, [width, height]: [u32; 2]) -> bool {
        self.capacity[0] >= width && self.capacity[1] >= height
    }
}

struct Atlas {
    sheet: Sheet,
    shelves: Shelves,
}

/// The sides of an atlas.
const LEAST: u32 = 1024;
const MOST: u32 = 4096;
/// A newly packed atlas has as much room again as its leaves take. One with this many times their room is too large.
const SPARE: u64 = 2;
const TOO_LARGE: u64 = 16;

/// The GPU and what makes a texture on it.
#[derive(Clone, Copy)]
pub(super) struct Workshop<'a> {
    pub(super) device: &'a wgpu::Device,
    pub(super) queue: &'a wgpu::Queue,
    pub(super) sheets: &'a Sheets,
}

impl Workshop<'_> {
    fn sheet(&self, size: [u32; 2]) -> Sheet {
        self.sheets.sheet(self.device, wgpu::TextureFormat::Rgba8UnormSrgb, size)
    }
}

#[derive(Default)]
pub(super) struct Tiles {
    atlas: Option<Atlas>,
    /// Atlas pixels freed or outgrown since it was last packed. Packing
    /// again waits until they could hold the leaves that found no room.
    wasted: u64,
    held: BTreeMap<String, Tile>,
}

/// The pixels of the stale leaves, in their order. A new page brings dozens of
/// leaves, each with its own picture to decode and scale, so the processor's
/// cores share them: a leaf depends on nothing but the read-only rasterizer.
fn raster_leaves(raster: &Rasterizer, live: &[Tiled], stale: &[usize], surface: [u32; 2]) -> Vec<R<Vec<u8>>> {
    share(stale, |&i| {
        let item = &live[i].leaf;
        raster.leaf(item.index, item.node, surface, item.origin, item.size)
    })
}

impl Tiles {
    #[cfg(test)]
    pub(super) fn wasted(&self) -> u64 {
        self.wasted
    }

    /// Raster what looks different from before into its tile. Returns the uploaded bytes.
    pub(super) fn raster(&mut self, shop: Workshop, raster: &Rasterizer, live: &[Tiled], surface: [u32; 2]) -> R<u64> {
        let most = surface[0].max(surface[1]).next_power_of_two().clamp(LEAST, MOST.min(shop.device.limits().max_texture_dimension_2d));
        self.release_others(live);
        let stale = self.place(shop, live, most);
        self.upload(shop.queue, raster, live, &stale, surface)
    }

    fn side(&self) -> u32 {
        self.atlas.as_ref().map_or(0, |atlas| atlas.shelves.side())
    }

    /// Tiles of leaves that are not `live` any more are free.
    fn release_others(&mut self, live: &[Tiled]) {
        let slots: std::collections::BTreeSet<&str> = live.iter().map(|item| item.leaf.slot.as_str()).collect();
        let gone = self.held.iter().filter(|(slot, tile)| tile.own.is_none() && !slots.contains(slot.as_str()));
        self.wasted += gone.map(|(_, tile)| area(tile.capacity)).sum::<u64>();
        self.held.retain(|slot, _| slots.contains(slot.as_str()));
    }

    /// Give every live leaf a tile; return the leaves whose tile is stale
    /// (new, moved, or rastered from another look).
    fn place(&mut self, shop: Workshop, live: &[Tiled], most: u32) -> Vec<usize> {
        let overflow = self.reuse_or_allocate(live, most);
        // The largest atlas packs again only if the space that frees could hold what found no room; a full one would
        // otherwise do it on every change.
        if self.atlas.is_none() || overflow > 0 && (self.side() < most || self.wasted >= overflow) {
            self.pack(shop, self.windows(live, most));
        } else if self.side() > LEAST && self.asked(live) * TOO_LARGE <= square(self.side()) {
            let windows = self.windows(live, most);
            if windows.0.side() < self.side() { self.pack(shop, windows); }
        }
        self.place_misfits(shop, live);
        live.iter()
            .enumerate()
            .filter(|(_, item)| self.held[&item.leaf.slot].look.as_ref() != Some(&item.look))
            .map(|(i, _)| i)
            .collect()
    }

    fn allocate(&mut self, size: [u32; 2]) -> Option<[u32; 2]> {
        self.atlas.as_mut()?.shelves.take(size)
    }

    /// An unchanged leaf keeps its tile, and a changed atlas leaf keeps its
    /// window while it fits; the rest get a new atlas window. A changed leaf
    /// leaving the atlas window it had wastes that window. Returns the pixels
    /// of the leaves that found no room but would fit an empty atlas.
    fn reuse_or_allocate(&mut self, live: &[Tiled], most: u32) -> u64 {
        let mut overflow = 0;
        for Tiled { leaf: item, look, .. } in live {
            if let Some(tile) = self.held.get(&item.slot) {
                if tile.look.as_ref() == Some(look) || (tile.own.is_none() && tile.holds(item.size)) {
                    continue;
                }
                if tile.own.is_none() { self.wasted += area(tile.capacity); }
            }
            match self.allocate(item.size) {
                Some(at) => {
                    self.held.insert(item.slot.clone(), Tile::new(None, at, item.size));
                }
                None if item.size.iter().all(|pixels| *pixels <= most) => overflow += area(item.size),
                None => {}
            }
        }
        overflow
    }

    /// The leaves for the atlas: all but those that show what is on a texture of their own.
    fn for_atlas<'a>(&self, live: &'a [Tiled<'a>]) -> Vec<&'a Tiled<'a>> {
        live.iter().filter(|item| self.held.get(&item.leaf.slot).is_none_or(|tile| tile.own.is_none() || tile.look.as_ref() != Some(&item.look))).collect()
    }

    /// The pixels they take.
    fn asked(&self, live: &[Tiled]) -> u64 {
        self.for_atlas(live).iter().map(|item| area(item.leaf.size)).sum()
    }

    /// The smallest atlas that suits the leaves, and where each of them goes in it. The largest may not hold them all.
    fn windows<'a>(&self, live: &'a [Tiled<'a>], most: u32) -> (Shelves, Vec<(&'a Tiled<'a>, [u32; 2])>) {
        let (leaves, asked) = (self.for_atlas(live), self.asked(live));
        let mut side = LEAST.min(most);
        loop {
            let mut shelves = Shelves::new(side);
            let windows: Vec<_> = leaves.iter().filter_map(|item| Some((*item, shelves.take(item.leaf.size)?))).collect();
            if side >= most || windows.len() == leaves.len() && asked * SPARE <= square(side) {
                return (shelves, windows);
            }
            side = (side * 2).min(most);
        }
    }

    /// Makes the atlas anew with these windows. What is rastered already goes along; tiles with a texture of their own
    /// stay where they are.
    fn pack(&mut self, shop: Workshop, (shelves, windows): (Shelves, Vec<(&Tiled, [u32; 2])>)) {
        let sheet = shop.sheet([shelves.side(); 2]);
        let mut carry = shop.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("ui tiles") });
        let mut before = std::mem::take(&mut self.held);
        for (item, at) in windows {
            let old = before.remove(&item.leaf.slot);
            let mut tile = Tile::new(None, at, item.leaf.size);
            if let (Some(old), Some(atlas)) = (old.filter(|old| old.own.is_none() && old.look.as_ref() == Some(&item.look)), &self.atlas) {
                carry.copy_texture_to_texture(atlas.sheet.window(old.at), sheet.window(at), wgpu::Extent3d { width: old.size[0], height: old.size[1], depth_or_array_layers: 1 });
                (tile.look, tile.size, tile.inset) = (old.look, old.size, old.inset);
            }
            self.held.insert(item.leaf.slot.clone(), tile);
        }
        self.held.extend(before.into_iter().filter(|(_, tile)| tile.own.is_some()));
        shop.queue.submit([carry.finish()]);
        (self.atlas, self.wasted) = (Some(Atlas { sheet, shelves }), 0);
    }

    /// A leaf with no usable tile (larger than the atlas, or no room even
    /// after packing again) gets a texture of its own, sized to it.
    fn place_misfits(&mut self, shop: Workshop, live: &[Tiled]) {
        for Tiled { leaf: item, look, .. } in live {
            let usable = self.held.get(&item.slot).is_some_and(|tile| tile.look.as_ref() == Some(look) || match tile.own {
                Some(_) => tile.capacity == item.size,
                None => tile.holds(item.size),
            });
            if !usable {
                self.held.insert(item.slot.clone(), Tile::new(Some(shop.sheet(item.size)), [0, 0], item.size));
            }
        }
    }

    /// Raster the stale leaves and upload each into its tile.
    fn upload(&mut self, queue: &wgpu::Queue, raster: &Rasterizer, live: &[Tiled], stale: &[usize], surface: [u32; 2]) -> R<u64> {
        let mut bytes = 0;
        for (&i, pixels) in stale.iter().zip(raster_leaves(raster, live, stale, surface)) {
            let (item, pixels) = (&live[i].leaf, pixels?);
            let tile = self.held.get_mut(&item.slot).expect("placed tile");
            tile.own.as_ref().unwrap_or(&self.atlas.as_ref().expect("atlas").sheet).write(queue, tile.at, item.size, &pixels);
            bytes += pixels.len() as u64;
            tile.look = None;
            tile.size = item.size;
            tile.inset = item.inset();
        }
        Ok(bytes)
    }

    /// Raster every leaf that shows the picture `id` again.
    pub(super) fn show_again(&mut self, id: &str) {
        for tile in self.held.values_mut() {
            tile.look.take_if(|look| look.shows(id));
        }
    }

    /// Where a leaf's tile goes on the surface, and whether it has a texture of its own; it holds that look from now on.
    pub(super) fn lay(&mut self, Tiled { leaf, look, strength }: Tiled, surface: [u32; 2]) -> (bool, Instance) {
        let side = self.side();
        let tile = self.held.get_mut(&leaf.slot).expect("placed tile");
        tile.look = Some(look);
        let (texture, at) = if tile.own.is_some() { (tile.capacity, [0, 0]) } else { ([side, side], tile.at) };
        let ([w, h], [tw, th], [u, v]) = (tile.size.map(f64::from), texture.map(f64::from), at.map(f64::from));
        let [x, y] = leaf.pixel(tile.inset);
        let window = [u / tw, v / th, (u + w) / tw, (v + h) / th];
        (tile.own.is_some(), Instance::tile(surface, [x, y, w, h], window, strength))
    }

    /// Every texture with leaves on it.
    pub(super) fn textures(&self) -> impl Iterator<Item = &wgpu::Texture> + Clone {
        self.atlas().into_iter().chain(self.held.values().filter_map(|tile| tile.own.as_ref())).map(|sheet| &sheet.texture)
    }

    /// The atlas: its side, how far down its rows reach, and the pixels of the tiles that are shown.
    pub(super) fn room(&self) -> Option<serde_json::Value> {
        let shown: u64 = self.held.values().filter(|tile| tile.own.is_none()).map(|tile| area(tile.capacity)).sum();
        self.atlas.as_ref().map(|Atlas { shelves, .. }| serde_json::json!({ "side": shelves.side(), "rows_to": shelves.top(), "shown_pixels": shown }))
    }

    pub(super) fn atlas(&self) -> Option<&Sheet> {
        self.atlas.as_ref().map(|atlas| &atlas.sheet)
    }

    pub(super) fn own(&self, slot: &str) -> Option<&Sheet> {
        self.held.get(slot).and_then(|tile| tile.own.as_ref())
    }
}

fn square(side: u32) -> u64 {
    area([side; 2])
}

/// The pixels of a window.
fn area([width, height]: [u32; 2]) -> u64 {
    u64::from(width) * u64::from(height)
}
