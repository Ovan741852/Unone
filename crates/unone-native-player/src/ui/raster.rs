//! Rasterizing UI leaves: each leaf's SVG markup in surface pixels, and the
//! raster of a window of that markup.
mod images;
mod letters;
mod text;

use resvg::{tiny_skia, usvg};
use unone_engine::{UiNode, UiStyle};

pub(super) use letters::{Cover, Letter, Painted, Standing};
use super::{catalog::Catalog, fonts::Fonts, looks::{at_full_strength, bare_words}, text::Widths};
use crate::{Package, R};

/// The fonts and pictures UI leaves draw with, and the markup and raster of
/// leaves.
pub(super) struct Rasterizer {
    catalog: Catalog,
    fonts: Fonts,
    widths: Widths,
}

impl Rasterizer {
    pub(super) fn new(package: &Package) -> R<Self> {
        let fonts = Fonts::new(package)?;
        Ok(Self { catalog: Catalog::new(package, &fonts)?, fonts, widths: Widths::default() })
    }

    #[cfg(test)]
    pub(super) fn fonts(&self) -> &Fonts {
        &self.fonts
    }

    pub(super) fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    pub(super) fn catalog_mut(&mut self) -> &mut Catalog {
        &mut self.catalog
    }

    /// Look at a picture left for its first use (on-demand packages). False while it is being read.
    pub(super) fn ensure_image(&mut self, package: &Package, id: &str) -> R<bool> {
        self.catalog.ensure(package, &self.fonts, id)
    }

    /// The pictures shown nodes lack that the app has downloaded since, now readable.
    pub(super) fn arrived(&mut self, package: &Package) -> R<Vec<String>> {
        self.catalog.arrived(package, &self.fonts)
    }

    /// The whole surface in one raster, as the tile path composes it; raster
    /// fixtures compare against this. Every definition id carries its leaf's
    /// index, so leaves do not resolve each other's images, clips or filters.
    #[cfg(test)]
    pub(super) fn rasterize_tree(&self, tree: &unone_engine::UiTree, width: u32, height: u32) -> R<Vec<u8>> {
        super::ensure_images_supported(tree)?;
        let mut svg = String::new();
        for (index, leaf) in super::page::Page::of(tree, &Default::default()).leaves.iter().enumerate() {
            if matches!(*leaf.node,UiNode::InputRegion{..}) {continue;}
            svg += &self.node_markup(index, &leaf.node, width, height)?;
        }
        self.rasterize(&svg, [0, 0], [width, height])
    }
    /// One leaf's markup in surface pixels: its clip groups, background,
    /// content and border, with definition ids named by `index`.
    #[cfg(test)]
    pub(super) fn node_markup(&self, index: usize, node: &UiNode, width: u32, height: u32) -> R<String> {
        let opacity = node.style().and_then(|s| s.opacity).unwrap_or(1.);
        self.markup(index, node, width, height, opacity)
    }
    /// The pixels of a leaf over the window [origin, origin + size), at full strength; the GPU makes them as strong as
    /// the leaf shows.
    pub(super) fn leaf(&self, index: usize, node: &UiNode, [width, height]: [u32; 2], origin: [i32; 2], size: [u32; 2]) -> R<Vec<u8>> {
        let (node, _) = at_full_strength(node);
        let place = LeafBox::new(index, &node, width, height);
        if bare_words(&node) && place.radius == 0. {
            let mut words = String::new();
            self.content_markup(&mut words, index, &node, &place, width, height)?;
            let tree = self.read(&words, origin, size)?;
            // Cutting costs more than the words do, and most lie well inside their box.
            let [x, y, w, h] = place.content;
            let [x, y] = [x - f64::from(origin[0]), y - f64::from(origin[1])];
            if ink(tree.root()).iter().all(|ink| f64::from(ink.left()) >= x + 1. && f64::from(ink.top()) >= y + 1.
                && f64::from(ink.right()) <= x + w - 1. && f64::from(ink.bottom()) <= y + h - 1.)
            {
                return paint(&tree, size);
            }
        }
        self.rasterize(&self.markup(index, &node, width, height, 1.)?, origin, size)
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
    pub(super) fn rasterize(&self, markup: &str, origin: [i32; 2], size: [u32; 2]) -> R<Vec<u8>> {
        paint(&self.read(markup, origin, size)?, size)
    }
    /// Surface-pixel markup as it lies in the window [origin, origin + size).
    fn read(&self, markup: &str, origin: [i32; 2], size: [u32; 2]) -> R<usvg::Tree> {
        let svg = format!(
            "<svg xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink' width='{}' height='{}'><g transform='translate({} {})'>{markup}</g></svg>",
            size[0], size[1], -f64::from(origin[0]), -f64::from(origin[1])
        );
        usvg::Tree::from_str(&svg, self.fonts.options()).map_err(|e| format!("UI_RASTER_FAILED: {e}"))
    }
}

/// Straight-alpha RGBA rows.
fn paint(tree: &usvg::Tree, size: [u32; 2]) -> R<Vec<u8>> {
    let mut pixmap = tiny_skia::Pixmap::new(size[0], size[1]).ok_or("UI_SURFACE_SIZE_INVALID")?;
    resvg::render(tree, tiny_skia::Transform::identity(), &mut pixmap.as_mut());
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

/// What the letters of each text cover, in pixels.
fn ink(group: &usvg::Group) -> Vec<usvg::Rect> {
    group.children().iter().flat_map(|node| match node {
        usvg::Node::Group(group) => ink(group),
        usvg::Node::Text(text) => vec![text.flattened().abs_bounding_box()],
        node => vec![node.abs_bounding_box()],
    }).collect()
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
