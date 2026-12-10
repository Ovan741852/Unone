//! Texture bytes to RGBA8 pixels: PNG, the common raster formats and static
//! SVG, one route for sprites and mesh materials alike.
use super::R;

/// Decoded width, height and RGBA pixels; no pixels while the image is over
/// the byte budget.
type Decoded = (u32, u32, Option<Vec<u8>>);

/// Decode a verified texture into the single RGBA8 route used by every native
/// world renderer.  Keeping PNG and static SVG here prevents sprites and mesh
/// materials from silently having different format support.
pub(super) fn decode_texture(bytes: &[u8]) -> R<(u32, u32, Vec<u8>)> {
    let (width,height,pixels)=decode_texture_bounded(bytes,u64::MAX,u32::MAX)?;
    Ok((width,height,pixels.ok_or("NATIVE_TEXTURE_BUDGET_PENDING")?))
}

fn texture_admitted(width:u32,height:u32,max_bytes:u64,max_dimension:u32)->R<bool> {
    if width==0 || height==0 || width>max_dimension || height>max_dimension {
        return Err("NATIVE_TEXTURE_DIMENSIONS_UNSUPPORTED: image exceeds this GPU's texture limits".into());
    }
    let bytes=u64::from(width).checked_mul(u64::from(height)).and_then(|n|n.checked_mul(4))
        .ok_or("NATIVE_TEXTURE_DIMENSIONS_UNSUPPORTED: RGBA size overflow")?;
    Ok(bytes<=max_bytes)
}

/// Read dimensions before allocating pixels. A budget-pending page retains only
/// its scalar size estimate, not a decoded image or a GPU texture.
pub(super) fn decode_texture_bounded(bytes:&[u8],max_bytes:u64,max_dimension:u32)->R<Decoded> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return decode_png(bytes, max_bytes, max_dimension);
    }
    // Keep the native route aligned with the Web texture contract for common
    // raster assets as well. `image` is only reached after the fast PNG path,
    // so the verified SVG policy below remains explicit and bounded.
    match std::str::from_utf8(bytes) {
        Ok(source) if source.trim_start().starts_with('<') => decode_svg(source, bytes, max_bytes, max_dimension),
        _ => decode_raster(bytes, max_bytes, max_dimension),
    }
}

fn decode_png(bytes: &[u8], max_bytes: u64, max_dimension: u32) -> R<Decoded> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(|e| format!("NATIVE_TEXTURE_DECODE_FAILED: {e}"))?;
    let (width,height)=(reader.info().width,reader.info().height);
    if !texture_admitted(width,height,max_bytes,max_dimension)? {return Ok((width,height,None));}
    let mut pixels = vec![0; reader.output_buffer_size().ok_or("TEXTURE_TOO_LARGE")?];
    let info = reader.next_frame(&mut pixels).map_err(|e| format!("NATIVE_TEXTURE_DECODE_FAILED: {e}"))?;
    pixels.truncate(info.buffer_size());
    let rgba = match info.color_type {
        png::ColorType::Rgba => pixels,
        png::ColorType::Rgb => pixels
            .chunks_exact(3)
            .flat_map(|v| [v[0], v[1], v[2], 255])
            .collect(),
        _ => return Err("NATIVE_TEXTURE_FORMAT_UNSUPPORTED: use RGB/RGBA PNG or static SVG".into()),
    };
    Ok((info.width, info.height, Some(rgba)))
}

/// JPEG, WebP and the other formats `image` reads.
fn decode_raster(bytes: &[u8], max_bytes: u64, max_dimension: u32) -> R<Decoded> {
    let reader=image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format()
        .map_err(|e|format!("NATIVE_TEXTURE_DECODE_FAILED: {e}"))?;
    let (width,height)=reader.into_dimensions().map_err(|_|"NATIVE_TEXTURE_FORMAT_UNSUPPORTED: use PNG, JPEG, WebP, or static SVG")?;
    if !texture_admitted(width,height,max_bytes,max_dimension)? {return Ok((width,height,None));}
    let decoded = image::load_from_memory(bytes)
        .map_err(|_| "NATIVE_TEXTURE_FORMAT_UNSUPPORTED: use PNG, JPEG, WebP, or static SVG")?
        .to_rgba8();
    let (width, height) = decoded.dimensions();
    Ok((width, height, Some(decoded.into_raw())))
}

fn decode_svg(source: &str, bytes: &[u8], max_bytes: u64, max_dimension: u32) -> R<Decoded> {
    check_svg_document(source)?;
    let options = resvg::usvg::Options::default();
    let tree = resvg::usvg::Tree::from_data(bytes, &options)
        .map_err(|e| format!("NATIVE_TEXTURE_SVG_INVALID: {e}"))?;
    let size = tree.size().to_int_size();
    if !texture_admitted(size.width(),size.height(),max_bytes,max_dimension)? {
        return Ok((size.width(),size.height(),None));
    }
    let mut pixmap = resvg::tiny_skia::Pixmap::new(size.width(), size.height())
        .ok_or("NATIVE_TEXTURE_SVG_TOO_LARGE")?;
    resvg::render(&tree, resvg::tiny_skia::Transform::identity(), &mut pixmap.as_mut());
    Ok((size.width(), size.height(), Some(pixmap.take())))
}

/// A static, self-contained SVG: no scripts, animation, embedded images,
/// styles, event attributes or references outside the document.
fn check_svg_document(source: &str) -> R<()> {
    let document = roxmltree::Document::parse(source)
        .map_err(|e| format!("NATIVE_TEXTURE_SVG_INVALID: {e}"))?;
    if document.root_element().tag_name().name() != "svg" {
        return Err("NATIVE_TEXTURE_SVG_INVALID: expected svg root".into());
    }
    if document.descendants().count() > 10_000 {
        return Err("NATIVE_TEXTURE_SVG_TOO_LARGE: maximum 10000 XML nodes".into());
    }
    for node in document.descendants().filter(|node| node.is_element()) {
        if matches!(node.tag_name().name(), "script" | "foreignObject" | "animate" | "animateMotion" | "animateTransform" | "set" | "image" | "style") {
            return Err(format!("NATIVE_TEXTURE_SVG_UNSUPPORTED: <{}>", node.tag_name().name()));
        }
        for attribute in node.attributes() {
            check_svg_attribute(attribute.name(), attribute.value())?;
        }
    }
    Ok(())
}

fn check_svg_attribute(name: &str, value: &str) -> R<()> {
    if name.starts_with("on") {
        return Err("NATIVE_TEXTURE_SVG_UNSUPPORTED: event attributes are not allowed".into());
    }
    if name == "href" && !value.starts_with('#') {
        return Err("NATIVE_TEXTURE_SVG_EXTERNAL_RESOURCE: href must reference an internal id".into());
    }
    if value.contains('\\') || value.to_ascii_lowercase().contains("@import") {
        return Err("NATIVE_TEXTURE_SVG_EXTERNAL_RESOURCE: CSS escapes/imports are not allowed".into());
    }
    let mut rest = value;
    while let Some(index) = rest.to_ascii_lowercase().find("url(") {
        rest = &rest[index + 4..];
        let end = rest
            .find(')')
            .ok_or("NATIVE_TEXTURE_SVG_INVALID: unterminated url()")?;
        let url = rest[..end].trim().trim_matches(['\'', '"']);
        if !url.starts_with('#') {
            return Err("NATIVE_TEXTURE_SVG_EXTERNAL_RESOURCE: url() must reference an internal id".into());
        }
        rest = &rest[end + 1..];
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::decode_texture;

    #[test]
    fn native_texture_decoder_accepts_static_svg() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="2" height="1"><rect width="2" height="1" fill="#ff0000"/></svg>"##;
        let (width, height, pixels) = decode_texture(svg).expect("static SVG should decode");
        assert_eq!((width, height), (2, 1));
        assert_eq!(pixels.len(), 8);
        assert_eq!(&pixels[..4], &[255, 0, 0, 255]);
    }

    #[test]
    fn native_texture_decoder_rejects_external_svg_resources() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg"><image href="https://example.invalid/x.png"/></svg>"#;
        let error = decode_texture(svg).expect_err("external SVG must not be loaded");
        assert!(error.contains("NATIVE_TEXTURE_SVG_UNSUPPORTED"));
    }
    #[test]
    fn texture_admission_checks_budget_and_device_limits_before_pixel_materialization() {
        let mut bytes=Vec::new();
        {let mut encoder=png::Encoder::new(&mut bytes,2,2);encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);encoder.write_header().unwrap().write_image_data(&[255;16]).unwrap();}
        let (w,h,pixels)=super::decode_texture_bounded(&bytes,15,2).unwrap();
        assert_eq!((w,h),(2,2));assert!(pixels.is_none(),"pending budget must not allocate a retained decoded page");
        assert_eq!(super::decode_texture_bounded(&bytes,16,2).unwrap().2.unwrap().len(),16);
        assert!(super::decode_texture_bounded(&bytes,16,1).unwrap_err().contains("DIMENSIONS_UNSUPPORTED"));
        let svg=br#"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="32"><rect width="64" height="32"/></svg>"#;
        assert!(super::decode_texture_bounded(svg,1,1024).unwrap().2.is_none());
        assert!(super::texture_admitted(u32::MAX,u32::MAX,u64::MAX,u32::MAX).is_err());
    }
}
