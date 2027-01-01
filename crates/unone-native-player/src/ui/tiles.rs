//! Leaves the processor rasters, each in its own tile of a GPU atlas. A leaf rasters again only when its look (see
//! `looks`) changes or its tile moves: the atlas side changed, or the atlas was packed again. A changing leaf rasters
//! and uploads its own small tile, not the whole screen.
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
    pub(super) fn raster(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, sheets: &Sheets, raster: &Rasterizer, live: &[Tiled], surface: [u32; 2]) -> R<u64> {
        let side = surface[0].max(surface[1]).next_power_of_two().clamp(1024, 4096.min(device.limits().max_texture_dimension_2d));
        self.ensure_atlas(device, sheets, side);
        self.release_others(live);
        let stale = self.place(device, sheets, live);
        self.upload(queue, raster, live, &stale, surface)
    }

    /// A new atlas side starts the atlas and every tile over.
    fn ensure_atlas(&mut self, device: &wgpu::Device, sheets: &Sheets, side: u32) {
        if self.atlas.as_ref().is_none_or(|atlas| atlas.shelves.side() != side) {
            let sheet = sheets.sheet(device, wgpu::TextureFormat::Rgba8UnormSrgb, [side, side]);
            *self = Self { atlas: Some(Atlas { sheet, shelves: Shelves::new(side) }), ..Default::default() };
        }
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
    fn place(&mut self, device: &wgpu::Device, sheets: &Sheets, live: &[Tiled]) -> Vec<usize> {
        // Packing again rasters every atlas leaf anew, so it waits until the
        // space it frees could hold what found no room; a full atlas would
        // otherwise pack again on every change.
        let overflow = self.reuse_or_allocate(live);
        if overflow > 0 && self.wasted >= overflow {
            self.repack(live);
        }
        self.place_misfits(device, sheets, live);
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
    fn reuse_or_allocate(&mut self, live: &[Tiled]) -> u64 {
        let side = self.atlas.as_ref().map_or(0, |atlas| atlas.shelves.side());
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
                None if item.size[0] <= side && item.size[1] <= side => overflow += area(item.size),
                None => {}
            }
        }
        overflow
    }

    /// Pack the atlas again from empty with only the live leaves; tiles with
    /// a texture of their own stay.
    fn repack(&mut self, live: &[Tiled]) {
        if let Some(atlas) = &mut self.atlas { atlas.shelves.clear(); }
        self.wasted = 0;
        self.held.retain(|_, tile| tile.own.is_some());
        for Tiled { leaf: item, .. } in live {
            if !self.held.contains_key(&item.slot) {
                if let Some(at) = self.allocate(item.size) {
                    self.held.insert(item.slot.clone(), Tile::new(None, at, item.size));
                }
            }
        }
    }

    /// A leaf with no usable tile (larger than the atlas, or no room even
    /// after packing again) gets a texture of its own, sized to it.
    fn place_misfits(&mut self, device: &wgpu::Device, sheets: &Sheets, live: &[Tiled]) {
        for Tiled { leaf: item, look, .. } in live {
            let usable = self.held.get(&item.slot).is_some_and(|tile| tile.look.as_ref() == Some(look) || match tile.own {
                Some(_) => tile.capacity == item.size,
                None => tile.holds(item.size),
            });
            if !usable {
                let own = sheets.sheet(device, wgpu::TextureFormat::Rgba8UnormSrgb, item.size);
                self.held.insert(item.slot.clone(), Tile::new(Some(own), [0, 0], item.size));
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
        let tile = self.held.get_mut(&leaf.slot).expect("placed tile");
        tile.look = Some(look);
        let side = self.atlas.as_ref().expect("atlas").shelves.side();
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

    pub(super) fn atlas(&self) -> Option<&Sheet> {
        self.atlas.as_ref().map(|atlas| &atlas.sheet)
    }

    pub(super) fn own(&self, slot: &str) -> Option<&Sheet> {
        self.held.get(slot).and_then(|tile| tile.own.as_ref())
    }
}

/// The pixels of a window.
fn area([width, height]: [u32; 2]) -> u64 {
    u64::from(width) * u64::from(height)
}
