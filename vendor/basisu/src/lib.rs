//! KTX2 textures in Basis Universal's supercompressed formats, encoded and
//! transcoded by the vendored Basis Universal 2.50 C API (`basisu_wasm_api.h`
//! and `basisu_wasm_transcoder_api.h`). The C API passes memory as 64-bit
//! offsets; on a native target an offset is the address itself.
use std::sync::Once;

mod sys {
    unsafe extern "C" {
        pub fn bu_init();
        pub fn bu_new_comp_params() -> u64;
        pub fn bu_delete_comp_params(params: u64) -> u32;
        pub fn bu_comp_params_set_image_rgba32(params: u64, index: u32, data: u64, width: u32, height: u32, pitch: u32) -> u32;
        pub fn bu_compress_texture(params: u64, format: u32, quality: i32, effort: i32, flags: u64, low_level_quality: f32) -> u32;
        pub fn bu_comp_params_get_comp_data_size(params: u64) -> u64;
        pub fn bu_comp_params_get_comp_data_ofs(params: u64) -> u64;

        pub fn bt_init();
        pub fn bt_ktx2_open(data: u64, len: u32) -> u64;
        pub fn bt_ktx2_close(handle: u64);
        pub fn bt_ktx2_get_width(handle: u64) -> u32;
        pub fn bt_ktx2_get_height(handle: u64) -> u32;
        pub fn bt_ktx2_get_levels(handle: u64) -> u32;
        pub fn bt_ktx2_is_etc1s(handle: u64) -> u32;
        pub fn bt_ktx2_is_uastc_ldr_4x4(handle: u64) -> u32;
        pub fn bt_ktx2_has_alpha(handle: u64) -> u32;
        pub fn bt_ktx2_start_transcoding(handle: u64) -> u32;
        pub fn bt_ktx2_transcode_image_level(
            handle: u64,
            level: u32,
            layer: u32,
            face: u32,
            output: u64,
            output_pixels: u32,
            format: u32,
            decode_flags: u32,
            row_pitch: u32,
            rows: u32,
            channel0: i32,
            channel1: i32,
            state: u64,
        ) -> u32;
    }
}

// basisu_wasm_api_common.h
const BTF_ETC1S: u32 = 0;
const BTF_UASTC_LDR_4X4: u32 = 1;
const FLAG_THREADED: u64 = 1 << 9;
const FLAG_KTX2_OUTPUT: u64 = 1 << 11;
const FLAG_KTX2_UASTC_ZSTD: u64 = 1 << 12;
const FLAG_SRGB: u64 = 1 << 13;
const FLAG_Y_FLIP: u64 = 1 << 16;
const TF_RGBA32: u32 = 13;

static INIT: Once = Once::new();
fn init() {
    INIT.call_once(|| unsafe {
        sys::bu_init();
        sys::bt_init();
    });
}

/// The two Basis formats every GPU can be served from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// About 1 to 2 bits per pixel on disk; visibly blocky on fine detail.
    Etc1s,
    /// 8 bits per pixel before Zstandard; close to the source.
    Uastc,
}

#[derive(Debug, Clone, Copy)]
pub struct EncodeOptions {
    pub mode: Mode,
    /// 1 (smallest) to 100 (best).
    pub quality: u8,
    /// 0 (fastest) to 10 (slowest, smallest).
    pub effort: u8,
    /// Colour images are sRGB; data such as normals or masks is linear.
    pub srgb: bool,
    /// Store the last row first, the order WebGL samples an image uploaded with
    /// `UNPACK_FLIP_Y`; compressed uploads cannot be flipped on the GPU.
    pub y_flip: bool,
}

/// A KTX2 file's straight RGBA8 pixels, rows in the file's order.
pub struct Decoded {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub mode: Mode,
    pub has_alpha: bool,
}

/// Encodes one straight RGBA8 image (first row at the top) as a KTX2 file
/// without mipmaps. UASTC data is Zstandard-compressed inside the file.
pub fn encode_rgba8(width: u32, height: u32, rgba: &[u8], options: EncodeOptions) -> Result<Vec<u8>, String> {
    if width == 0 || height == 0 || rgba.len() as u64 != u64::from(width) * u64::from(height) * 4 {
        return Err(format!("{width}x{height} RGBA8 needs {} bytes, got {}", u64::from(width) * u64::from(height) * 4, rgba.len()));
    }
    if !(1..=100).contains(&options.quality) || options.effort > 10 {
        return Err(format!("quality must be 1..=100 and effort 0..=10 (got {} and {})", options.quality, options.effort));
    }
    init();
    let mut flags = FLAG_THREADED | FLAG_KTX2_OUTPUT;
    let format = match options.mode {
        Mode::Etc1s => BTF_ETC1S,
        Mode::Uastc => {
            flags |= FLAG_KTX2_UASTC_ZSTD;
            BTF_UASTC_LDR_4X4
        }
    };
    if options.srgb {
        flags |= FLAG_SRGB;
    }
    if options.y_flip {
        flags |= FLAG_Y_FLIP;
    }
    unsafe {
        let params = sys::bu_new_comp_params();
        if params == 0 {
            return Err("Basis Universal could not allocate its parameters".into());
        }
        let result = (|| {
            if sys::bu_comp_params_set_image_rgba32(params, 0, rgba.as_ptr() as u64, width, height, width * 4) == 0 {
                return Err("Basis Universal refused the image".to_string());
            }
            if sys::bu_compress_texture(params, format, i32::from(options.quality), i32::from(options.effort), flags, 0.0) == 0 {
                return Err("Basis Universal could not compress the image".to_string());
            }
            let size = sys::bu_comp_params_get_comp_data_size(params) as usize;
            let data = sys::bu_comp_params_get_comp_data_ofs(params) as *const u8;
            if size == 0 || data.is_null() {
                return Err("Basis Universal produced no data".to_string());
            }
            let file = std::slice::from_raw_parts(data, size);
            with_orientation(file, if options.y_flip { "ru" } else { "rd" })
        })();
        sys::bu_delete_comp_params(params);
        result
    }
}

fn u32_at(b: &[u8], at: usize) -> Result<u32, String> {
    b.get(at..at + 4).map(|v| u32::from_le_bytes(v.try_into().unwrap())).ok_or_else(|| "KTX2 header truncated".to_string())
}
fn u64_at(b: &[u8], at: usize) -> Result<u64, String> {
    b.get(at..at + 8).map(|v| u64::from_le_bytes(v.try_into().unwrap())).ok_or_else(|| "KTX2 header truncated".to_string())
}
fn range(b: &[u8], offset: u64, len: u64) -> Result<&[u8], String> {
    let (start, len) = (usize::try_from(offset).map_err(|e| e.to_string())?, usize::try_from(len).map_err(|e| e.to_string())?);
    b.get(start..start.checked_add(len).ok_or("KTX2 range overflows")?).ok_or_else(|| "KTX2 range outside the file".to_string())
}
fn pad(out: &mut Vec<u8>, align: usize) {
    while !out.len().is_multiple_of(align) {
        out.push(0);
    }
}

/// The key/value entries of a KTX2 file, in file order.
fn key_values(file: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    let kvd = range(file, u64::from(u32_at(file, 56)?), u64::from(u32_at(file, 60)?))?;
    let (mut at, mut entries) = (0, Vec::new());
    while at + 4 <= kvd.len() {
        let len = u32_at(kvd, at)? as usize;
        let entry = kvd.get(at + 4..at + 4 + len).ok_or("KTX2 key/value entry truncated")?;
        let split = entry.iter().position(|&b| b == 0).ok_or("KTX2 key without its NUL")?;
        entries.push((String::from_utf8_lossy(&entry[..split]).into_owned(), entry[split + 1..].to_vec()));
        at += (4 + len).div_ceil(4) * 4;
    }
    Ok(entries)
}

/// The `KTXorientation` value: "rd" stores the top row first, "ru" the bottom row first.
pub fn orientation(file: &[u8]) -> Result<Option<String>, String> {
    Ok(key_values(file)?
        .into_iter()
        .find(|(key, _)| key == "KTXorientation")
        .map(|(_, value)| String::from_utf8_lossy(value.strip_suffix(&[0]).unwrap_or(&value)).into_owned()))
}

/// Rewrites a KTX2 file with a `KTXorientation` entry. Basis Universal records
/// no orientation, and a player cannot flip a block-compressed upload, so the
/// file must say which row comes first. Sections keep the order the KTX2
/// specification requires; each level starts on a 16-byte boundary.
fn with_orientation(file: &[u8], value: &str) -> Result<Vec<u8>, String> {
    if file.len() < 80 || &file[..12] != b"\xABKTX 20\xBB\r\n\x1A\n" {
        return Err("Basis Universal did not write a KTX2 file".into());
    }
    let levels = u32_at(file, 40)?.max(1) as usize;
    let index_end = 80 + levels * 24;
    let dfd = range(file, u64::from(u32_at(file, 48)?), u64::from(u32_at(file, 52)?))?;
    let sgd = range(file, u64_at(file, 64)?, u64_at(file, 72)?)?;
    let mut entries: Vec<(String, Vec<u8>)> = key_values(file)?.into_iter().filter(|(key, _)| key != "KTXorientation").collect();
    entries.push(("KTXorientation".into(), format!("{value}\0").into_bytes()));
    entries.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    let mut out = file[..index_end].to_vec();
    let dfd_offset = out.len();
    out.extend_from_slice(dfd);
    pad(&mut out, 4);
    let kvd_offset = out.len();
    for (key, value) in &entries {
        let len = key.len() + 1 + value.len();
        out.extend_from_slice(&(len as u32).to_le_bytes());
        out.extend_from_slice(key.as_bytes());
        out.push(0);
        out.extend_from_slice(value);
        pad(&mut out, 4);
    }
    let kvd_len = out.len() - kvd_offset;
    let mut sgd_offset = 0;
    if !sgd.is_empty() {
        pad(&mut out, 8);
        sgd_offset = out.len();
        out.extend_from_slice(sgd);
    }
    // Levels are stored smallest first.
    let mut order: Vec<usize> = (0..levels).collect();
    order.sort_by_key(|&level| std::cmp::Reverse(level));
    for level in order {
        let at = 80 + level * 24;
        let data = range(file, u64_at(file, at)?, u64_at(file, at + 8)?)?;
        pad(&mut out, 16);
        let offset = out.len() as u64;
        out.extend_from_slice(data);
        out[at..at + 8].copy_from_slice(&offset.to_le_bytes());
    }
    out[48..52].copy_from_slice(&(dfd_offset as u32).to_le_bytes());
    out[56..60].copy_from_slice(&(kvd_offset as u32).to_le_bytes());
    out[60..64].copy_from_slice(&(kvd_len as u32).to_le_bytes());
    out[64..72].copy_from_slice(&(sgd_offset as u64).to_le_bytes());
    Ok(out)
}

/// Transcodes level 0 of a Basis KTX2 file (ETC1S or UASTC LDR 4x4) to RGBA8.
pub fn decode_rgba8(ktx2: &[u8]) -> Result<Decoded, String> {
    let len = u32::try_from(ktx2.len()).map_err(|_| "KTX2 file over 4 GiB".to_string())?;
    init();
    unsafe {
        let handle = sys::bt_ktx2_open(ktx2.as_ptr() as u64, len);
        if handle == 0 {
            return Err("not a Basis Universal KTX2 file".into());
        }
        let result = (|| {
            let mode = if sys::bt_ktx2_is_etc1s(handle) != 0 {
                Mode::Etc1s
            } else if sys::bt_ktx2_is_uastc_ldr_4x4(handle) != 0 {
                Mode::Uastc
            } else {
                return Err("the KTX2 file is not ETC1S or UASTC LDR 4x4".to_string());
            };
            let (width, height) = (sys::bt_ktx2_get_width(handle), sys::bt_ktx2_get_height(handle));
            if width == 0 || height == 0 || sys::bt_ktx2_get_levels(handle) == 0 {
                return Err("the KTX2 file has no image".to_string());
            }
            if sys::bt_ktx2_start_transcoding(handle) == 0 {
                return Err("Basis Universal could not start transcoding".to_string());
            }
            let pixels = width.checked_mul(height).ok_or("KTX2 image too large")?;
            let mut rgba = vec![0u8; pixels as usize * 4];
            let ok = sys::bt_ktx2_transcode_image_level(handle, 0, 0, 0, rgba.as_mut_ptr() as u64, pixels, TF_RGBA32, 0, 0, 0, -1, -1, 0);
            if ok == 0 {
                return Err("Basis Universal could not transcode the image".to_string());
            }
            Ok(Decoded { width, height, rgba, mode, has_alpha: sys::bt_ktx2_has_alpha(handle) != 0 })
        })();
        sys::bt_ktx2_close(handle);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gradient(width: u32, height: u32) -> Vec<u8> {
        let mut rgba = Vec::new();
        for y in 0..height {
            for x in 0..width {
                rgba.extend_from_slice(&[(x * 255 / width) as u8, (y * 255 / height) as u8, 128, if x < width / 2 { 255 } else { 64 }]);
            }
        }
        rgba
    }

    #[test]
    fn round_trips_both_modes_and_flips_rows() {
        let (w, h) = (64, 32);
        let source = gradient(w, h);
        for mode in [Mode::Etc1s, Mode::Uastc] {
            for y_flip in [false, true] {
                let options = EncodeOptions { mode, quality: 90, effort: 2, srgb: true, y_flip };
                let file = encode_rgba8(w, h, &source, options).unwrap();
                assert_eq!(&file[..12], b"\xABKTX 20\xBB\r\n\x1A\n");
                assert_eq!(orientation(&file).unwrap().as_deref(), Some(if y_flip { "ru" } else { "rd" }));
                assert!(key_values(&file).unwrap().iter().any(|(key, _)| key == "KTXwriter"));
                let decoded = decode_rgba8(&file).unwrap();
                assert_eq!((decoded.width, decoded.height, decoded.mode, decoded.has_alpha), (w, h, mode, true));
                // The first row stored is the top row, or the bottom row when flipped.
                let first_green = decoded.rgba[1];
                assert!(if y_flip { first_green > 200 } else { first_green < 30 }, "{mode:?} flip {y_flip}: {first_green}");
            }
        }
    }

    #[test]
    fn rejects_bad_input() {
        let options = EncodeOptions { mode: Mode::Uastc, quality: 50, effort: 2, srgb: true, y_flip: false };
        assert!(encode_rgba8(4, 4, &[0; 8], options).is_err());
        assert!(encode_rgba8(4, 4, &[0; 64], EncodeOptions { quality: 0, ..options }).is_err());
        assert!(decode_rgba8(b"not a texture").is_err());
    }
}
