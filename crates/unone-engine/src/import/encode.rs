//! How a product becomes the bytes of its asset's file: which engine encoding
//! it passes through (PNG, lossless WebP, FLAC, MP3) and the encoders.
use super::{ImportReport, error};
use crate::{AssetSpec, Diagnostic, ImportValue};
use serde::Serialize;
use std::collections::HashMap;
use std::path::Path;

// Changes to the file encoder reuse the importer cache's straight RGBA products.
pub(super) const PNG_ENCODING_VERSION: u8 = 1;
pub(super) const WEBP_ENCODING_VERSION: u8 = 1;
pub(super) const FLAC_ENCODING_VERSION: u8 = 1;
pub(super) const MP3_ENCODING_VERSION: u8 = 1;

/// An indexed PNG can store up to 256 distinct straight RGBA values. Entries
/// with identical RGB and different alpha must remain distinct, including RGB
/// behind alpha zero. Use first occurrence order to keep encoding deterministic.
fn indexed_png(width: u32, height: u32, rgba: &[u8]) -> Result<Option<Vec<u8>>, png::EncodingError> {
    let mut lookup = HashMap::new();
    let mut palette = Vec::new();
    let mut alpha = Vec::new();
    let mut indices = Vec::new();
    for pixel in rgba.chunks_exact(4) {
        let color = [pixel[0], pixel[1], pixel[2], pixel[3]];
        let index = match lookup.get(&color) {
            Some(&index) => index,
            None => {
                let Ok(index) = u8::try_from(lookup.len()) else { return Ok(None) };
                lookup.insert(color, index);
                palette.extend_from_slice(&pixel[..3]);
                alpha.push(pixel[3]);
                index
            }
        };
        indices.push(index);
    }
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, width, height);
    encoder.set_color(png::ColorType::Indexed);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::High);
    encoder.set_filter(png::Filter::NoFilter);
    encoder.set_palette(palette);
    if let Some(last) = alpha.iter().rposition(|&a| a != 255) {
        alpha.truncate(last + 1);
        encoder.set_trns(alpha);
    }
    encoder.write_header()?.write_image_data(&indices)?;
    Ok(Some(bytes))
}

pub(super) fn wants_webp(asset: &AssetSpec) -> bool {
    Path::new(&asset.source).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("webp"))
        || asset.encoding.as_ref().is_some_and(|e| e.format.eq_ignore_ascii_case("webp"))
}

// Only the build host encodes WebP. Keep the encoder out of both player runtimes.
/// An audio asset declared as FLAC: its importer gives PCM WAV bytes and the file holds them compressed losslessly.
pub(super) fn wants_flac(asset: &AssetSpec) -> bool {
    asset.kind == "audio"
        && (Path::new(&asset.source).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("flac"))
            || asset.encoding.as_ref().is_some_and(|e| e.format.eq_ignore_ascii_case("flac")))
}

/// An audio asset declared as MP3: its importer gives PCM WAV bytes and the file holds them as LAME VBR MP3.
pub(super) fn wants_mp3(asset: &AssetSpec) -> bool {
    asset.kind == "audio"
        && (Path::new(&asset.source).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("mp3"))
            || asset.encoding.as_ref().is_some_and(|e| e.format.eq_ignore_ascii_case("mp3")))
}

fn encode_webp(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, Box<Diagnostic>> {
    use std::io::Write;
    use std::process::{Command, Stdio};

    let python = std::env::var_os("UNONE_PYTHON").unwrap_or_else(|| if cfg!(windows) { "python".into() } else { "python3".into() });
    let mut child = Command::new(&python)
        .arg("-I")
        .arg("-c")
        .arg(include_str!("../import_webp.py"))
        .arg(width.to_string())
        .arg(height.to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            error(
                "IMPORT_ENCODE_FAILED",
                format!("Lossless WebP import requires Python with Pillow/libwebp. Set UNONE_PYTHON to its executable ({python:?}: {e})."),
            )
        })?;
    let write = child.stdin.take().expect("piped input").write_all(rgba);
    let output = child.wait_with_output().map_err(|e| error("IMPORT_ENCODE_FAILED", e.to_string()))?;
    if !output.status.success() {
        return Err(error(
            "IMPORT_ENCODE_FAILED",
            format!(
                "Lossless WebP import failed with {python:?}. Set UNONE_PYTHON to a Python with Pillow/libwebp. {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ),
        ));
    }
    write.map_err(|e| error("IMPORT_ENCODE_FAILED", e.to_string()))?;
    if !output.stdout.starts_with(b"RIFF") || output.stdout.get(8..16) != Some(b"WEBPVP8L") {
        return Err(error("IMPORT_ENCODE_FAILED", "Python did not return a lossless WebP image"));
    }
    Ok(output.stdout)
}

pub(super) fn encode(value: &ImportValue, asset: &AssetSpec) -> Result<Vec<u8>, Box<Diagnostic>> {
    match value {
        ImportValue::Bytes(bytes) if wants_flac(asset) => {
            crate::flac::encode_wav(bytes).map_err(|e| error("IMPORT_ENCODE_FAILED", format!("asset '{}': {e}", asset.id)))
        }
        ImportValue::Bytes(bytes) if wants_mp3(asset) => {
            crate::mp3::encode_wav(bytes).map_err(|e| error("IMPORT_ENCODE_FAILED", format!("asset '{}': {e}", asset.id)))
        }
        ImportValue::Bytes(bytes) => Ok(bytes.clone()),
        // Products are read by hosts, not people: no indentation (it tripled large tables).
        ImportValue::Json(value) => serde_json::to_vec(value).map_err(|e| error("IMPORT_ENCODE_FAILED", e.to_string())),
        ImportValue::Image { width, height, rgba } => {
            if wants_webp(asset) {
                return encode_webp(*width, *height, rgba);
            }
            let mut bytes = Vec::new();
            let mut encoder = png::Encoder::new(&mut bytes, *width, *height);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.set_compression(png::Compression::High);
            encoder
                .write_header()
                .and_then(|mut writer| writer.write_image_data(rgba))
                .map_err(|e| error("IMPORT_ENCODE_FAILED", e.to_string()))?;
            if let Some(indexed) = indexed_png(*width, *height, rgba).map_err(|e| error("IMPORT_ENCODE_FAILED", e.to_string()))?
                && indexed.len() < bytes.len()
            {
                return Ok(indexed);
            }
            Ok(bytes)
        }
    }
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum ImageEncoding {
    Png(u8),
    Webp(u8),
    Flac(u8),
    Mp3(u8),
}

/// The engine encoding a product passes through on its way into the asset's file; None writes it as it is.
pub(super) fn product_encoding(value: &ImportValue, asset: &AssetSpec) -> Option<ImageEncoding> {
    match value {
        ImportValue::Image { .. } if wants_webp(asset) => Some(ImageEncoding::Webp(WEBP_ENCODING_VERSION)),
        ImportValue::Image { .. } => Some(ImageEncoding::Png(PNG_ENCODING_VERSION)),
        ImportValue::Bytes(_) if wants_flac(asset) => Some(ImageEncoding::Flac(FLAC_ENCODING_VERSION)),
        ImportValue::Bytes(_) if wants_mp3(asset) => Some(ImageEncoding::Mp3(MP3_ENCODING_VERSION)),
        _ => None,
    }
}

impl ImportReport {
    /// Counts one encoded product as reused (its file checked by content) or encoded this prepare.
    pub(super) fn count_encoding(&mut self, encoding: Option<ImageEncoding>, reused: bool) {
        match (encoding, reused) {
            (Some(ImageEncoding::Png(_)), true) => self.png_reused += 1,
            (Some(ImageEncoding::Png(_)), false) => self.png_encoded += 1,
            (Some(ImageEncoding::Webp(_)), true) => self.webp_reused += 1,
            (Some(ImageEncoding::Webp(_)), false) => self.webp_encoded += 1,
            (Some(ImageEncoding::Flac(_)), true) => self.flac_reused += 1,
            (Some(ImageEncoding::Flac(_)), false) => self.flac_encoded += 1,
            (Some(ImageEncoding::Mp3(_)), true) => self.mp3_reused += 1,
            (Some(ImageEncoding::Mp3(_)), false) => self.mp3_encoded += 1,
            (None, _) => {}
        }
    }
}
