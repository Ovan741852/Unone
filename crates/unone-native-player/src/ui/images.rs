//! UI images: the package's image catalog as data URIs and the markup of
//! image leaves and image batches.
use std::collections::BTreeMap;

use base64::Engine;
use unone_engine::{UiImageFit, UiImageQuad, UiSlice};

use super::raster::{LeafBox, Rasterizer};
use crate::ktx2;
use super::svg::parse_static_svg;
use crate::{Package, R};

/// JPEG and WebP by their first bytes, with the MIME type the rasterizer reads.
fn photo_format(bytes: &[u8]) -> Option<(image::ImageFormat, &'static str)> {
    if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        return Some((image::ImageFormat::Jpeg, "image/jpeg"));
    }
    (bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP")).then_some((image::ImageFormat::WebP, "image/webp"))
}

/// A picture the embedding app supplies while the game runs (a downloaded cover, an avatar).
pub(crate) const HOST_IMAGE: &str = "host://";
const HOST_IMAGE_MAX: usize = 128;
const HOST_IMAGE_MAX_BYTES: usize = 2 << 20;
const HOST_IMAGE_MAX_SIDE: u32 = 2048;

/// The MIME type and size of a readable PNG, JPEG or WebP.
#[cfg(any(embedded, test))]
fn picture_info(bytes: &[u8]) -> Option<(&'static str, (u32, u32))> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        let reader = png::Decoder::new(std::io::Cursor::new(bytes)).read_info().ok()?;
        return Some(("image/png", (reader.info().width, reader.info().height)));
    }
    let (format, mime) = photo_format(bytes)?;
    let size = image::ImageReader::with_format(std::io::Cursor::new(bytes), format).into_dimensions().ok()?;
    Some((mime, size))
}

impl Rasterizer {
    /// Add, replace or (with no bytes) remove a `host://` picture. False when the id or the picture is refused.
    #[cfg(any(embedded, test))]
    pub(super) fn set_host_image(&mut self, id: &str, bytes: &[u8]) -> bool {
        if !id.starts_with(HOST_IMAGE) || id.len() == HOST_IMAGE.len() || id.len() > 256 { return false; }
        if bytes.is_empty() {
            self.image_sizes.remove(id);
            return self.images.remove(id).is_some();
        }
        let held = self.images.keys().filter(|key| key.starts_with(HOST_IMAGE)).count();
        if bytes.len() > HOST_IMAGE_MAX_BYTES || (held >= HOST_IMAGE_MAX && !self.images.contains_key(id)) { return false; }
        let Some((mime, (width, height))) = picture_info(bytes) else { return false };
        if width.max(height) > HOST_IMAGE_MAX_SIDE { return false; }
        self.image_sizes.insert(id.into(), (f64::from(width), f64::from(height)));
        self.images.insert(id.into(), format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes)));
        true
    }

    /// Load an image catalog entry left for first use (on-demand packages).
    pub(super) fn ensure_image(&mut self, package: &Package, id: &str) -> R<()> {
        if let Some(source) = self.image_sources.get(id).cloned() {
            if package.arriving(&format!("content/{source}")) {
                self.coming.insert(id.into());
                return Ok(());
            }
            self.coming.remove(id);
            // A file that cannot be read is told once, not again with every page.
            self.image_sources.remove(id);
            self.load_image(package, id, &source)?;
        }
        Ok(())
    }

    /// The pictures shown nodes lack that the app has downloaded since, now readable.
    pub(super) fn arrived(&mut self, package: &Package) -> R<Vec<String>> {
        let here: Vec<String> = self.coming.iter()
            .filter(|id| self.image_sources.get(*id).is_none_or(|source| !package.arriving(&format!("content/{source}"))))
            .cloned().collect();
        for id in &here {
            let read = self.ensure_image(package, id);
            self.left_out.take(read)?;
        }
        Ok(here)
    }

    /// The files `arrived` waits for.
    #[cfg(any(embedded, test))]
    pub(super) fn coming_files(&self) -> Vec<String> {
        self.coming.iter().filter_map(|id| self.image_sources.get(id)).map(|source| format!("content/{source}")).collect()
    }

    /// Whether the app still has to supply or download this picture; a node shows nothing of it until then.
    pub(super) fn on_its_way(&self, id: &str) -> bool {
        !self.images.contains_key(id) && (id.starts_with(HOST_IMAGE) || self.coming.contains(id))
    }

    /// A picture that is here, or None for one to leave out.
    pub(super) fn picture(&self, asset: &str) -> R<Option<&String>> {
        self.left_out.take(self.images.get(asset).ok_or_else(|| format!("UI_IMAGE_UNAVAILABLE: {asset}; native UI accepts PNG, JPEG, WebP, KTX2 or self-contained static SVG")))
    }

    /// Whether an image is read only when the UI first shows it: a KTX2 file is
    /// made for the GPU, and turning a world texture into pixels here is wasted.
    pub(super) fn waits_for_use(package: &Package, source: &str) -> R<bool> {
        Ok(ktx2::is_ktx2(package.get(&format!("content/{source}"))?))
    }

    /// Catalog one texture as a data URI with its size. PNG, JPEG, WebP, KTX2
    /// and static SVG are drawable; other formats and unreadable photos are skipped.
    pub(super) fn load_image(&mut self, package: &Package, id: &str, source: &str) -> R<()> {
        let bytes = package.get(&format!("content/{source}"))?;
        let decoded = if ktx2::is_ktx2(bytes) { Some(ktx2::to_png(bytes).map_err(|e| format!("{e}; asset={id}"))?) } else { None };
        let bytes = decoded.as_deref().unwrap_or(bytes);
        let mime = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            let reader = png::Decoder::new(std::io::Cursor::new(bytes))
                .read_info()
                .map_err(|e| format!("UI_IMAGE_INVALID: asset={id}; {e}"))?;
            self.image_sizes.insert(
                id.to_string(),
                (reader.info().width as f64, reader.info().height as f64),
            );
            "image/png"
        } else if let Some((format, mime)) = photo_format(bytes) {
            let reader = image::ImageReader::with_format(std::io::Cursor::new(bytes), format);
            // This catalog includes world textures too. An unreadable JPEG or
            // WebP is unavailable to UI nodes without blocking unrelated UI.
            let Ok((width, height)) = reader.into_dimensions() else { return Ok(()) };
            self.image_sizes.insert(id.into(), (f64::from(width), f64::from(height)));
            mime
        } else if source.to_ascii_lowercase().ends_with(".svg") {
            let tree = parse_static_svg(bytes, &self.options, "UI_SVG")
                .map_err(|e| format!("{e}; asset={id}; source={source}"))?;
            self.image_sizes.insert(
                id.to_string(),
                (tree.size().width() as f64, tree.size().height() as f64),
            );
            "image/svg+xml"
        } else {
            return Ok(());
        };
        self.images.insert(
            id.into(),
            format!(
                "data:{mime};base64,{}",
                base64::engine::general_purpose::STANDARD.encode(bytes)
            ),
        );
        Ok(())
    }

    /// An image leaf: a nine-slice as patches of one image definition, or
    /// the whole image fitted to the content box.
    pub(super) fn image_markup(&self, svg: &mut String, id: &str, asset: &str, fit: UiImageFit, slice: Option<&UiSlice>, leaf: &LeafBox) -> R<()> {
        // The app may still be downloading it; the node draws once it arrives.
        if self.on_its_way(asset) { return Ok(()); }
        let Some(uri) = self.picture(asset)? else { return Ok(()) };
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
        let (iw, ih) = self.image_sizes[asset];
        let patches = slice
            .patches(
                iw,
                ih,
                cw.max(f64::EPSILON),
                ch.max(f64::EPSILON),
                leaf.surface_height,
            )
            .map_err(|e| format!("{e}; node={id}; asset={asset}"));
        let Some(patches) = self.left_out.take(patches)? else { return Ok(()) };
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
            if self.on_its_way(asset) { continue; }
            let Some(uri) = self.picture(asset).map_err(|e| format!("{e}; quad={index}; batch={batch}"))? else { continue };
            let (iw, ih) = self.image_sizes[asset];
            let source = quad.source_for_size(iw, ih)
                .map_err(|e| format!("{e}; asset={asset}; quad={index}; batch={batch}"));
            let Some(source) = self.left_out.take(source)? else { continue };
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_host_picture_draws_once_the_app_supplies_it() {
        let package = Package { on_demand: None, digest: String::new(), files: BTreeMap::from([
            ("content/assets.json".into(), br#"{"assets":[]}"#.to_vec()), ("content/presentation.json".into(), b"{}".to_vec())]) };
        let mut raster = Rasterizer::new(&package).unwrap();
        let tree = unone_engine::UiTree::from_json(serde_json::json!({"kind":"screen","id":"s","node":"s","children":[
            {"kind":"image","id":"cover","asset":"host://cover","fit":"stretch","rect":{"x":0,"y":0,"width":100,"height":100}}]})).unwrap();
        assert!(raster.rasterize_tree(&tree, 4, 4).unwrap().iter().all(|&byte| byte == 0), "nothing until it arrives");
        let mut jpeg = Vec::new();
        image::RgbImage::from_pixel(8, 8, image::Rgb([255, 0, 0]))
            .write_to(&mut std::io::Cursor::new(&mut jpeg), image::ImageFormat::Jpeg).unwrap();
        assert!(!raster.set_host_image("asset://cover", &jpeg) && !raster.set_host_image("host://", &jpeg));
        assert!(!raster.set_host_image("host://cover", b"<html>") && !raster.set_host_image("host://cover", &[]));
        assert!(raster.set_host_image("host://cover", &jpeg));
        assert!(raster.rasterize_tree(&tree, 4, 4).unwrap().chunks(4).all(|p| p[0] > 240 && p[2] < 15 && p[3] == 255));
        for n in 1..HOST_IMAGE_MAX { assert!(raster.set_host_image(&format!("host://{n}"), &jpeg)); }
        assert!(!raster.set_host_image("host://more", &jpeg), "bounded");
        assert!(raster.set_host_image("host://cover", &[]) && raster.set_host_image("host://more", &jpeg));
    }

    #[test]
    fn a_picture_still_being_downloaded_leaves_its_place_empty() {
        let card = std::rc::Rc::new(std::cell::RefCell::new(None::<Vec<u8>>));
        let disk = std::rc::Rc::clone(&card);
        let mut package = Package { on_demand: None, digest: String::new(), files: BTreeMap::from([
            ("content/assets.json".into(), br#"{"assets":[{"kind":"texture2d","id":"asset://card","source":"card.png"}]}"#.to_vec()),
            ("content/presentation.json".into(), b"{}".to_vec())]) };
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(8, 8, image::Rgba([255, 0, 0, 255]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        package.on_demand = Some(crate::package::OnDemandFiles::one("content/card.png", &png, move |_| {
            disk.borrow().clone().ok_or_else(|| crate::package::ARRIVING.into())
        }));
        let mut raster = Rasterizer::new(&package).unwrap();
        raster.ensure_image(&package, "asset://card").unwrap();
        let tree = unone_engine::UiTree::from_json(serde_json::json!({"kind":"screen","id":"s","node":"s","children":[
            {"kind":"image","id":"card","asset":"asset://card","fit":"stretch","rect":{"x":0,"y":0,"width":100,"height":100}}]})).unwrap();
        assert!(raster.rasterize_tree(&tree, 4, 4).unwrap().iter().all(|&byte| byte == 0));
        assert!(raster.arrived(&package).unwrap().is_empty());
        *card.borrow_mut() = Some(png);
        assert_eq!(raster.arrived(&package).unwrap(), ["asset://card"]);
        assert!(raster.coming_files().is_empty() && raster.coming.is_empty() && raster.rasterize_tree(&tree, 4, 4).unwrap().chunks(4).all(|p| p == [255, 0, 0, 255]));
    }

    #[test]
    fn a_ktx2_picture_is_read_when_the_ui_first_shows_it_and_stands_upright() {
        let package = Package { on_demand: None, digest: String::new(), files: BTreeMap::from([
            ("content/assets.json".into(), br#"{"assets":[{"kind":"texture2d","id":"asset://card","source":"card.ktx2"}]}"#.to_vec()),
            ("content/presentation.json".into(), b"{}".to_vec()),
            ("content/card.ktx2".into(), ktx2::tests::SQUARE.to_vec()),
        ]) };
        let mut raster = Rasterizer::new(&package).unwrap();
        assert!(raster.images.is_empty(), "a world texture costs the UI nothing");
        raster.ensure_image(&package, "asset://card").unwrap();
        assert_eq!(raster.image_sizes["asset://card"], (8., 8.));
        let tree = unone_engine::UiTree::from_json(serde_json::json!({"kind":"screen","id":"s","node":"s","children":[
            {"kind":"image","id":"card","asset":"asset://card","fit":"stretch","rect":{"x":0,"y":0,"width":100,"height":100}}]})).unwrap();
        let surface = raster.rasterize_tree(&tree, 16, 16).unwrap();
        let pixel = |y: usize| &surface[(y * 16 + 8) * 4..][..4];
        assert!(pixel(2)[0] > 240 && pixel(2)[2] < 15, "red on top: {:?}", pixel(2));
        assert!(pixel(13)[2] > 240 && pixel(13)[0] < 15, "blue below: {:?}", pixel(13));
    }
}
