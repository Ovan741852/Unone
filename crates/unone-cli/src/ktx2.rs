//! `game asset ktx2`: PNG images to KTX2 textures the players upload
//! GPU-compressed (see docs/ktx2-textures.md). Which images to convert is the
//! project's choice; this reports what each conversion costs so it can choose.
use std::path::{Path, PathBuf};

use serde::Serialize;
use unone_basisu::{EncodeOptions, Mode};
use unone_engine::{Diagnostic, EngineResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Ktx2Mode {
    /// Close to the source; about half the size of the PNG for typical art.
    Uastc,
    /// Smallest files; blocky on fine detail and sharp edges.
    Etc1s,
}

pub(crate) struct Ktx2Request {
    pub inputs: Vec<PathBuf>,
    pub output: Option<PathBuf>,
    pub output_dir: Option<PathBuf>,
    pub mode: Ktx2Mode,
    pub quality: u8,
    pub effort: u8,
    pub linear: bool,
}

#[derive(Debug, Serialize)]
pub(crate) struct Ktx2Image {
    input: String,
    output: String,
    width: u32,
    height: u32,
    input_bytes: u64,
    output_bytes: usize,
    /// GPU memory once uploaded: one byte per pixel as BC7, ASTC 4x4 or ETC2,
    /// against `rgba_bytes` for a PNG or WebP texture. Sides that are not
    /// multiples of 4 upload as RGBA.
    gpu_bytes: u64,
    rgba_bytes: u64,
    /// Peak signal-to-noise ratio of the decoded file against the source, in dB.
    /// Colour counts only pixels the source does not leave fully transparent.
    psnr_rgb_db: f64,
    psnr_alpha_db: f64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    notes: Vec<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct Ktx2Report {
    mode: Ktx2Mode,
    quality: u8,
    effort: u8,
    srgb: bool,
    images: Vec<Ktx2Image>,
    input_bytes: u64,
    output_bytes: u64,
    gpu_bytes: u64,
    rgba_bytes: u64,
}

fn fail(code: &str, summary: impl Into<String>, explanation: impl Into<String>) -> EngineResult<Ktx2Report> {
    EngineResult::failure(Diagnostic::error(code, summary, explanation))
}

pub(crate) fn run(request: Ktx2Request) -> EngineResult<Ktx2Report> {
    if request.inputs.is_empty() {
        return fail("KTX2_INPUT_MISSING", "No input image", "Pass one or more PNG files.");
    }
    if request.output.is_some() == request.output_dir.is_some() {
        return fail(
            "KTX2_OUTPUT_INVALID",
            "Name either --output or --output-dir",
            "--output names the file for a single input; --output-dir writes <name>.ktx2 for each input.",
        );
    }
    if request.output.is_some() && request.inputs.len() != 1 {
        return fail("KTX2_OUTPUT_INVALID", "--output takes a single input", "Use --output-dir for several inputs.");
    }
    if !(1..=100).contains(&request.quality) || request.effort > 10 {
        return fail(
            "KTX2_OPTIONS_INVALID",
            "Quality is 1 to 100 and effort 0 to 10",
            "Higher quality costs bytes; higher effort costs time.",
        );
    }
    let options = EncodeOptions {
        mode: match request.mode {
            Ktx2Mode::Uastc => Mode::Uastc,
            Ktx2Mode::Etc1s => Mode::Etc1s,
        },
        quality: request.quality,
        effort: request.effort,
        srgb: !request.linear,
        y_flip: true,
    };
    let mut images = Vec::new();
    for input in &request.inputs {
        let output = match (&request.output, &request.output_dir) {
            (Some(output), _) => output.clone(),
            (None, Some(dir)) => dir.join(Path::new(input.file_stem().unwrap_or_default()).with_extension("ktx2")),
            (None, None) => unreachable!(),
        };
        match convert(input, &output, options) {
            Ok(image) => images.push(image),
            Err(diagnostic) => return EngineResult::failure(*diagnostic),
        }
    }
    let sum = |f: fn(&Ktx2Image) -> u64| images.iter().map(f).sum();
    EngineResult::success(Ktx2Report {
        mode: request.mode,
        quality: request.quality,
        effort: request.effort,
        srgb: !request.linear,
        input_bytes: sum(|i| i.input_bytes),
        output_bytes: sum(|i| i.output_bytes as u64),
        gpu_bytes: sum(|i| i.gpu_bytes),
        rgba_bytes: sum(|i| i.rgba_bytes),
        images,
    })
}

fn read_png(path: &Path) -> Result<(u32, u32, Vec<u8>), String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut decoder = png::Decoder::new(std::io::BufReader::new(file));
    decoder.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let mut pixels = vec![0; reader.output_buffer_size().ok_or("PNG too large")?];
    let info = reader.next_frame(&mut pixels).map_err(|e| e.to_string())?;
    pixels.truncate(info.buffer_size());
    let rgba = match info.color_type {
        png::ColorType::Rgba => pixels,
        png::ColorType::GrayscaleAlpha => pixels.chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
        other => return Err(format!("unexpected PNG colour type {other:?} after expansion")),
    };
    Ok((info.width, info.height, rgba))
}

/// Gives fully transparent pixels next to the picture its colours. A block
/// texture is filtered before its colour meets its alpha, so whatever an editor
/// left under the transparent pixels (often black) would show as a thin rim.
fn bleed_colours(rgba: &mut [u8], width: usize, height: usize) {
    const REACH: usize = 4;
    let mut coloured: Vec<bool> = rgba.chunks_exact(4).map(|pixel| pixel[3] != 0).collect();
    for _ in 0..REACH {
        let mut filled = Vec::new();
        for at in (0..coloured.len()).filter(|&at| !coloured[at]) {
            let (x, y) = (at % width, at / width);
            let (mut sum, mut count) = ([0u32; 3], 0);
            for ny in y.saturating_sub(1)..(y + 2).min(height) {
                for nx in x.saturating_sub(1)..(x + 2).min(width) {
                    let near = ny * width + nx;
                    if coloured[near] {
                        (0..3).for_each(|i| sum[i] += u32::from(rgba[near * 4 + i]));
                        count += 1;
                    }
                }
            }
            if count > 0 {
                filled.push((at, sum.map(|value| (value / count) as u8)));
            }
        }
        for (at, colour) in filled {
            rgba[at * 4..at * 4 + 3].copy_from_slice(&colour);
            coloured[at] = true;
        }
    }
}

fn psnr(squared_error: f64, samples: u64) -> f64 {
    if samples == 0 || squared_error == 0.0 {
        return 99.0;
    }
    let db = 10.0 * (255.0f64 * 255.0 / (squared_error / samples as f64)).log10();
    (db * 10.0).round() / 10.0
}

fn convert(input: &Path, output: &Path, options: EncodeOptions) -> Result<Ktx2Image, Box<Diagnostic>> {
    let error = |code: &str, summary: String, explanation: String| Box::new(Diagnostic::error(code, summary, explanation));
    let shown = input.display().to_string().replace(std::path::MAIN_SEPARATOR, "/");
    let (width, height, mut rgba) = read_png(input).map_err(|e| {
        error("KTX2_INPUT_UNREADABLE", format!("{shown} is not a readable PNG"), format!("{e}. game asset ktx2 converts PNG files."))
    })?;
    if options.srgb {
        bleed_colours(&mut rgba, width as usize, height as usize);
    }
    let file = unone_basisu::encode_rgba8(width, height, &rgba, options)
        .map_err(|e| error("KTX2_ENCODE_FAILED", format!("{shown} could not be encoded"), e))?;
    let decoded = unone_basisu::decode_rgba8(&file)
        .map_err(|e| error("KTX2_ENCODE_FAILED", format!("{shown} encoded to a file that does not decode"), e))?;
    // The file stores the bottom row first.
    let row = width as usize * 4;
    let (mut rgb_error, mut rgb_samples, mut alpha_error) = (0.0, 0u64, 0.0);
    for y in 0..height as usize {
        let source = &rgba[y * row..(y + 1) * row];
        let stored = &decoded.rgba[(height as usize - 1 - y) * row..(height as usize - y) * row];
        for (s, d) in source.chunks_exact(4).zip(stored.chunks_exact(4)) {
            let diff = |i: usize| (f64::from(s[i]) - f64::from(d[i])).powi(2);
            alpha_error += diff(3);
            if s[3] != 0 {
                rgb_error += diff(0) + diff(1) + diff(2);
                rgb_samples += 3;
            }
        }
    }
    if let Some(parent) = output.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .map_err(|e| error("KTX2_OUTPUT_UNWRITABLE", format!("Could not create {}", parent.display()), e.to_string()))?;
    }
    std::fs::write(output, &file)
        .map_err(|e| error("KTX2_OUTPUT_UNWRITABLE", format!("Could not write {}", output.display()), e.to_string()))?;
    let rgba_bytes = u64::from(width) * u64::from(height) * 4;
    let mut notes = Vec::new();
    let gpu_bytes = if !width.is_multiple_of(4) || !height.is_multiple_of(4) {
        notes.push(format!(
            "{width}x{height} is not a multiple of 4, so players upload it as uncompressed RGBA: resize it to keep the GPU saving"
        ));
        rgba_bytes
    } else {
        u64::from(width / 4) * u64::from(height / 4) * 16
    };
    Ok(Ktx2Image {
        input: shown,
        output: output.display().to_string().replace(std::path::MAIN_SEPARATOR, "/"),
        width,
        height,
        input_bytes: std::fs::metadata(input).map(|m| m.len()).unwrap_or(0),
        output_bytes: file.len(),
        gpu_bytes,
        rgba_bytes,
        psnr_rgb_db: psnr(rgb_error, rgb_samples),
        psnr_alpha_db: psnr(alpha_error, u64::from(width) * u64::from(height)),
        notes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_png(path: &Path, width: u32, height: u32) {
        let mut rgba = Vec::new();
        for y in 0..height {
            for x in 0..width {
                rgba.extend_from_slice(&[(x * 8) as u8, (y * 8) as u8, 90, if x == 0 { 0 } else { 255 }]);
            }
        }
        let mut encoder = png::Encoder::new(std::fs::File::create(path).unwrap(), width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.write_header().unwrap().write_image_data(&rgba).unwrap();
    }

    fn request(inputs: Vec<PathBuf>, output_dir: &Path) -> Ktx2Request {
        Ktx2Request {
            inputs,
            output: None,
            output_dir: Some(output_dir.into()),
            mode: Ktx2Mode::Uastc,
            quality: 75,
            effort: 2,
            linear: false,
        }
    }

    #[test]
    fn converts_a_batch_and_reports_costs() {
        let dir = tempfile::tempdir().unwrap();
        write_png(&dir.path().join("a.png"), 32, 16);
        write_png(&dir.path().join("b.png"), 30, 16);
        let out = dir.path().join("out");
        let result = run(request(vec![dir.path().join("a.png"), dir.path().join("b.png")], &out));
        assert!(result.ok, "{:?}", result.diagnostics);
        let report = result.value.unwrap();
        assert_eq!(report.images.len(), 2);
        let a = &report.images[0];
        assert_eq!((a.width, a.height, a.gpu_bytes, a.rgba_bytes), (32, 16, 512, 2048));
        assert!(a.psnr_rgb_db > 30.0 && a.psnr_alpha_db > 30.0, "{a:?}");
        assert!(a.notes.is_empty() && !report.images[1].notes.is_empty());
        assert_eq!(report.images[1].gpu_bytes, report.images[1].rgba_bytes);
        let file = std::fs::read(out.join("a.ktx2")).unwrap();
        assert_eq!(unone_basisu::orientation(&file).unwrap().as_deref(), Some("ru"));
    }

    #[test]
    fn transparent_pixels_take_the_colour_beside_them_and_stay_transparent() {
        let mut row: Vec<u8> = [[200, 100, 50, 255]].into_iter().chain([[0; 4]; 6]).flatten().collect();
        bleed_colours(&mut row, 7, 1);
        assert_eq!(row[4..8], [200, 100, 50, 0]);
        assert_eq!((&row[16..20], &row[20..24]), (&[200, 100, 50, 0][..], &[0; 4][..]), "no further than four pixels");
        assert_eq!(row[..4], [200, 100, 50, 255]);
    }

    #[test]
    fn explains_bad_requests() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("x.png"), b"nope").unwrap();
        let bad = run(request(vec![dir.path().join("x.png")], dir.path()));
        assert_eq!(bad.diagnostics[0].code, "KTX2_INPUT_UNREADABLE");
        let both = run(Ktx2Request { output: Some(dir.path().join("y.ktx2")), ..request(vec![dir.path().join("x.png")], dir.path()) });
        assert_eq!(both.diagnostics[0].code, "KTX2_OUTPUT_INVALID");
        let none = run(request(vec![], dir.path()));
        assert_eq!(none.diagnostics[0].code, "KTX2_INPUT_MISSING");
    }
}
