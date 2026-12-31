//! Texture bytes to what the GPU takes: RGBA8 pixels from PNG, the common raster
//! formats and static SVG, or the blocks of a KTX2 file, one route for sprites
//! and mesh materials alike.
use super::R;
use crate::staging::{Piece, fill, texture};

/// An image ready to upload.
pub(super) struct Pixels {
    pub(super) size: (u32, u32),
    pub(super) format: wgpu::TextureFormat,
    pub(super) data: Vec<u8>,
    /// Block formats keep the file's order; the shaders turn them over.
    pub(super) bottom_row_first: bool,
}

impl Pixels {
    pub(super) fn rgba(size: (u32, u32), data: Vec<u8>) -> Self {
        Self { size, format: wgpu::TextureFormat::Rgba8UnormSrgb, data, bottom_row_first: false }
    }

    /// The texture of these pixels, sampled as sRGB. On any thread.
    pub(super) fn texture(&self, device: &wgpu::Device, queue: &wgpu::Queue, label: &str) -> PixelTexture {
        let (width, height) = self.size;
        // RGBA is a format of 1x1 blocks of 4 bytes.
        let block = self.format.block_dimensions().0;
        let block_bytes = self.format.block_copy_size(None).expect("a colour format");
        let texture = texture(device, label, self.format, [width, height], 1);
        fill(device, queue, &texture, &[Piece {
            level: 0, origin: [0; 2], size: [width, height],
            row_bytes: width.div_ceil(block) * block_bytes, rows: height.div_ceil(block), data: &self.data,
        }]);
        PixelTexture { texture, bottom_row_first: self.bottom_row_first }
    }
}

/// An image the GPU has.
pub(super) struct PixelTexture {
    pub(super) texture: wgpu::Texture,
    pub(super) bottom_row_first: bool,
}

/// An image's size, the bytes it takes on this GPU, and its pixels unless those
/// bytes are over the budget.
pub(super) fn read_texture(bytes: &[u8], features: wgpu::Features, max_bytes: u64, max_dimension: u32) -> R<((u32, u32), u64, Option<Pixels>)> {
    if !crate::ktx2::is_ktx2(bytes) {
        let (width, height, rgba) = decode_texture_bounded(bytes, max_bytes, max_dimension)?;
        let size = (width, height);
        return Ok((size, u64::from(width) * u64::from(height) * 4, rgba.map(|data| Pixels::rgba(size, data))));
    }
    let size = crate::ktx2::dimensions(bytes)?;
    texture_admitted(size.0, size.1, u64::MAX, max_dimension)?;
    let (target, format) = crate::ktx2::format_for(features, size);
    let byte_length = target.bytes(size.0, size.1);
    if byte_length > max_bytes {
        return Ok((size, byte_length, None));
    }
    let data = crate::ktx2::transcode(bytes, target)?;
    let bottom_row_first = format != wgpu::TextureFormat::Rgba8UnormSrgb;
    Ok((size, byte_length, Some(Pixels { size, format, data, bottom_row_first })))
}

/// Decoded width, height and RGBA pixels; no pixels while the image is over
/// the byte budget.
type Decoded = (u32, u32, Option<Vec<u8>>);

#[cfg(test)]
fn decode_texture(bytes: &[u8]) -> R<(u32, u32, Vec<u8>)> {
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
    // so the shared static-SVG policy below remains explicit and bounded.
    match std::str::from_utf8(bytes) {
        Ok(source) if source.trim_start().starts_with('<') => decode_svg(bytes, max_bytes, max_dimension),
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
    let (width,height)=reader.into_dimensions().map_err(|_|"NATIVE_TEXTURE_FORMAT_UNSUPPORTED: use PNG, JPEG, WebP, KTX2 or static SVG")?;
    if !texture_admitted(width,height,max_bytes,max_dimension)? {return Ok((width,height,None));}
    let decoded = image::load_from_memory(bytes)
        .map_err(|_| "NATIVE_TEXTURE_FORMAT_UNSUPPORTED: use PNG, JPEG, WebP, KTX2 or static SVG")?
        .to_rgba8();
    let (width, height) = decoded.dimensions();
    Ok((width, height, Some(decoded.into_raw())))
}

/// Static SVG under the same rules as UI images (`crate::ui::parse_static_svg`).
fn decode_svg(bytes: &[u8], max_bytes: u64, max_dimension: u32) -> R<Decoded> {
    let tree = crate::ui::parse_static_svg(bytes, &resvg::usvg::Options::default(), "NATIVE_TEXTURE_SVG")?;
    let size = tree.size().to_int_size();
    if !texture_admitted(size.width(),size.height(),max_bytes,max_dimension)? {
        return Ok((size.width(),size.height(),None));
    }
    let mut pixmap = resvg::tiny_skia::Pixmap::new(size.width(), size.height())
        .ok_or("NATIVE_TEXTURE_SVG_TOO_LARGE")?;
    resvg::render(&tree, resvg::tiny_skia::Transform::identity(), &mut pixmap.as_mut());
    Ok((size.width(), size.height(), Some(pixmap.take())))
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
    fn texture_and_ui_svg_routes_share_one_static_policy() {
        let options = resvg::usvg::Options::default();
        let open = "<svg xmlns='http://www.w3.org/2000/svg' width='1' height='1'>";
        let huge = format!("{open}{}</svg>", " ".repeat(8 * 1024 * 1024));
        let accepted = format!("{open}<rect width='1' height='1' fill='url(#g)'/></svg>");
        assert!(decode_texture(accepted.as_bytes()).is_ok());
        assert!(crate::ui::validate_svg(accepted.as_bytes(), &options).is_ok());
        for body in ["<script/>", "<rect onclick='x'/>", "<use href='file.svg#x'/>",
            "<rect fill='url(file:///secret)'/>", r"<rect fill='\75rl(x)'/>", "<rect fill='url(#g'/>"] {
            let source = format!("{open}{body}</svg>");
            let texture = decode_texture(source.as_bytes()).expect_err(body);
            let ui = crate::ui::validate_svg(source.as_bytes(), &options).expect_err(body);
            assert_eq!(texture.strip_prefix("NATIVE_TEXTURE_"), ui.strip_prefix("UI_"), "{body}");
        }
        for source in [huge.as_str(), "<svg>", "<html/>"] {
            let texture = decode_texture(source.as_bytes()).expect_err("rejected by both routes");
            let ui = crate::ui::validate_svg(source.as_bytes(), &options).unwrap_err();
            assert_eq!(texture.strip_prefix("NATIVE_TEXTURE_"), ui.strip_prefix("UI_"));
        }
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
