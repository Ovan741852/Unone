//! Rasterizing UI leaves: the fonts and image catalog, each leaf's SVG
//! markup in surface pixels, and the raster of a window of that markup.
use std::collections::BTreeMap;

use unone_engine::{UiNode, UiStyle};

use crate::{Package, R};

/// The fonts and images UI leaves draw with, and the markup and raster of
/// leaves.
pub(super) struct Rasterizer {
    /// Drawable images by asset id, as data URIs.
    pub(super) images: BTreeMap<String, String>,
    /// Image sizes in pixels by asset id.
    pub(super) image_sizes: BTreeMap<String, (f64, f64)>,
    /// Images not loaded yet (on-demand packages): asset id to source path.
    pub(super) image_sources: BTreeMap<String, String>,
    pub(super) options: resvg::usvg::Options<'static>,
    /// The default font family.
    pub(super) family: String,
    /// Pictures of shown nodes that the app is still downloading.
    pub(super) coming: std::collections::BTreeSet<String>,
    /// Pictures that cannot be drawn: an error, or left out of a released game.
    pub(super) left_out: crate::recovery::LeftOut,
}

fn load_font(
    options: &mut resvg::usvg::Options<'_>,
    package: &Package,
    path: &str,
    alias: Option<(&str, u16)>,
) -> R<()> {
    if !crate::safe_package_path(path) {
        return Err("UI_FONT_PATH_INVALID".into());
    }
    let bytes = package.get(&format!("content/{path}"))?;
    if !(bytes.starts_with(b"\0\x01\0\0")
        || bytes.starts_with(b"OTTO")
        || (alias.is_none() && bytes.starts_with(b"ttcf")))
    {
        return Err(format!(
            "UI_FONT_FORMAT_UNSUPPORTED: {path}; package a TTF or OTF font"
        ));
    }
    let db = options.fontdb_mut();
    let ids = db.load_font_source(resvg::usvg::fontdb::Source::Binary(std::sync::Arc::new(
        bytes.to_vec(),
    )));
    if ids.is_empty() {
        return Err(format!("UI_FONT_INVALID: {path}; no readable font faces"));
    }
    if let Some((family, weight)) = alias {
        for id in ids {
            let mut face = db.face(id).expect("just loaded font face").clone();
            face.families = vec![(
                family.to_owned(),
                resvg::usvg::fontdb::Language::English_UnitedStates,
            )];
            face.weight = resvg::usvg::fontdb::Weight(weight);
            db.remove_face(id);
            db.push_face_info(face);
        }
    }
    Ok(())
}

impl Rasterizer {
    /// Load the package's UI fonts and image catalog.
    pub(super) fn new(package: &Package) -> R<Self> {
        let mut options = resvg::usvg::Options::default();
        options.image_href_resolver.resolve_string = Box::new(|_, _| None);
        let presentation: serde_json::Value =
            serde_json::from_slice(package.get("content/presentation.json")?)
                .map_err(|e| e.to_string())?;
        if let Some(path) = presentation["ui"]["font_source"].as_str() {
            load_font(&mut options, package, path, None)?;
        }
        if let Some(fonts) = presentation["ui"]["fonts"].as_array() {
            let mut pairs = std::collections::BTreeSet::new();
            for font in fonts {
                let family = font["family"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .ok_or("UI_FONT_INVALID: fonts[].family is required")?;
                let source = font["source"]
                    .as_str()
                    .ok_or("UI_FONT_INVALID: fonts[].source is required")?;
                let weight = font
                    .get("weight")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(400);
                if !(100..=900).contains(&weight) || !pairs.insert((family.to_owned(), weight)) {
                    return Err("UI_FONT_INVALID: catalog family/weight pairs must be unique; weights are integers from 100 to 900".into());
                }
                load_font(&mut options, package, source, Some((family, weight as u16)))?;
            }
        }
        // Project faces take precedence over installed fonts with the same name.
        crate::system_fonts::load(options.fontdb_mut());
        let family = presentation["ui"]["font_family"]
            .as_str()
            .or_else(|| presentation["ui"]["fonts"][0]["family"].as_str())
            .unwrap_or("sans-serif")
            .to_owned();
        let assets: serde_json::Value = serde_json::from_slice(package.get("content/assets.json")?)
            .map_err(|e| e.to_string())?;
        let mut raster = Self {
            images: BTreeMap::new(), image_sizes: BTreeMap::new(),
            image_sources: BTreeMap::new(), coming: std::collections::BTreeSet::new(), options, family,
            left_out: Default::default(),
        };
        for asset in assets["assets"]
            .as_array()
            .ok_or("UI_ASSET_MANIFEST_INVALID")?
        {
            if asset["kind"] != "texture2d" {
                continue;
            }
            let id = asset["id"].as_str().ok_or("UI_ASSET_ID_MISSING")?;
            let source = asset["source"].as_str().ok_or("UI_ASSET_SOURCE_MISSING")?;
            if package.on_demand.is_some() || Self::waits_for_use(package, source)? {
                raster.image_sources.insert(id.into(), source.into());
            } else {
                raster.load_image(package, id, source)?;
            }
        }
        Ok(raster)
    }

    /// The whole surface in one raster, as the tile path composes it; raster
    /// fixtures compare against this. Every definition id carries its leaf's
    /// index, so leaves do not resolve each other's images, clips or filters.
    #[cfg(test)]
    pub(super) fn rasterize_tree(&self, tree: &unone_engine::UiTree, width: u32, height: u32) -> R<Vec<u8>> {
        super::ensure_images_supported(tree)?;
        let mut svg = String::new();
        for (index, node) in super::leaves(tree).into_iter().enumerate() {
            if matches!(node,UiNode::InputRegion{..}) {continue;}
            svg += &self.node_markup(index, node, width, height)?;
        }
        self.rasterize(&svg, [0, 0], [width, height])
    }
    /// One leaf's markup in surface pixels: its clip groups, background,
    /// content and border, with definition ids named by `index`.
    pub(super) fn node_markup(&self, index: usize, node: &UiNode, width: u32, height: u32) -> R<String> {
        let opacity = node.style().and_then(|s| s.opacity).unwrap_or(1.);
        self.markup(index, node, width, height, opacity)
    }
    /// The same without the leaf's opacity, which the GPU applies to its tile.
    pub(super) fn node_markup_opaque(&self, index: usize, node: &UiNode, width: u32, height: u32) -> R<String> {
        self.markup(index, node, width, height, 1.)
    }
    fn markup(&self, index: usize, node: &UiNode, width: u32, height: u32, opacity: f64) -> R<String> {
        let leaf = LeafBox::new(index, node, width, height);
        let LeafBox { x, y, w, h, radius, content: [cx, cy, cw, ch], .. } = leaf;
        let style = node.style();
        let mut svg = format!(
            "<defs><clipPath id='c{index}'><rect x='{x}' y='{y}' width='{w}' height='{h}' rx='{radius}'/></clipPath></defs><g opacity='{opacity}' clip-path='url(#c{index})'>"
        );
        if let Some(color) = style.and_then(|s| s.background) {
            svg += &format!(
                "<rect x='{x}' y='{y}' width='{w}' height='{h}' rx='{radius}' fill='{}' fill-opacity='{}'/>",
                svg_rgb(color),
                color[3]
            );
        }
        svg += &format!(
            "<defs><clipPath id='t{index}'><rect x='{cx}' y='{cy}' width='{cw}' height='{ch}'/></clipPath></defs><g clip-path='url(#t{index})'>"
        );
        self.content_markup(&mut svg, index, node, &leaf, width, height)?;
        svg += "</g>";
        border_markup(&mut svg, style, &leaf);
        svg += "</g>";
        Ok(svg)
    }
    /// The leaf's content inside its padding clip: images or text.
    fn content_markup(&self, svg: &mut String, index: usize, node: &UiNode, leaf: &LeafBox, width: u32, height: u32) -> R<()> {
        let style = node.style();
        match node {
            UiNode::ImageBatch { id, quads, .. } => {
                self.image_batch_markup(svg, index, id, quads, width, height)?;
            }
            UiNode::Image {
                asset,
                fit,
                slice,
                id,
                ..
            } => self.image_markup(svg, id, asset, *fit, slice.as_ref(), leaf)?,
            // An empty field shows its placeholder where its text would be, at
            // half opacity as on Web.
            UiNode::TextInput { text, placeholder, .. } if text.is_empty() && !placeholder.is_empty() => {
                *svg += "<g opacity='0.5'>";
                match style {
                    Some(style) => self.styled_text_markup(svg, placeholder, style, leaf)?,
                    None => self.plain_text_markup(svg, placeholder, leaf)?,
                }
                *svg += "</g>";
            }
            UiNode::TextInput { text, .. } | UiNode::Text { text, .. } | UiNode::Button { text, .. } => {
                if let Some(style) = style {
                    self.styled_text_markup(svg, text, style, leaf)?;
                } else {
                    self.plain_text_markup(svg, text, leaf)?;
                }
            }
            UiNode::Slider { text, .. } | UiNode::ComboBox { text, .. } => {
                if let Some(style) = style {
                    self.styled_text_markup(svg, text, style, leaf)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
    /// Rasterizes surface-pixel markup over the window [origin, origin + size)
    /// into straight-alpha RGBA rows.
    pub(super) fn rasterize(&self, markup: &str, origin: [u32; 2], size: [u32; 2]) -> R<Vec<u8>> {
        let svg = format!(
            "<svg xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink' width='{}' height='{}'><g transform='translate({} {})'>{markup}</g></svg>",
            size[0], size[1], -f64::from(origin[0]), -f64::from(origin[1])
        );
        let tree = resvg::usvg::Tree::from_str(&svg, &self.options)
            .map_err(|e| format!("UI_RASTER_FAILED: {e}"))?;
        let mut pixmap =
            resvg::tiny_skia::Pixmap::new(size[0], size[1]).ok_or("UI_SURFACE_SIZE_INVALID")?;
        resvg::render(
            &tree,
            resvg::tiny_skia::Transform::identity(),
            &mut pixmap.as_mut(),
        );
        let mut pixels = pixmap.take();
        for p in pixels.chunks_exact_mut(4) {
            let a = p[3] as u16;
            for c in &mut p[..3] {
                if let Some(value) = (*c as u16 * 255 + a / 2).checked_div(a) {
                    *c = value.min(255) as u8;
                }
            }
        }
        Ok(pixels)
    }
}

/// The colour's RGB channels (0..1) as SVG rgb(); callers write the alpha as
/// an opacity attribute.
pub(super) fn svg_rgb(color: [f64; 4]) -> String {
    format!(
        "rgb({},{},{})",
        color[0] * 255.,
        color[1] * 255.,
        color[2] * 255.
    )
}

/// A leaf's rectangle in surface pixels (y down), its content box inside
/// the padding as [x, y, width, height], its corner radius, and the design
/// unit (1% of the surface height).
#[derive(Clone, Copy)]
pub(super) struct LeafBox {
    /// The leaf's place in leaf order. Its SVG definition ids carry it, so
    /// several leaves can share one document.
    pub(super) index: usize,
    pub(super) x: f64,
    pub(super) y: f64,
    pub(super) w: f64,
    pub(super) h: f64,
    pub(super) unit: f64,
    pub(super) radius: f64,
    pub(super) content: [f64; 4],
    /// The surface height in pixels; nine-slice borders scale by it.
    pub(super) surface_height: f64,
}
impl LeafBox {
    pub(super) fn new(index: usize, node: &UiNode, width: u32, height: u32) -> Self {
        let r = node.rect();
        let x = r.x * width as f64 / 100.;
        let y = (100. - r.y - r.height) * height as f64 / 100.;
        let w = r.width * width as f64 / 100.;
        let h = r.height * height as f64 / 100.;
        let unit = height as f64 / 100.;
        let style = node.style();
        let radius =
            (style.and_then(|s| s.border_radius).unwrap_or(0.) * unit).min(w.min(h) / 2.);
        let padding = style.and_then(|s| s.padding).unwrap_or_default();
        let (cx, cy) = (x + padding.left * unit, y + padding.top * unit);
        let (cw, ch) = (
            (w - (padding.left + padding.right) * unit).max(0.),
            (h - (padding.top + padding.bottom) * unit).max(0.),
        );
        Self { index, x, y, w, h, unit, radius, content: [cx, cy, cw, ch], surface_height: height as f64 }
    }
}

/// The leaf's border, over its content and inset by half the border width.
fn border_markup(svg: &mut String, style: Option<&UiStyle>, leaf: &LeafBox) {
    let LeafBox { x, y, w, h, unit, radius, .. } = *leaf;
    let border_width =
        (style.and_then(|s| s.border_width).unwrap_or(0.) * unit).min(w.min(h));
    if border_width > 0. {
        let color = style
            .and_then(|s| s.border_color)
            .unwrap_or([1., 1., 1., 1.]);
        let inset = border_width / 2.;
        *svg += &format!(
            "<rect x='{}' y='{}' width='{}' height='{}' rx='{}' fill='none' stroke='{}' stroke-opacity='{}' stroke-width='{border_width}'/>",
            x + inset,
            y + inset,
            w - border_width,
            h - border_width,
            (radius - inset).max(0.),
            svg_rgb(color),
            color[3]
        );
    }
}
