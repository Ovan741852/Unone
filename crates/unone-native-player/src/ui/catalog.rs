//! The pictures UI leaves draw: the package's image catalog and what the
//! embedding app supplies, where each is read and its size.
use std::{collections::{BTreeMap, BTreeSet}, sync::Arc};

use base64::Engine;

use super::{drawings::Drawing, fonts::Fonts, svg::parse_static_svg};
use crate::{Package, R, beside::{Beside, Job}, ktx2, package::{PackageFile, is_arriving}, recovery::{LeftOut, PictureErrors}};

/// A picture whose header was read, and its size in pixels.
struct Held {
    file: PackageFile,
    mime: &'static str,
    size: (f64, f64),
    /// What a vector picture draws; None for one made of pixels.
    tree: Option<Arc<resvg::usvg::Tree>>,
}

const SVG: &str = "image/svg+xml";
const KTX2: &str = "image/ktx2";

impl Held {
    fn uri(&self) -> R<String> {
        let mut bytes = self.file.read()?;
        let mut mime = self.mime;
        if mime == KTX2 {
            (bytes, mime) = (ktx2::to_png(&bytes)?, "image/png");
        }
        Ok(format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes)))
    }
}

/// The pictures here, those still to be read or downloaded, and those a
/// lenient game goes on without.
pub(super) struct Catalog {
    held: BTreeMap<String, Held>,
    /// Images not read yet (on-demand packages): asset id to source path.
    sources: BTreeMap<String, String>,
    /// Pictures of shown nodes that the app is still downloading.
    coming: BTreeSet<String>,
    /// Reads them while the frames go on; None where a page is whole at once.
    beside: Option<Beside<R<Seen>>>,
    /// Pictures that cannot be drawn: an error, or left out of a released game.
    left_out: LeftOut,
}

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

impl Catalog {
    /// The package's catalog; pictures that wait for their first use are only named.
    pub(super) fn new(package: &Package, fonts: &Fonts) -> R<Self> {
        let assets: serde_json::Value = serde_json::from_slice(&package.get("content/assets.json")?)
            .map_err(|e| e.to_string())?;
        let mut catalog = Self { held: BTreeMap::new(), sources: BTreeMap::new(), coming: BTreeSet::new(), beside: None, left_out: Default::default() };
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
                catalog.sources.insert(id.into(), source.into());
            } else {
                let seen = look(package.file(&format!("content/{source}"))?, id)?;
                catalog.put(fonts, id, source, seen)?;
            }
        }
        Ok(catalog)
    }

    /// Add, replace or (with no bytes) remove a `host://` picture. False when the id or the picture is refused.
    #[cfg(any(embedded, test))]
    pub(super) fn set_host_image(&mut self, id: &str, bytes: &[u8]) -> bool {
        if !id.starts_with(HOST_IMAGE) || id.len() == HOST_IMAGE.len() || id.len() > 256 { return false; }
        if bytes.is_empty() {
            return self.held.remove(id).is_some();
        }
        let held = self.held.keys().filter(|key| key.starts_with(HOST_IMAGE)).count();
        if bytes.len() > HOST_IMAGE_MAX_BYTES || (held >= HOST_IMAGE_MAX && !self.held.contains_key(id)) { return false; }
        let Some((mime, (width, height))) = picture_info(bytes) else { return false };
        if width.max(height) > HOST_IMAGE_MAX_SIDE { return false; }
        let file = PackageFile::Here(Arc::new(bytes.to_vec()));
        self.held.insert(id.into(), Held { file, mime, size: (f64::from(width), f64::from(height)), tree: None });
        true
    }

    /// Hold what `look` saw. A file the UI cannot draw is skipped.
    fn put(&mut self, fonts: &Fonts, id: &str, source: &str, seen: Seen) -> R<()> {
        let held = match seen {
            Seen::Picture(held) => held,
            Seen::Text(bytes) if source.to_ascii_lowercase().ends_with(".svg") => {
                let tree = parse_static_svg(&bytes, fonts.options(), "UI_SVG").map_err(|e| format!("{e}; asset={id}; source={source}"))?;
                let size = (f64::from(tree.size().width()), f64::from(tree.size().height()));
                Held { file: PackageFile::Here(Arc::new(bytes)), mime: SVG, size, tree: Some(Arc::new(tree)) }
            }
            Seen::Text(_) | Seen::Nothing => return Ok(()),
        };
        self.held.insert(id.into(), held);
        Ok(())
    }

    /// Whether what is not here is read beside the frames, or at once.
    pub(super) fn read_at_once(&mut self, at_once: bool) {
        self.beside = (!at_once).then(|| Beside::many("unone-ui-files"));
    }

    /// Look at a picture left for its first use (on-demand packages). False while it is being read; one the app still
    /// downloads is not waited for.
    pub(super) fn ensure(&mut self, package: &Package, fonts: &Fonts, id: &str) -> R<bool> {
        // `arrived` asks for those again.
        if self.coming.contains(id) { return Ok(true); }
        self.read(package, fonts, id)
    }

    fn read(&mut self, package: &Package, fonts: &Fonts, id: &str) -> R<bool> {
        let Some(source) = self.sources.get(id).cloned() else { return Ok(true) };
        let file = || package.file(&format!("content/{source}"));
        let seen = match self.beside.as_mut().filter(|beside| beside.available()) {
            None => file().and_then(|file| look(file, id)),
            Some(beside) => {
                let job = || file().map(|file| { let id = id.to_owned(); Box::new(move || look(file, &id)) as Job<_> });
                match beside.take(id, job).transpose() {
                    None => return Ok(false),
                    Some(seen) => seen.and_then(|seen| seen),
                }
            }
        };
        if seen.as_ref().is_err_and(|error| is_arriving(error)) {
            self.coming.insert(id.into());
            return Ok(true);
        }
        self.coming.remove(id);
        // A file that cannot be read is told once, not again with every page.
        self.sources.remove(id);
        self.put(fonts, id, &source, seen?)?;
        Ok(true)
    }

    /// The pictures shown nodes lack that the app has downloaded since, now readable.
    pub(super) fn arrived(&mut self, package: &Package, fonts: &Fonts) -> R<Vec<String>> {
        let coming = self.coming.clone();
        for id in &coming {
            let read = self.read(package, fonts, id);
            self.leave_out(read)?;
        }
        Ok(coming.difference(&self.coming).cloned().collect())
    }

    /// The files `arrived` waits for.
    #[cfg(any(embedded, test))]
    pub(super) fn coming_files(&self) -> Vec<String> {
        self.coming.iter().filter_map(|id| self.sources.get(id)).map(|source| format!("content/{source}")).collect()
    }

    /// Whether this picture is still to be read, downloaded or supplied; a node shows nothing of it until then.
    pub(super) fn on_its_way(&self, id: &str) -> bool {
        !self.held.contains_key(id) && (id.starts_with(HOST_IMAGE) || self.sources.contains_key(id))
    }

    /// Where the pixels of a picture that is here are read.
    pub(super) fn file(&self, asset: &str) -> Option<&PackageFile> {
        self.held.get(asset).map(|held| &held.file)
    }

    pub(super) fn is_drawing(&self, asset: &str) -> bool {
        self.held.get(asset).is_some_and(|held| held.tree.is_some())
    }

    /// A vector picture to be painted `shown` pixels large, and no side longer than `most`.
    pub(super) fn drawing(&self, asset: &str, shown: [f64; 2], most: u32) -> Option<Drawing> {
        Some(Drawing::new(self.held.get(asset)?.tree.clone()?, shown, most))
    }

    /// The size in pixels of a picture that is here.
    pub(super) fn size(&self, asset: &str) -> Option<(f64, f64)> {
        self.held.get(asset).map(|held| held.size)
    }

    /// The data URI and size of a picture that has to be here, or None for one to leave out.
    pub(super) fn picture(&self, asset: &str) -> R<Option<(String, (f64, f64))>> {
        self.leave_out(self.held.get(asset).map(|held| Ok((held.uri()?, held.size))).unwrap_or_else(|| Err(format!("UI_IMAGE_UNAVAILABLE: {asset}; native UI accepts PNG, JPEG, WebP, KTX2 or self-contained static SVG"))))
    }

    /// Whether an image is read only when the UI first shows it: a KTX2 file is
    /// made for the GPU, and turning a world texture into pixels here is wasted.
    pub(super) fn waits_for_use(package: &Package, source: &str) -> R<bool> {
        Ok(ktx2::is_ktx2(&package.get(&format!("content/{source}"))?))
    }

    /// The value, or None for a picture that cannot be drawn and that a lenient game goes on without.
    pub(super) fn leave_out<T>(&self, drawn: R<T>) -> R<Option<T>> {
        self.left_out.take(drawn)
    }

    pub(super) fn leaves_out(&self) -> bool {
        self.left_out.lenient
    }

    pub(super) fn set_lenient(&mut self, lenient: bool) {
        self.left_out.lenient = lenient;
    }

    pub(super) fn errors(&self) -> PictureErrors {
        self.left_out.errors()
    }

    /// What the page no longer shows is not waited for. The rest stays noted: asked for anew with every page, it would
    /// seem to be here in every other frame of an interface that moves, and hold each new page up by a frame.
    pub(super) fn wait_only_for(&mut self, shown: impl Fn(&str) -> bool) {
        self.coming.retain(|id| shown(id));
    }
}

/// What a file turned out to be.
enum Seen {
    Picture(Held),
    /// It may be an SVG, which only the thread with the fonts can measure.
    Text(Vec<u8>),
    Nothing,
}

/// See how large a picture is, on any thread. PNG, JPEG, WebP, KTX2 and static SVG are drawable.
fn look(file: PackageFile, id: &str) -> R<Seen> {
    let bytes = file.read()?;
    let (mime, (width, height)) = if ktx2::is_ktx2(&bytes) {
        (KTX2, ktx2::dimensions(&bytes).map_err(|e| format!("{e}; asset={id}"))?)
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        let reader = png::Decoder::new(std::io::Cursor::new(&bytes)).read_info().map_err(|e| format!("UI_IMAGE_INVALID: asset={id}; {e}"))?;
        ("image/png", (reader.info().width, reader.info().height))
    } else if let Some((format, mime)) = photo_format(&bytes) {
        // This catalog includes world textures too. An unreadable JPEG or
        // WebP is unavailable to UI nodes without blocking unrelated UI.
        let Ok(size) = image::ImageReader::with_format(std::io::Cursor::new(&bytes), format).into_dimensions() else { return Ok(Seen::Nothing) };
        (mime, size)
    } else {
        return Ok(Seen::Text(bytes));
    };
    Ok(Seen::Picture(Held { file, mime, size: (f64::from(width), f64::from(height)), tree: None }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::raster::Rasterizer;

    #[test]
    fn a_host_picture_draws_once_the_app_supplies_it() {
        let package = Package { on_demand: None, code: Default::default(), digest: String::new(), files: BTreeMap::from([
            ("content/assets.json".into(), br#"{"assets":[]}"#.to_vec()), ("content/presentation.json".into(), b"{}".to_vec())]) };
        let mut raster = Rasterizer::new(&package).unwrap();
        let tree = unone_engine::UiTree::from_json(serde_json::json!({"kind":"screen","id":"s","node":"s","children":[
            {"kind":"image","id":"cover","asset":"host://cover","fit":"stretch","rect":{"x":0,"y":0,"width":100,"height":100}}]})).unwrap();
        assert!(raster.rasterize_tree(&tree, 4, 4).unwrap().iter().all(|&byte| byte == 0), "nothing until it arrives");
        let mut jpeg = Vec::new();
        image::RgbImage::from_pixel(8, 8, image::Rgb([255, 0, 0]))
            .write_to(&mut std::io::Cursor::new(&mut jpeg), image::ImageFormat::Jpeg).unwrap();
        assert!(!raster.catalog_mut().set_host_image("asset://cover", &jpeg) && !raster.catalog_mut().set_host_image("host://", &jpeg));
        assert!(!raster.catalog_mut().set_host_image("host://cover", b"<html>") && !raster.catalog_mut().set_host_image("host://cover", &[]));
        assert!(raster.catalog_mut().set_host_image("host://cover", &jpeg));
        assert!(raster.rasterize_tree(&tree, 4, 4).unwrap().chunks(4).all(|p| p[0] > 240 && p[2] < 15 && p[3] == 255));
        for n in 1..HOST_IMAGE_MAX { assert!(raster.catalog_mut().set_host_image(&format!("host://{n}"), &jpeg)); }
        assert!(!raster.catalog_mut().set_host_image("host://more", &jpeg), "bounded");
        assert!(raster.catalog_mut().set_host_image("host://cover", &[]) && raster.catalog_mut().set_host_image("host://more", &jpeg));
    }

    #[test]
    fn a_picture_still_being_downloaded_leaves_its_place_empty() {
        let card = std::sync::Arc::new(std::sync::Mutex::new(None::<Vec<u8>>));
        let disk = std::sync::Arc::clone(&card);
        let mut package = Package { on_demand: None, code: Default::default(), digest: String::new(), files: BTreeMap::from([
            ("content/assets.json".into(), br#"{"assets":[{"kind":"texture2d","id":"asset://card","source":"card.png"}]}"#.to_vec()),
            ("content/presentation.json".into(), b"{}".to_vec())]) };
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(8, 8, image::Rgba([255, 0, 0, 255]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        package.on_demand = Some(crate::package::OnDemandFiles::one("content/card.png", &png, move |_| {
            disk.lock().unwrap().clone().ok_or_else(|| crate::package::ARRIVING.into())
        }));
        let mut raster = Rasterizer::new(&package).unwrap();
        raster.ensure_image(&package, "asset://card").unwrap();
        let tree = unone_engine::UiTree::from_json(serde_json::json!({"kind":"screen","id":"s","node":"s","children":[
            {"kind":"image","id":"card","asset":"asset://card","fit":"stretch","rect":{"x":0,"y":0,"width":100,"height":100}}]})).unwrap();
        assert!(raster.rasterize_tree(&tree, 4, 4).unwrap().iter().all(|&byte| byte == 0));
        assert!(raster.arrived(&package).unwrap().is_empty());
        *card.lock().unwrap() = Some(png);
        assert_eq!(raster.arrived(&package).unwrap(), ["asset://card"]);
        assert!(raster.catalog().coming_files().is_empty() && raster.catalog().coming.is_empty() && raster.rasterize_tree(&tree, 4, 4).unwrap().chunks(4).all(|p| p == [255, 0, 0, 255]));
    }

    #[test]
    fn a_ktx2_picture_is_read_when_the_ui_first_shows_it_and_stands_upright() {
        let package = Package { on_demand: None, code: Default::default(), digest: String::new(), files: BTreeMap::from([
            ("content/assets.json".into(), br#"{"assets":[{"kind":"texture2d","id":"asset://card","source":"card.ktx2"}]}"#.to_vec()),
            ("content/presentation.json".into(), b"{}".to_vec()),
            ("content/card.ktx2".into(), ktx2::tests::SQUARE.to_vec()),
        ]) };
        let mut raster = Rasterizer::new(&package).unwrap();
        assert!(raster.catalog().held.is_empty(), "a world texture costs the UI nothing");
        raster.ensure_image(&package, "asset://card").unwrap();
        assert_eq!(raster.catalog().size("asset://card"), Some((8., 8.)));
        let tree = unone_engine::UiTree::from_json(serde_json::json!({"kind":"screen","id":"s","node":"s","children":[
            {"kind":"image","id":"card","asset":"asset://card","fit":"stretch","rect":{"x":0,"y":0,"width":100,"height":100}}]})).unwrap();
        let surface = raster.rasterize_tree(&tree, 16, 16).unwrap();
        let pixel = |y: usize| &surface[(y * 16 + 8) * 4..][..4];
        assert!(pixel(2)[0] > 240 && pixel(2)[2] < 15, "red on top: {:?}", pixel(2));
        assert!(pixel(13)[2] > 240 && pixel(13)[0] < 15, "blue below: {:?}", pixel(13));
    }
}
