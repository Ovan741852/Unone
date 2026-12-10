//! UI images: the package's image catalog as data URIs, static SVG
//! validation, and the markup of image leaves and image batches.
use std::collections::BTreeMap;

use base64::Engine;
use unone_engine::{UiImageFit, UiImageQuad, UiSlice};

use super::raster::{LeafBox, Rasterizer};
use crate::{Package, R};

// Deliberately static, self-contained SVG. Reject features that would otherwise
// disappear silently or resolve outside the hash-verified content package.
pub(crate) fn validate_svg(bytes: &[u8], options: &resvg::usvg::Options<'_>) -> R<()> {
    if bytes.len() > 8 * 1024 * 1024 {
        return Err("UI_SVG_LIMIT: maximum 8 MiB".into());
    }
    let source = std::str::from_utf8(bytes).map_err(|e| format!("UI_SVG_INVALID: {e}"))?;
    let doc = roxmltree::Document::parse(source).map_err(|e| format!("UI_SVG_INVALID: {e}"))?;
    if doc.root_element().tag_name().name() != "svg" {
        return Err("UI_SVG_INVALID: expected svg root".into());
    }
    if doc.descendants().count() > 10000 {
        return Err("UI_SVG_LIMIT: maximum 10000 XML nodes".into());
    }
    for node in doc.descendants().filter(|n| n.is_element()) {
        let name = node.tag_name().name();
        if matches!(
            name,
            "script"
                | "foreignObject"
                | "animate"
                | "animateMotion"
                | "animateTransform"
                | "set"
                | "image"
                | "style"
        ) {
            return Err(format!(
                "UI_SVG_UNSUPPORTED: <{name}>; use static shapes/inline presentation attributes or a PNG companion"
            ));
        }
        for a in node.attributes() {
            if a.name().starts_with("on") {
                return Err(format!("UI_SVG_UNSUPPORTED: event attribute {}", a.name()));
            }
            if a.name() == "href" && !a.value().starts_with('#') {
                return Err("UI_SVG_EXTERNAL_RESOURCE: href must be an internal #id".into());
            }
            let value = a.value();
            if value.contains('\\') || value.to_ascii_lowercase().contains("@import") {
                return Err("UI_SVG_UNSUPPORTED: CSS escapes/imports".into());
            }
            let mut rest = value;
            while let Some(at) = rest.to_ascii_lowercase().find("url(") {
                rest = &rest[at + 4..];
                let end = rest.find(')').ok_or("UI_SVG_INVALID: unterminated url()")?;
                let url = rest[..end].trim().trim_matches(['\'', '"']);
                if !url.starts_with('#') {
                    return Err(
                        "UI_SVG_EXTERNAL_RESOURCE: url() must reference an internal #id".into(),
                    );
                }
                rest = &rest[end + 1..];
            }
        }
    }
    resvg::usvg::Tree::from_data(bytes, options).map_err(|e| format!("UI_SVG_INVALID: {e}"))?;
    Ok(())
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

    /// Catalog one texture as a data URI with its size. PNG, JPEG and static
    /// SVG are drawable; other formats and unreadable JPEGs are skipped.
    pub(super) fn load_image(&mut self, package: &Package, id: &str, source: &str) -> R<()> {
        let bytes = package.get(&format!("content/{source}"))?;
        let mime = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            let reader = png::Decoder::new(std::io::Cursor::new(bytes))
                .read_info()
                .map_err(|e| format!("UI_IMAGE_INVALID: asset={id}; {e}"))?;
            self.image_sizes.insert(
                id.to_string(),
                (reader.info().width as f64, reader.info().height as f64),
            );
            "image/png"
        } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
            let reader = image::ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::Jpeg);
            // This catalog includes world textures too. An unreadable JPEG
            // is unavailable to UI nodes without blocking unrelated UI.
            let Ok((width, height)) = reader.into_dimensions() else { return Ok(()) };
            self.image_sizes.insert(id.into(), (f64::from(width), f64::from(height)));
            "image/jpeg"
        } else if source.to_ascii_lowercase().ends_with(".svg") {
            validate_svg(bytes, &self.options)
                .map_err(|e| format!("{e}; asset={id}; source={source}"))?;
            let tree =
                resvg::usvg::Tree::from_data(bytes, &self.options).map_err(|e| e.to_string())?;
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
        let uri=self.images.get(asset).ok_or_else(||format!("UI_IMAGE_UNAVAILABLE: {asset}; native UI accepts PNG, JPEG or self-contained static SVG"))?;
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
        *svg += &format!(
            "<defs><image id='slice0' width='{iw}' height='{ih}' xlink:href='{uri}'/></defs>"
        );
        for (s, d) in patches {
            *svg += &format!(
                "<svg x='{}' y='{}' width='{}' height='{}' viewBox='{} {} {} {}' preserveAspectRatio='none' overflow='hidden'><use xlink:href='#slice0'/></svg>",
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
            let uri = self.images.get(asset).ok_or_else(|| format!("UI_IMAGE_UNAVAILABLE: {asset}; image_batch quad={index}; native UI accepts PNG, JPEG or self-contained static SVG"))?;
            let (iw, ih) = self.image_sizes[asset];
            let source = quad.source_for_size(iw, ih)
                .map_err(|e| format!("{e}; asset={asset}; quad={index}"))?;
            let image_id = if let Some(id) = defined_images.get(asset) { *id } else {
                let id = defined_images.len();
                defined_images.insert(asset.clone(), id);
                *svg += &format!("<defs><image id='slice{id}' width='{iw}' height='{ih}' xlink:href='{uri}'/></defs>");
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
                "<svg x='{}' y='{}' width='{}' height='{}' viewBox='{} {} {} {}' preserveAspectRatio='none' overflow='hidden' opacity='{}'><use xlink:href='#slice{image_id}'{filter}/></svg>",
                r.x*width as f64/100., (100.-r.y-r.height)*height as f64/100.,
                r.width*width as f64/100., r.height*height as f64/100.,
                source.x, source.y, source.width, source.height, quad.opacity.unwrap_or(1.));
        }
        Ok(())
    }
}
