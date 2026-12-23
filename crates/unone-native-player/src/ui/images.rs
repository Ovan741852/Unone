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

impl Rasterizer {
    /// Load an image catalog entry left for first use (on-demand packages).
    pub(super) fn ensure_image(&mut self, package: &Package, id: &str) -> R<()> {
        if let Some(source) = self.image_sources.get(id).cloned() {
            self.load_image(package, id, &source)?;
            self.image_sources.remove(id);
        }
        Ok(())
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
        let uri=self.images.get(asset).ok_or_else(||format!("UI_IMAGE_UNAVAILABLE: {asset}; native UI accepts PNG, JPEG, WebP, KTX2 or self-contained static SVG"))?;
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
            .map_err(|e| format!("{e}; node={id}; asset={asset}"))?;
        // One definition per leaf; every patch uses it.
        let def = leaf.index;
        *svg += &format!(
            "<defs><image id='slice{def}_0' width='{iw}' height='{ih}' xlink:href='{uri}'/></defs>"
        );
        for (s, d) in patches {
            *svg += &format!(
                "<svg x='{}' y='{}' width='{}' height='{}' viewBox='{} {} {} {}' preserveAspectRatio='none' overflow='hidden'><use xlink:href='#slice{def}_0'/></svg>",
                cx + d.x,
                cy + d.y,
                d.width,
                d.height,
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
    pub(super) fn image_batch_markup(&self, svg: &mut String, node_index: usize, quads: &[UiImageQuad], width: u32, height: u32) -> R<()> {
        let mut defined_images: BTreeMap<String, usize> = BTreeMap::new();
        // One colour-matrix filter per distinct (tint, crop). Its region is the
        // crop in image pixels, so the filter layer stays the size of what is
        // drawn rather than the whole atlas; the viewport clips the margin.
        let mut tints: BTreeMap<[u64; 7], usize> = BTreeMap::new();
        for (index, quad) in quads.iter().enumerate() {
            let asset = &quad.asset;
            let uri = self.images.get(asset).ok_or_else(|| format!("UI_IMAGE_UNAVAILABLE: {asset}; image_batch quad={index}; native UI accepts PNG, JPEG, WebP, KTX2 or self-contained static SVG"))?;
            let (iw, ih) = self.image_sizes[asset];
            let source = quad.source_for_size(iw, ih)
                .map_err(|e| format!("{e}; asset={asset}; quad={index}"))?;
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
            *svg += &format!(
                "<svg x='{}' y='{}' width='{}' height='{}' viewBox='{} {} {} {}' preserveAspectRatio='none' overflow='hidden' opacity='{}'><use xlink:href='#slice{node_index}_{image_id}'{filter}/></svg>",
                r.x*width as f64/100., (100.-r.y-r.height)*height as f64/100.,
                r.width*width as f64/100., r.height*height as f64/100.,
                source.x, source.y, source.width, source.height, quad.opacity.unwrap_or(1.));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
