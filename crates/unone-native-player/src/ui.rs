//! Host-owned UI raster surface and input routing; no game-specific actions.
mod by_line;
mod catalog;
mod cells;
mod drawings;
mod fonts;
mod input;
mod kept_batches;
mod letters;
mod looks;
mod paints;
mod pictures;
mod pointer;
mod quads;
mod raster;
mod runs;
mod shelves;
mod surface;
mod svg;
mod text;
mod tiles;

use crate::R;
use unone_engine::{UiNode, UiTree};

pub(crate) use svg::{parse_static_svg, validate_svg};
pub use input::PointerRouter;
pub use surface::Surface;
pub(crate) use text::{escape, measure_text, wrap_lines};

fn leaves(tree: &UiTree) -> Vec<&UiNode> {
    let mut out = Vec::new();
    for n in &tree.children {
        n.leaf_nodes(&mut out);
    }
    out
}
/// Whether a leaf shows a runtime data texture, which this UI cannot read.
fn names_data_texture(node: &UiNode) -> bool {
    let data = |asset: &str| asset.starts_with("data-texture://");
    match node {
        UiNode::Image { asset, .. } => data(asset),
        UiNode::ImageBatch { quads, .. } => quads.iter().any(|quad| data(&quad.asset)),
        _ => false,
    }
}

/// Fail on the pictures this UI cannot draw yet.
pub(crate) fn ensure_images_supported(tree: &UiTree) -> R<()> {
    fn unsupported(node:&UiNode)->Option<&'static str> {
        match node {
            node if names_data_texture(node)=>Some("a data-texture:// picture requires the official GPU UI (UI_DATA_TEXTURE_UNSUPPORTED)"),
            UiNode::ImageBatch{pixel_snap:true,..}=>Some("image_batch pixel_snap requires the official Web host; native physical-pixel edge snapping is not implemented"),
            UiNode::Component{children,..}|UiNode::ScrollView{children,..}=>children.iter().find_map(unsupported),
            _=>None,
        }
    }
    if let Some(reason)=tree.children.iter().find_map(unsupported) {
        return Err(format!("UI_HOST_CAPABILITY_UNSUPPORTED: {reason}"));
    }
    Ok(())
}
#[cfg(test)]
#[path = "ui_image_batch_tests.rs"]
mod image_batch_tests;
#[cfg(test)]
mod tests {
    use super::*;
    use super::raster::Rasterizer;
    use super::text::fit_prefix;
    use crate::Package;
    use std::collections::BTreeMap;
    use unicode_segmentation::UnicodeSegmentation;

    pub(super) fn empty_package(presentation: serde_json::Value) -> Package {
        Package {
            on_demand: None, code: Default::default(),
            digest: String::new(),
            files: BTreeMap::from([
                ("content/assets.json".into(), br#"{"assets":[]}"#.to_vec()),
                (
                    "content/presentation.json".into(),
                    serde_json::to_vec(&presentation).unwrap(),
                ),
            ]),
        }
    }

    /// A rasterizer over the installed fonts, or none on a host without fonts.
    pub(super) fn installed_font_raster() -> Option<Rasterizer> {
        let raster = Rasterizer::new(&empty_package(serde_json::json!({}))).unwrap();
        let found = !raster.fonts().is_empty();
        if !found {
            eprintln!("native text pixel fixture requires an installed font");
        }
        found.then_some(raster)
    }

    /// One leaf alone on a 400x200 surface.
    fn leaf_pixels(raster: &Rasterizer, node: serde_json::Value) -> Vec<u8> {
        let tree = UiTree::from_json(serde_json::json!({"kind":"screen","id":"s","node":"s","children":[node]})).unwrap();
        raster.rasterize_tree(&tree, 400, 200).unwrap()
    }

    #[test]
    fn unstyled_text_keeps_leading_and_repeated_spaces() {
        let Some(raster) = installed_font_raster() else { return };
        // The leftmost and rightmost columns with a lit pixel.
        let columns = |text: &str| {
            let node = serde_json::json!({"kind":"text","id":"t","text":text,"rect":{"x":0,"y":0,"width":100,"height":20}});
            let lit: Vec<_> = leaf_pixels(&raster, node).chunks_exact(4).enumerate()
                .filter(|(_, p)| p[3] > 64).map(|(at, _)| at as u32 % 400).collect();
            (*lit.iter().min().unwrap(), *lit.iter().max().unwrap())
        };
        let (single, triple) = (columns("I I"), columns("I   I"));
        assert!(triple.1 - triple.0 > single.1 - single.0 + 4, "repeated spaces widen the line: {single:?} {triple:?}");
        let (bare, leading) = (columns("I"), columns("   I"));
        assert!(leading.0 > bare.0 + 4, "leading spaces move centred text right: {bare:?} {leading:?}");
    }

    #[test]
    fn words_look_the_same_whether_or_not_they_need_cutting() {
        let Some(raster) = installed_font_raster() else { return };
        let mut cut = 0;
        for (size, padding, shadow) in [(20, 0, false), (20, 4, false), (70, 0, false), (20, 13, false), (20, 4, true), (70, 0, true)] {
            let mut tree = UiTree::from_json(serde_json::json!({"kind": "screen", "id": "s", "node": "s", "children": [
                {"kind": "text", "id": "w", "text": "gH 12", "rect": {"x": 10.3, "y": 30.2, "width": 80, "height": 40},
                    "style": {"font_size": size, "color": [1, 0.8, 0.3, 0.4], "padding": {"left": padding, "right": padding, "top": padding, "bottom": padding}}}]})).unwrap();
            if shadow {
                let style = tree.children[0].style_mut().unwrap();
                style.text_shadow = serde_json::from_value(serde_json::json!({"offset_x": 0.3, "offset_y": 0.5, "color": [0, 0, 0, 1]})).unwrap();
                style.color = Some([1., 0.8, 0.3, 1.]);
            }
            let node = &tree.children[0];
            let (whole, _) = looks::at_full_strength(node);
            let expected = raster.rasterize(&raster.node_markup(0, &whole, 300, 150).unwrap(), [30, 44], [241, 61]).unwrap();
            let pixels = raster.leaf(0, node, [300, 150], [30, 44], [241, 61]).unwrap();
            assert!(pixels.iter().zip(&expected).all(|(a, b)| a.abs_diff(*b) <= 1), "{size} {padding} {shadow}");
            assert!(pixels.chunks_exact(4).any(|pixel| pixel[3] == 255));
            cut += usize::from(pixels.chunks_exact(4).take(241).any(|pixel| pixel[3] > 0));
        }
        assert_eq!(cut, 2, "the largest reach their edge");
    }
    #[test]
    fn empty_text_input_draws_its_placeholder_at_half_opacity() {
        let Some(raster) = installed_font_raster() else { return };
        for style in [None, Some(serde_json::json!({"font_size":12,"color":[1,1,1,1]}))] {
            let pixels = |text: &str, placeholder: &str| {
                let mut node = serde_json::json!({"kind":"text_input","id":"name","text":text,"placeholder":placeholder,
                    "rect":{"x":0,"y":0,"width":100,"height":20}});
                if let Some(style) = &style { node["style"] = style.clone(); }
                leaf_pixels(&raster, node)
            };
            let max_alpha = |pixels: Vec<u8>| pixels.chunks_exact(4).map(|p| p[3]).max().unwrap();
            assert_eq!(max_alpha(pixels("", "")), 0, "{style:?}");
            let dimmed = max_alpha(pixels("", "Name"));
            assert!((120..=136).contains(&dimmed), "placeholder alpha {dimmed}; {style:?}");
            assert!(max_alpha(pixels("Name", "")) > 250, "{style:?}");
            assert!(pixels("Name", "Other") == pixels("Name", ""), "text hides the placeholder; {style:?}");
        }
    }

    #[test]
    fn styled_panel_opacity_border_radius_and_noninteractive_input() {
        let raster = Rasterizer::new(&empty_package(serde_json::json!({}))).unwrap();
        let tree = UiTree::from_json(serde_json::json!({"kind":"screen","id":"settings","node":"settings","children":[
            {"kind":"button","id":"apply","text":"","action":"Apply","rect":{"x":10,"y":10,"width":80,"height":80}},
            {"kind":"panel","id":"card","rect":{"x":10,"y":10,"width":80,"height":80},"style":{"background":[0,0,1,1],"border_color":[1,0,0,1],"border_width":4,"border_radius":10,"opacity":0.5}},
            {"kind":"text","id":"caption","text":"","rect":{"x":10,"y":10,"width":80,"height":80}}
        ]})).unwrap();
        for (w, h) in [(200, 100), (400, 200)] {
            let pixels = raster.rasterize_tree(&tree, w, h).unwrap();
            let p = |x: u32, y: u32| &pixels[((y * w + x) * 4) as usize..][..4];
            assert!(p(w / 2, h / 2)[2] > 250 && (126..=129).contains(&p(w / 2, h / 2)[3]));
            assert!(p(w / 2, h / 10 + h / 50)[0] > 250, "inside border");
            assert_eq!(p(w / 10, h / 10)[3], 0, "rounded corner clips paint");
        }
        let mut pointer = PointerRouter::default();
        assert!(pointer.down(Some(&tree), 1, 50., 50.));
        assert_eq!(
            pointer.next_edge(),
            Some(("Apply".into(), true)),
            "visual leaves do not hide a semantic button"
        );
        let decorative = UiTree::from_json(serde_json::json!({"kind":"screen","id":"status","node":"status","children":[{"kind":"panel","id":"p","rect":{"x":0,"y":0,"width":100,"height":100}}]})).unwrap();
        assert!(
            !pointer.down(Some(&decorative), 2, 50., 50.),
            "decorations do not consume world input"
        );
    }

    #[test]
    fn font_catalog_aliases_and_styled_typography_pixels() {
        let mut system = resvg::usvg::Options::default();
        system.fontdb_mut().load_system_fonts();
        let Some(bytes) = system.fontdb.faces().find_map(|face| {
            system
                .fontdb
                .with_face_data(face.id, |bytes, _| {
                    (bytes.starts_with(b"\0\x01\0\0") || bytes.starts_with(b"OTTO"))
                        .then(|| bytes.to_vec())
                })
                .flatten()
        }) else {
            eprintln!(
                "native font pixel fixture requires an installed TTF/OTF; box and invalid-format tests are independent"
            );
            return;
        };
        let mut package = empty_package(
            serde_json::json!({"ui":{"fonts":[{"family":"FixtureFont","source":"fonts/body.ttf","weight":600}]}}),
        );
        package.files.insert("content/fonts/body.ttf".into(), bytes);
        let raster = Rasterizer::new(&package).unwrap();
        assert_eq!(
            raster.fonts().family(), "FixtureFont",
            "first catalog family is the shared default"
        );
        assert!(
            raster.fonts().options().fontdb.faces().any(|f| f
                .families
                .iter()
                .any(|(name, _)| name == "FixtureFont")
                && f.weight.0 == 600)
        );
        let tree = |height: u32, align: &str| {
            UiTree::from_json(serde_json::json!({"kind":"screen","id":"reading","node":"reading","children":[{"kind":"text","id":"heading","text":"Reading room","rect":{"x":0,"y":0,"width":100,"height":height},"style":{"font_family":"FixtureFont","font_weight":600,"font_size":8,"text_align":"start","vertical_align":align,"color":[0,1,0,1],"padding":{"left":3,"right":3,"top":2,"bottom":2}}}]})).unwrap()
        };
        let bounds = |pixels: &[u8], w: u32| {
            let lit: Vec<_> = pixels
                .chunks_exact(4)
                .enumerate()
                .filter(|(_, p)| p[3] > 64)
                .map(|(at, _)| (at as u32 % w, at as u32 / w))
                .collect();
            assert!(!lit.is_empty());
            (
                lit.iter().map(|p| p.0).min().unwrap(),
                lit.iter().map(|p| p.1).min().unwrap(),
                lit.iter().map(|p| p.0).max().unwrap(),
                lit.iter().map(|p| p.1).max().unwrap(),
            )
        };
        let a = raster.rasterize_tree(&tree(40, "middle"), 400, 200).unwrap();
        let b = raster.rasterize_tree(&tree(80, "middle"), 400, 200).unwrap();
        let (aa, bb) = (bounds(&a, 400), bounds(&b, 400));
        assert_eq!(
            aa.2 - aa.0,
            bb.2 - bb.0,
            "explicit font size is independent of text rectangle height"
        );
        assert_eq!(aa.3 - aa.1, bb.3 - bb.1);
        assert!(
            a.chunks_exact(4)
                .filter(|p| p[3] > 64)
                .all(|p| p[0] == 0 && p[1] > 250 && p[2] == 0)
        );
        let top = bounds(&raster.rasterize_tree(&tree(80, "top"), 400, 200).unwrap(), 400);
        let bottom = bounds(&raster.rasterize_tree(&tree(80, "bottom"), 400, 200).unwrap(), 400);
        assert!(
            top.1 < bottom.1,
            "vertical alignment changes position without resizing text"
        );
        let measure = |text: &str| measure_text(raster.fonts().options(), text, "FixtureFont", 16., 600, 0.);
        assert!(measure("Wide text").unwrap() > measure("text").unwrap());
        let mut measure = measure;
        assert!(
            wrap_lines(
                "alpha beta gamma",
                measure("alpha beta").unwrap(),
                true,
                &mut measure
            )
            .unwrap()
            .len()
                >= 2
        );
        eprintln!(
            "native styled font fixture rendered: same glyph bounds {:?}/{:?}; top {:?}; bottom {:?}",
            aa, bb, top, bottom
        );
    }

    #[test]
    fn paragraph_breaks_preserve_graphemes_and_cjk_word_boundaries() {
        let mut measure = |text: &str| Ok(text.graphemes(true).count() as f64);
        assert_eq!(
            fit_prefix("e\u{301}👩‍🚀Z", 2., 1, &mut measure).unwrap().0,
            "e\u{301}👩‍🚀".len(),
            "never split grapheme clusters"
        );
        assert_eq!(
            wrap_lines("alpha 中文文字", 8., true, &mut measure).unwrap(),
            vec!["alpha 中文", "文字"],
            "mixed Latin/CJK fills the same word-wrap boundary as Web"
        );
        assert_eq!(
            wrap_lines("one two three", 8., true, &mut measure).unwrap(),
            vec!["one two", "three"]
        );
    }

    #[test]
    fn font_catalog_rejects_unsupported_or_invalid_sources() {
        for (bytes, code) in [
            (b"wOF2fake".to_vec(), "UI_FONT_FORMAT_UNSUPPORTED"),
            (b"\0\x01\0\0fake".to_vec(), "UI_FONT_INVALID"),
        ] {
            let mut package = empty_package(
                serde_json::json!({"ui":{"fonts":[{"family":"Fixture","source":"font.ttf","weight":400}]}}),
            );
            package.files.insert("content/font.ttf".into(), bytes);
            let err = Rasterizer::new(&package).err().unwrap();
            assert!(err.contains(code), "{err}");
        }
    }

    #[test]
    fn nine_slice_pixels_and_budget_benchmark() {
        let colors = [
            [255, 0, 0, 255],
            [0, 255, 0, 255],
            [0, 0, 255, 255],
            [255, 255, 0, 255],
            [255, 0, 255, 255],
            [0, 255, 255, 255],
            [128, 0, 0, 255],
            [0, 128, 0, 255],
            [0, 0, 128, 255],
        ];
        let mut pixels = Vec::new();
        for y in 0..9 {
            for x in 0..9 {
                pixels.extend_from_slice(&colors[(y / 3) * 3 + x / 3]);
            }
        }
        let package=Package{on_demand:None, code: Default::default(),digest:String::new(),files:BTreeMap::from([
            ("content/assets.json".into(),br#"{"assets":[{"kind":"texture2d","id":"texture://nine","source":"nine.png"}]}"#.to_vec()),
            ("content/presentation.json".into(),b"{}".to_vec()),("content/nine.png".into(),png_bytes(&pixels,9,9))])};
        let raster = Rasterizer::new(&package).unwrap();
        let svg_colors = [
            "red", "lime", "blue", "yellow", "magenta", "cyan", "maroon", "green", "navy",
        ];
        let mut svg = String::from("<svg xmlns='http://www.w3.org/2000/svg' width='9' height='9'>");
        for (i, color) in svg_colors.iter().enumerate() {
            svg += &format!(
                "<rect x='{}' y='{}' width='3' height='3' fill='{color}'/>",
                i % 3 * 3,
                i / 3 * 3
            );
        }
        svg += "</svg>";
        let svg_package = Package { on_demand: None, code: Default::default(), digest:String::new(), files:BTreeMap::from([
            ("content/assets.json".into(),br#"{"assets":[{"kind":"texture2d","id":"texture://nine","source":"nine.svg"}]}"#.to_vec()),
            ("content/presentation.json".into(),b"{}".to_vec()), ("content/nine.svg".into(),svg.into_bytes())]) };
        let svg_raster = Rasterizer::new(&svg_package).unwrap();
        let value = serde_json::json!({"kind":"screen","id":"s","node":"s","children":[{"kind":"image","id":"nine","asset":"texture://nine","rect":{"x":0,"y":0,"width":100,"height":100},"slice":{"left":3,"top":3,"right":3,"bottom":3,"pixels_per_unit":1}}]});
        let tree = UiTree::from_json(value).unwrap();
        for (format, renderer) in [("png", &raster), ("svg", &svg_raster)] {
            for (w, h) in [(300, 100), (100, 300), (600, 200)] {
                let result = renderer.rasterize_tree(&tree, w, h).unwrap();
                let edge = 3 * h / 100;
                let xs = [edge / 2, w / 2, w - edge / 2 - 1];
                let ys = [edge / 2, h / 2, h - edge / 2 - 1];
                for (row, y) in ys.into_iter().enumerate() {
                    for (col, x) in xs.into_iter().enumerate() {
                        // resvg's filtered PNG sampling can round a channel by a few
                        // levels at 2x scale; geometry is checked exactly in Core.
                        let p = &result[((y * w + x) * 4) as usize..][..4];
                        assert!(
                            p.iter()
                                .zip(colors[row * 3 + col])
                                .all(|(a, b)| a.abs_diff(b) <= 3),
                            "{w}x{h} at {x},{y}: {p:?}"
                        );
                    }
                }
                if let Ok(out) = std::env::var("UNONE_UI_EVIDENCE_DIR") {
                    std::fs::create_dir_all(&out).unwrap();
                    std::fs::write(
                        std::path::Path::new(&out)
                            .join(format!("native-nine-{format}-{w}x{h}.png")),
                        png_bytes(&result, w, h),
                    )
                    .unwrap();
                }
            }
        }
        let mut results = Vec::new();
        for n in [256, 2048, 4096] {
            let mut value = serde_json::to_value(&tree).unwrap();
            value["budget"] = serde_json::json!({"max_nodes":n});
            value["children"]=serde_json::Value::Array((0..n).map(|i|{let mut node=value["children"][0].clone();node["id"]=format!("p{i}").into();node["rect"]=serde_json::json!({"x":(i%50)as f64*2.0,"y":(i/50%50)as f64*2.0,"width":2,"height":2});node}).collect());
            let start = std::time::Instant::now();
            let tree = UiTree::from_json(value).unwrap();
            let validation_ms = start.elapsed().as_secs_f64() * 1000.0;
            let start = std::time::Instant::now();
            raster.rasterize_tree(&tree, 300, 300).unwrap();
            let raster_ms = start.elapsed().as_secs_f64() * 1000.0;
            results.push(serde_json::json!({"nodes":n,"validation_ms":validation_ms,"raster_ms":raster_ms,"profile":if cfg!(debug_assertions){"debug"}else{"release"},"note":"CPU full redraw; overlapping stress fixture; not a 60fps claim"}));
        }
        eprintln!("UI_BENCHMARK {}", serde_json::to_string(&results).unwrap());
        if let Ok(out) = std::env::var("UNONE_UI_EVIDENCE_DIR") {
            std::fs::write(
                std::path::Path::new(&out).join("native-benchmark.json"),
                serde_json::to_vec_pretty(&results).unwrap(),
            )
            .unwrap();
        }
    }
    #[test]
    fn jpeg_textures_render_in_images_and_atlas_crops() {
        let pixels: Vec<u8> = (0..32 * 16)
            .flat_map(|i| if i % 32 < 16 { [250, 10, 0] } else { [0, 10, 250] })
            .collect();
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 95)
            .encode(&pixels, 32, 16, image::ExtendedColorType::Rgb8).unwrap();
        let package = Package { on_demand: None, code: Default::default(), digest: String::new(), files: BTreeMap::from([
            ("content/assets.json".into(), br#"{"assets":[
                {"kind":"texture2d","id":"asset://photo","source":"cover.JPG"},
                {"kind":"texture2d","id":"asset://broken","source":"unused.jpeg"}
            ]}"#.to_vec()),
            ("content/presentation.json".into(), b"{}".to_vec()),
            ("content/cover.JPG".into(), jpeg),
            ("content/unused.jpeg".into(), vec![0xff, 0xd8, 0xff, 0xe0]),
        ]) };
        let raster = Rasterizer::new(&package).unwrap();
        let mut tree = serde_json::json!({"kind":"screen","id":"s","node":"s","children":[
            {"kind":"image","id":"cover","asset":"asset://photo","fit":"stretch",
             "rect":{"x":0,"y":0,"width":50,"height":100}},
            {"kind":"image_batch","id":"slice","rect":{"x":50,"y":0,"width":50,"height":100},
             "quads":[{"asset":"asset://photo","rect":{"x":50,"y":0,"width":50,"height":100},
                       "source":{"x":16,"y":0,"width":16,"height":16}}]}
        ]});
        let surface = raster.rasterize_tree(&UiTree::from_json(tree.clone()).unwrap(), 64, 16).unwrap();
        let pixel = |x: usize| &surface[(8 * 64 + x) * 4..][..4];
        assert!(pixel(8)[0] > 225 && pixel(8)[2] < 30 && pixel(8)[3] == 255, "{:?}", pixel(8));
        for x in [24, 40, 56] {
            assert!(pixel(x)[2] > 225 && pixel(x)[0] < 30 && pixel(x)[3] == 255, "{:?}", pixel(x));
        }
        assert_eq!(raster.catalog().size("asset://photo"), Some((32., 16.)));
        tree["children"][0]["asset"] = serde_json::json!("asset://broken");
        let error = raster.rasterize_tree(&UiTree::from_json(tree).unwrap(), 64, 16).unwrap_err();
        assert!(error.contains("asset://broken"), "{error}");
    }

    #[test]
    fn webp_textures_keep_their_colours_and_transparency() {
        let pixels: Vec<u8> = (0..32 * 16).flat_map(|i| if i % 32 < 16 { [250, 10, 0, 255] } else { [0, 10, 250, 0] }).collect();
        let mut webp = Vec::new();
        image::codecs::webp::WebPEncoder::new_lossless(&mut webp).encode(&pixels, 32, 16, image::ExtendedColorType::Rgba8).unwrap();
        let package = Package { on_demand: None, code: Default::default(), digest: String::new(), files: BTreeMap::from([
            ("content/assets.json".into(), br#"{"assets":[{"kind":"texture2d","id":"asset://card","source":"card.webp"}]}"#.to_vec()),
            ("content/presentation.json".into(), b"{}".to_vec()),
            ("content/card.webp".into(), webp),
        ]) };
        let raster = Rasterizer::new(&package).unwrap();
        let tree = UiTree::from_json(serde_json::json!({"kind":"screen","id":"s","node":"s","children":[
            {"kind":"image","id":"card","asset":"asset://card","fit":"stretch","rect":{"x":0,"y":0,"width":100,"height":100}}]})).unwrap();
        let surface = raster.rasterize_tree(&tree, 64, 16).unwrap();
        let pixel = |x: usize| &surface[(8 * 64 + x) * 4..][..4];
        assert!(pixel(8)[0] > 240 && pixel(8)[2] < 10 && pixel(8)[3] == 255, "{:?}", pixel(8));
        assert_eq!(pixel(56)[3], 0);
        assert_eq!(raster.catalog().size("asset://card"), Some((32., 16.)));
    }

    #[test]
    fn svg_static_validation_and_scaled_pixels() {
        let svg=br##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"><defs><linearGradient id="g"><stop stop-color="red"/><stop offset="1" stop-color="blue"/></linearGradient></defs><rect width="20" height="10" fill="url(#g)" opacity="0.5"/></svg>"##;
        let package = Package {
            on_demand: None, code: Default::default(),
            digest: String::new(),
            files: BTreeMap::from([
                (
                    "content/assets.json".into(),
                    br#"{"assets":[{"kind":"texture2d","id":"asset://svg","source":"art.svg"}]}"#
                        .to_vec(),
                ),
                ("content/presentation.json".into(), b"{}".to_vec()),
                ("content/art.svg".into(), svg.to_vec()),
            ]),
        };
        let raster = Rasterizer::new(&package).unwrap();
        let tree=UiTree::from_json(serde_json::json!({"kind":"screen","id":"t","node":"t","children":[{"kind":"image","id":"a","asset":"asset://svg","fit":"stretch","rect":{"x":0,"y":0,"width":100,"height":100}}]})).unwrap();
        for (w, h) in [(80, 40), (320, 160)] {
            let pixels = raster.rasterize_tree(&tree, w, h).unwrap();
            let left = &pixels[((h / 2 * w + w / 8) * 4) as usize..][..4];
            let right = &pixels[((h / 2 * w + w * 7 / 8) * 4) as usize..][..4];
            assert!(
                left[0] > 180 && left[2] < 80 && (120..=135).contains(&left[3]),
                "{left:?}"
            );
            assert!(right[2] > 180 && right[0] < 80, "{right:?}");
        }
        for source in [
            "<svg>",
            r#"<svg xmlns:xlink="http://www.w3.org/1999/xlink"><use xlink:href="file.svg#x"/></svg>"#,
            r#"<!DOCTYPE svg [<!ENTITY a "expanded">]><svg><text>&a;</text></svg>"#,
            "<svg><script/></svg>",
            "<svg><animate/></svg>",
            "<svg><use href='file.svg#x'/></svg>",
            "<svg><rect fill='url(file:///secret)'/></svg>",
            "<svg><style>@import 'x';</style></svg>",
            "<svg><image href='data:image/svg+xml;base64,AAA'/></svg>",
        ] {
            assert!(
                validate_svg(source.as_bytes(), raster.fonts().options()).is_err(),
                "{source}"
            );
        }
    }
    fn png_bytes(pixels: &[u8], w: u32, h: u32) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut e = png::Encoder::new(&mut out, w, h);
            e.set_color(png::ColorType::Rgba);
            e.set_depth(png::BitDepth::Eight);
            e.write_header().unwrap().write_image_data(pixels).unwrap();
        }
        out
    }
    #[test]
    #[ignore = "requires a native GPU and installed fonts; run explicitly on a verified host"]
    fn gpu_png_cjk_transparent_button_surface() {
        pollster::block_on(async {
            let package=Package{on_demand:None, code: Default::default(),digest:String::new(),files:BTreeMap::from([
            ("content/assets.json".into(),br#"{"assets":[{"kind":"texture2d","id":"asset://red","source":"red.png"}]}"#.to_vec()),
            ("content/presentation.json".into(),b"{}".to_vec()),("content/red.png".into(),png_bytes(&[255,0,0,128],1,1))])};
            let adapter = wgpu::Instance::default()
                .request_adapter(&wgpu::RequestAdapterOptions::default())
                .await
                .unwrap();
            let (device, queue) = adapter
                .request_device(&wgpu::DeviceDescriptor::default())
                .await
                .unwrap();
            let format = wgpu::TextureFormat::Rgba8UnormSrgb;
            let mut surface = Surface::new(&device.clone().into(), format, &package).unwrap();
            let tree=UiTree::from_json(serde_json::json!({"kind":"screen","id":"test","node":"test","children":[
            {"kind":"image","id":"art","asset":"asset://red","fit":"stretch","rect":{"x":0,"y":0,"width":50,"height":50}},
            {"kind":"button","id":"b","text":"","action":"Hold","rect":{"x":0,"y":0,"width":50,"height":50}},
            {"kind":"text","id":"cjk","text":"中文 Unone","rect":{"x":0,"y":60,"width":100,"height":30}}]})).unwrap();
            surface
                .prepare(&device, &queue, Some(&tree), &BTreeMap::new(), 512, 256, &package)
                .unwrap();
            assert!(surface.upload_bytes() > 0);
            let data = drawn_over_blue(&device, &queue, &surface).await;
            let pixel = &data[(200 * 512 + 50) * 4..][..4];
            assert!(
                pixel[0] > 170 && pixel[0] < 205 && pixel[2] > 170 && pixel[2] < 205,
                "alpha composited PNG: {pixel:?}"
            );
            assert!(
                data[..128 * 512 * 4]
                    .chunks_exact(4)
                    .filter(|p| p[0] > 180 && p[1] > 180)
                    .count()
                    > 100,
                "text must rasterize"
            );
            if let Some(path) = std::env::var_os("UNONE_UI_SMOKE_OUTPUT") {
                std::fs::write(path, png_bytes(&data, 512, 256)).unwrap();
            }
            surface
                .prepare(&device, &queue, Some(&tree), &BTreeMap::new(), 512, 256, &package)
                .unwrap();
            assert_eq!(surface.upload_bytes(), 0);
        });
    }

    /// What `surface` draws over blue, 512 x 256.
    pub(super) async fn drawn_over_blue(device: &wgpu::Device, queue: &wgpu::Queue, surface: &Surface) -> Vec<u8> {
        let size = wgpu::Extent3d { width: 512, height: 256, depth_or_array_layers: 1 };
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 512 * 256 * 4,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let view = target.create_view(&Default::default());
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLUE), store: wgpu::StoreOp::Store },
            })],
            ..Default::default()
        });
        assert!(surface.shows());
        surface.draw(&mut Surface::over(&mut encoder, &view, None));
        encoder.copy_texture_to_buffer(
            target.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(2048), rows_per_image: Some(256) },
            },
            size,
        );
        let submission = queue.submit([encoder.finish()]);
        let (tx, rx) = std::sync::mpsc::channel();
        buffer.slice(..).map_async(wgpu::MapMode::Read, move |v| tx.send(v).unwrap());
        device
            .poll(wgpu::PollType::Wait { submission_index: Some(submission), timeout: Some(std::time::Duration::from_secs(10)) })
            .unwrap();
        rx.recv().unwrap().unwrap();
        buffer.slice(..).get_mapped_range().unwrap().to_vec()
    }

    #[test]
    #[ignore = "requires a native GPU; run explicitly on a verified host"]
    fn gpu_words_fade_as_if_they_were_rastered_faint_and_keep_their_letters() {
        pollster::block_on(async {
            let package = Package { on_demand: None, code: Default::default(), digest: String::new(), files: BTreeMap::from([
                ("content/assets.json".into(), br#"{"assets":[]}"#.to_vec()), ("content/presentation.json".into(), b"{}".to_vec())]) };
            let adapter = wgpu::Instance::default().request_adapter(&wgpu::RequestAdapterOptions::default()).await.unwrap();
            let (device, queue) = adapter.request_device(&wgpu::DeviceDescriptor::default()).await.unwrap();
            let mut surface = Surface::new(&device.clone().into(), wgpu::TextureFormat::Rgba8UnormSrgb, &package).unwrap();
            // Something behind the words, however faint, has their colour rastered with its own strength.
            let tree = |strength: f64, behind: f64| UiTree::from_json(serde_json::json!({"kind": "screen", "id": "s", "node": "s", "children": [
                {"kind": "text", "id": "hit", "text": "1284!", "rect": {"x": 0, "y": 20, "width": 100, "height": 60},
                    "style": {"font_size": 40, "color": [1, 0.8, 0.3, strength], "background": [0, 0, 0, behind]}}]})).unwrap();
            surface.prepare(&device, &queue, Some(&tree(1., 0.)), &BTreeMap::new(), 512, 256, &package).unwrap();
            for strength in [0.7, 0.2] {
                surface.prepare(&device, &queue, Some(&tree(strength, 0.)), &BTreeMap::new(), 512, 256, &package).unwrap();
                assert!(surface.upload_bytes() < 1000, "only where it is: {}", surface.upload_bytes());
                let faded = drawn_over_blue(&device, &queue, &surface).await;
                let mut other = Surface::new(&device.clone().into(), wgpu::TextureFormat::Rgba8UnormSrgb, &package).unwrap();
                other.prepare(&device, &queue, Some(&tree(strength, 1e-6)), &BTreeMap::new(), 512, 256, &package).unwrap();
                let rastered = drawn_over_blue(&device, &queue, &other).await;
                let differs = letters::tests::apart(&faded, &rastered);
                assert!(differs < letters::tests::EDGE, "{strength}: {differs}");
                assert!(faded.chunks_exact(4).filter(|p| p[0] > 60).count() > 1000, "the words are there");
            }
        });
    }
}
