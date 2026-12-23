//! KTX2 textures (Basis Universal ETC1S or UASTC, made by `game asset ktx2`).
//! The world keeps them compressed on the GPU: BC7, ASTC 4x4, ETC2 or BC3,
//! whichever the adapter samples. The files store the bottom row first, because
//! WebGL cannot flip a compressed upload; the world shaders turn such a texture
//! over (`textureRows` in the shaders), and pixels decoded here are turned back.
use unone_basisu::Target;

use crate::R;

/// The block formats a KTX2 file can become, from most to least preferred,
/// with the device feature each one needs. The Web player prefers the same order.
const FORMATS: [(Target, wgpu::TextureFormat, wgpu::Features); 4] = [
    (Target::Bc7, wgpu::TextureFormat::Bc7RgbaUnormSrgb, wgpu::Features::TEXTURE_COMPRESSION_BC),
    (
        Target::Astc4x4,
        wgpu::TextureFormat::Astc { block: wgpu::AstcBlock::B4x4, channel: wgpu::AstcChannel::UnormSrgb },
        wgpu::Features::TEXTURE_COMPRESSION_ASTC,
    ),
    (Target::Etc2, wgpu::TextureFormat::Etc2Rgba8UnormSrgb, wgpu::Features::TEXTURE_COMPRESSION_ETC2),
    (Target::Bc3, wgpu::TextureFormat::Bc3RgbaUnormSrgb, wgpu::Features::TEXTURE_COMPRESSION_BC),
];

pub(crate) use unone_basisu::is_ktx2;

/// The texture compression features of `adapter`, to ask the device for.
pub(crate) fn features(adapter: &wgpu::Adapter) -> wgpu::Features {
    let wanted = FORMATS.iter().fold(wgpu::Features::empty(), |all, (_, _, feature)| all | *feature);
    adapter.features() & wanted
}

/// The format a texture of this size gets. Block formats need whole 4x4
/// blocks, so other sizes stay RGBA.
pub(crate) fn format_for(features: wgpu::Features, (width, height): (u32, u32)) -> (Target, wgpu::TextureFormat) {
    if width.is_multiple_of(4) && height.is_multiple_of(4) {
        if let Some((target, format, _)) = FORMATS.iter().find(|(_, _, needed)| features.contains(*needed)) {
            return (*target, *format);
        }
    }
    (Target::Rgba8, wgpu::TextureFormat::Rgba8UnormSrgb)
}

/// Width and height from the header.
pub(crate) fn dimensions(bytes: &[u8]) -> R<(u32, u32)> {
    unone_basisu::dimensions(bytes).map_err(|e| format!("NATIVE_TEXTURE_KTX2_INVALID: {e}"))
}

/// The image in `target`'s format: blocks with the bottom row first, as the
/// file stores them, or RGBA pixels with the top row first.
pub(crate) fn transcode(bytes: &[u8], target: Target) -> R<Vec<u8>> {
    let invalid = |e| format!("NATIVE_TEXTURE_KTX2_INVALID: {e}");
    if unone_basisu::orientation(bytes).map_err(invalid)?.as_deref() != Some("ru") {
        return Err("NATIVE_TEXTURE_KTX2_ORIENTATION: the file does not store its bottom row first (KTXorientation \"ru\"); make it with game asset ktx2".into());
    }
    let mut image = unone_basisu::transcode(bytes, target).map_err(invalid)?;
    if target == Target::Rgba8 {
        let row = image.width as usize * 4;
        let mut rows: Vec<&mut [u8]> = image.data.chunks_exact_mut(row).collect();
        let (top, bottom) = rows.split_at_mut(image.height as usize / 2);
        for (a, b) in top.iter_mut().zip(bottom.iter_mut().rev()) {
            a.swap_with_slice(b);
        }
    }
    Ok(image.data)
}

/// The image as a PNG file, for the UI rasterizer, which draws on the CPU.
pub(crate) fn to_png(bytes: &[u8]) -> R<Vec<u8>> {
    let (width, height) = dimensions(bytes)?;
    let rgba = transcode(bytes, Target::Rgba8)?;
    let mut file = Vec::new();
    let mut encoder = png::Encoder::new(&mut file, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    encoder.write_header().and_then(|mut writer| writer.write_image_data(&rgba)).map_err(|e| e.to_string())?;
    Ok(file)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Red on top, blue at the bottom.
    pub(crate) const SQUARE: &[u8] = include_bytes!("../../../web/shared/fixtures/ktx2/top-red-8x8.ktx2");
    pub(crate) const UNEVEN: &[u8] = include_bytes!("../../../web/shared/fixtures/ktx2/top-red-6x6.ktx2");

    #[test]
    fn the_adapter_decides_the_format_and_uneven_sizes_stay_rgba() {
        let pick = |features, size| format_for(features, size).0;
        let (bc, astc, etc2) = (wgpu::Features::TEXTURE_COMPRESSION_BC, wgpu::Features::TEXTURE_COMPRESSION_ASTC, wgpu::Features::TEXTURE_COMPRESSION_ETC2);
        assert_eq!(pick(bc | astc, (8, 8)), Target::Bc7);
        assert_eq!(pick(astc | etc2, (8, 8)), Target::Astc4x4);
        assert_eq!(pick(etc2, (8, 8)), Target::Etc2);
        assert_eq!(pick(wgpu::Features::empty(), (8, 8)), Target::Rgba8);
        assert_eq!(pick(bc, (6, 8)), Target::Rgba8);
        for (target, format, _) in FORMATS {
            assert_eq!((format.block_dimensions(), format.block_copy_size(None)), ((4, 4), Some(16)), "{target:?}");
        }
    }

    #[test]
    fn pixels_come_back_with_the_top_row_first() {
        for (file, side) in [(SQUARE, 8), (UNEVEN, 6)] {
            assert_eq!(dimensions(file).unwrap(), (side, side));
            let rgba = transcode(file, Target::Rgba8).unwrap();
            assert_eq!((&rgba[..4], &rgba[rgba.len() - 4..]), (&[255, 0, 0, 255][..], &[0, 0, 255, 255][..]));
        }
        assert_eq!(transcode(SQUARE, Target::Bc7).unwrap().len(), 64);
        assert!(transcode(&SQUARE[..100], Target::Rgba8).is_err());
    }
}
