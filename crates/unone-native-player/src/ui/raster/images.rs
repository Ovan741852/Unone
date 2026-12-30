//! The markup of image leaves and image batches.
use std::collections::BTreeMap;

use unone_engine::{UiImageFit, UiImageQuad, UiSlice};

use super::{LeafBox, Rasterizer};
use crate::R;

impl Rasterizer {
    /// An image leaf: a nine-slice as patches of one image definition, or
    /// the whole image fitted to the content box.
    pub(super) fn image_markup(&self, svg: &mut String, id: &str, asset: &str, fit: UiImageFit, slice: Option<&UiSlice>, leaf: &LeafBox) -> R<()> {
        // The app may still be downloading it; the node draws once it arrives.
        if self.catalog.on_its_way(asset) { return Ok(()); }
        let Some((uri, (iw, ih))) = self.catalog.picture(asset)? else { return Ok(()) };
        let [cx, cy, cw, ch] = leaf.content;
        let Some(slice) = slice else {
            let aspect = match fit {
                UiImageFit::Stretch => "none",
                UiImageFit::Cover => "xMidYMid slice",
                _ => "xMidYMid meet",
            };
            *svg += &format!(
                "<image x='{cx}' y='{cy}' width='{cw}' height='{ch}' preserveAspectRatio='{aspect}' xlink:href='{uri}'/>"
            );
            return Ok(());
        };
        let patches = slice
            .patches(
                iw,
                ih,
                cw.max(f64::EPSILON),
                ch.max(f64::EPSILON),
                leaf.surface_height,
            )
            .map_err(|e| format!("{e}; node={id}; asset={asset}"));
        let Some(patches) = self.catalog.leave_out(patches)? else { return Ok(()) };
        // One definition per leaf; every patch uses it.
        let def = leaf.index;
        *svg += &format!(
            "<defs><image id='slice{def}_0' width='{iw}' height='{ih}' xlink:href='{uri}'/></defs>"
        );
        // Two patches that meet inside a pixel would each cover part of it and let the background shine through.
        let snap = |edge: f64, start: f64, length: f64| {
            if edge <= 1e-6 || edge >= length - 1e-6 { start + edge } else { (start + edge).round() }
        };
        for (s, d) in patches {
            let (x0, x1) = (snap(d.x, cx, cw), snap(d.x + d.width, cx, cw));
            let (y0, y1) = (snap(d.y, cy, ch), snap(d.y + d.height, cy, ch));
            if x1 <= x0 || y1 <= y0 { continue; }
            *svg += &format!(
                "<svg x='{}' y='{}' width='{}' height='{}' viewBox='{} {} {} {}' preserveAspectRatio='none' overflow='hidden'><use xlink:href='#slice{def}_0'/></svg>",
                x0,
                y0,
                x1 - x0,
                y1 - y0,
                s.x,
                s.y,
                s.width,
                s.height
            );
        }
        Ok(())
    }

    /// An image batch: one image definition per asset, each quad a viewport
    /// onto it, tinted through a shared colour-matrix filter.
    pub(super) fn image_batch_markup(&self, svg: &mut String, node_index: usize, batch: &str, quads: &[UiImageQuad], width: u32, height: u32) -> R<()> {
        let mut defined_images: BTreeMap<String, usize> = BTreeMap::new();
        // One colour-matrix filter per distinct (tint, crop). Its region is the
        // crop in image pixels, so the filter layer stays the size of what is
        // drawn rather than the whole atlas; the viewport clips the margin.
        let mut tints: BTreeMap<[u64; 7], usize> = BTreeMap::new();
        for (index, quad) in quads.iter().enumerate() {
            let asset = &quad.asset;
            if self.catalog.on_its_way(asset) { continue; }
            let Some((uri, (iw, ih))) = self.catalog.picture(asset).map_err(|e| format!("{e}; quad={index}; batch={batch}"))? else { continue };
            let source = quad.source_for_size(iw, ih)
                .map_err(|e| format!("{e}; asset={asset}; quad={index}; batch={batch}"));
            let Some(source) = self.catalog.leave_out(source)? else { continue };
            let image_id = if let Some(id) = defined_images.get(asset) { *id } else {
                let id = defined_images.len();
                defined_images.insert(asset.clone(), id);
                *svg += &format!("<defs><image id='slice{node_index}_{id}' width='{iw}' height='{ih}' xlink:href='{uri}'/></defs>");
                id
            };
            // sRGB interpolation multiplies the stored colour values, as the
            // Web hosts do; alpha passes through the matrix unchanged.
            let filter = match quad.tint {
                Some([red, green, blue]) => {
                    let key = [red, green, blue, source.x, source.y, source.width, source.height].map(f64::to_bits);
                    let next = tints.len();
                    let id = *tints.entry(key).or_insert_with(|| {
                        *svg += &format!(
                            "<defs><filter id='tint{node_index}_{next}' filterUnits='userSpaceOnUse' x='{}' y='{}' width='{}' height='{}' color-interpolation-filters='sRGB'><feColorMatrix type='matrix' values='{red} 0 0 0 0 0 {green} 0 0 0 0 0 {blue} 0 0 0 0 0 1 0'/></filter></defs>",
                            source.x - 1., source.y - 1., source.width + 2., source.height + 2.);
                        next
                    });
                    format!(" filter='url(#tint{node_index}_{id})'")
                }
                None => String::new(),
            };
            let r = quad.rect;
            // The same map in the pixels of the picture, whose y runs down.
            let turned = quad.transform.map(|t| {
                let (w, h) = (f64::from(width), f64::from(height));
                format!("<g transform='matrix({} {} {} {} {} {})'>", t.a, -t.b * h / w, -t.c * w / h, t.d,
                    (t.c * 100. + t.tx) * w / 100., h - (t.d * 100. + t.ty) * h / 100.)
            });
            *svg += turned.as_deref().unwrap_or_default();
            *svg += &format!(
                "<svg x='{}' y='{}' width='{}' height='{}' viewBox='{} {} {} {}' preserveAspectRatio='none' overflow='hidden' opacity='{}'><use xlink:href='#slice{node_index}_{image_id}'{filter}/></svg>",
                r.x*width as f64/100., (100.-r.y-r.height)*height as f64/100.,
                r.width*width as f64/100., r.height*height as f64/100.,
                source.x, source.y, source.width, source.height, quad.opacity.unwrap_or(1.));
            if turned.is_some() { *svg += "</g>"; }
        }
        Ok(())
    }
}
