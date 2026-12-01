//! Import preparation: before a host reads or packs a project's assets, every
//! asset that declares `import` gets its file produced by the named importer
//! from read-only sources. Importers are project Luau modules (registered in
//! project.unone.json `import.importers`), so a game adds source formats
//! without engine changes; the engine owns file access, typing, caching,
//! encoding products into engine formats and provenance. Results are cached by
//! everything that determines them, and a stamp of every file the last prepare
//! read or wrote lets an unchanged project skip even the hashing.
//! See docs/import-pipeline.md.
use crate::{AssetSpec, Diagnostic, ImportPortType, ImportValue, ProjectConfig};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Component, Path, PathBuf};

const CACHE_DIR: &str = ".unone/import-cache";
/// Machine-local import root paths: {"<root>": "<directory>"}; never committed.
pub const LOCAL_ROOTS_FILE: &str = ".unone/import-roots.json";
pub const PROVENANCE_FILE: &str = ".unone/import-provenance.json";
const STAMP_FILE: &str = ".unone/import-stamp.json";
// Changes to the file encoder reuse the importer cache's straight RGBA products.
const PNG_ENCODING_VERSION: u8 = 1;
const WEBP_ENCODING_VERSION: u8 = 1;
const FLAC_ENCODING_VERSION: u8 = 1;
const MP3_ENCODING_VERSION: u8 = 1;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ImportReport {
    pub imports: usize,
    /// Answered by the stamp: nothing the last prepare read or wrote has
    /// changed, so no source was read and no product checked.
    #[serde(default)]
    pub up_to_date: bool,
    pub ran: usize,
    pub cached: usize,
    /// Image products passed to the PNG encoder during this prepare.
    #[serde(default)]
    pub png_encoded: usize,
    /// PNG files checked by content against a previous successful prepare.
    #[serde(default)]
    pub png_reused: usize,
    #[serde(default)]
    pub webp_encoded: usize,
    #[serde(default)]
    pub webp_reused: usize,
    /// PCM WAV products of audio assets declared `.flac`, compressed (losslessly) this prepare.
    #[serde(default)]
    pub flac_encoded: usize,
    #[serde(default)]
    pub flac_reused: usize,
    /// PCM WAV products of audio assets declared `.mp3`, encoded (LAME VBR) this prepare.
    #[serde(default)]
    pub mp3_encoded: usize,
    #[serde(default)]
    pub mp3_reused: usize,
    pub written: usize,
    pub unchanged: usize,
    /// Assets kept as they are because a root they read is not on this machine.
    pub unverified: Vec<String>,
}

fn error(code: &str, message: impl Into<String>) -> Box<Diagnostic> {
    Box::new(Diagnostic::error(code, "Asset import failed", message.into()))
}
fn sha256(bytes: &[u8]) -> String { format!("{:x}", Sha256::digest(bytes)) }

fn read_png_input(asset_id: &str, path: &Path) -> Result<ImportValue, Box<Diagnostic>> {
    let file = std::fs::File::open(path).map_err(|e| error("IMPORT_SOURCE_READ", format!("asset:{asset_id}: {e}")))?;
    let invalid = |reason: &str| error("IMPORT_IMAGE_INVALID", format!("asset:{asset_id} ({}): {reason}", path.display()));
    let decode_error = |e: png::DecodingError| invalid(&e.to_string());
    let mut decoder = png::Decoder::new(std::io::BufReader::new(file));
    decoder.set_ignore_text_chunk(true);
    decoder.set_ignore_iccp_chunk(true);
    decoder.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
    let header = decoder.read_header_info().map_err(decode_error)?;
    let (width, height) = (header.width, header.height);
    let side = 1..=crate::runtime::import_nodes::MAX_IMAGE_SIDE;
    // The png crate limits its working storage separately from our output buffer.
    let pixels = u64::from(width) * u64::from(height);
    if !side.contains(&width) || !side.contains(&height) || pixels > (64 << 20) / 4 {
        return Err(invalid(&format!("{width}x{height} exceeds the import image limits (16384 per side, 64 MiB RGBA)")));
    }
    let mut reader = decoder.read_info().map_err(decode_error)?;
    if reader.info().animation_control.is_some() {
        return Err(invalid("an image input requires a single static PNG"));
    }
    let mut rgba = vec![0; pixels as usize * 4];
    let frame = reader.next_frame(&mut rgba).map_err(decode_error)?;
    reader.finish().map_err(decode_error)?;
    match (frame.color_type, frame.bit_depth) {
        (png::ColorType::Rgba, png::BitDepth::Eight) => {}
        (png::ColorType::GrayscaleAlpha, png::BitDepth::Eight) => {
            // Expand backwards so the decoded gray/alpha pairs can share the RGBA buffer.
            for i in (0..rgba.len() / 4).rev() {
                let (gray, alpha) = (rgba[2 * i], rgba[2 * i + 1]);
                rgba[4 * i..4 * i + 4].copy_from_slice(&[gray, gray, gray, alpha]);
            }
        }
        _ => return Err(invalid("PNG could not be normalized to RGBA8")),
    }
    Ok(ImportValue::Image { width, height, rgba })
}

/// A relative path that stays inside its root.
fn contained(root: &Path, relative: &str) -> Result<PathBuf, Box<Diagnostic>> {
    let path = Path::new(relative);
    if relative.is_empty() || path.is_absolute() || path.components().any(|c| !matches!(c, Component::Normal(_))) {
        return Err(error("IMPORT_PATH_INVALID", format!("'{relative}' must be a relative path without '..'")));
    }
    Ok(root.join(path))
}

fn value_hash(value: &ImportValue) -> String {
    let mut hasher = Sha256::new();
    match value {
        ImportValue::Bytes(bytes) => { hasher.update(b"bytes\0"); hasher.update(bytes); }
        ImportValue::Image { width, height, rgba } => {
            hasher.update(b"image\0"); hasher.update(width.to_le_bytes()); hasher.update(height.to_le_bytes()); hasher.update(rgba);
        }
        ImportValue::Json(value) => { hasher.update(b"json\0"); hasher.update(value.to_string().as_bytes()); }
    }
    format!("{:x}", hasher.finalize())
}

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

fn wants_webp(asset: &AssetSpec) -> bool {
    Path::new(&asset.source).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("webp"))
        || asset.encoding.as_ref().is_some_and(|e| e.format.eq_ignore_ascii_case("webp"))
}

// Only the build host encodes WebP. Keep the encoder out of both player runtimes.
/// An audio asset declared as FLAC: its importer gives PCM WAV bytes and the file holds them compressed losslessly.
fn wants_flac(asset: &AssetSpec) -> bool {
    asset.kind == "audio" && (Path::new(&asset.source).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("flac"))
        || asset.encoding.as_ref().is_some_and(|e| e.format.eq_ignore_ascii_case("flac")))
}

/// An audio asset declared as MP3: its importer gives PCM WAV bytes and the file holds them as LAME VBR MP3.
fn wants_mp3(asset: &AssetSpec) -> bool {
    asset.kind == "audio" && (Path::new(&asset.source).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("mp3"))
        || asset.encoding.as_ref().is_some_and(|e| e.format.eq_ignore_ascii_case("mp3")))
}

fn encode_webp(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, Box<Diagnostic>> {
    use std::io::Write;
    use std::process::{Command, Stdio};

    let python = std::env::var_os("UNONE_PYTHON")
        .unwrap_or_else(|| if cfg!(windows) { "python".into() } else { "python3".into() });
    let mut child = Command::new(&python)
        .arg("-I").arg("-c").arg(include_str!("import_webp.py"))
        .arg(width.to_string()).arg(height.to_string())
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())
        .spawn().map_err(|e| error("IMPORT_ENCODE_FAILED", format!(
            "Lossless WebP import requires Python with Pillow/libwebp. Set UNONE_PYTHON to its executable ({python:?}: {e})."
        )))?;
    let write = child.stdin.take().expect("piped input").write_all(rgba);
    let output = child.wait_with_output().map_err(|e| error("IMPORT_ENCODE_FAILED", e.to_string()))?;
    if !output.status.success() {
        return Err(error("IMPORT_ENCODE_FAILED", format!(
            "Lossless WebP import failed with {python:?}. Set UNONE_PYTHON to a Python with Pillow/libwebp. {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    write.map_err(|e| error("IMPORT_ENCODE_FAILED", e.to_string()))?;
    if !output.stdout.starts_with(b"RIFF") || output.stdout.get(8..16) != Some(b"WEBPVP8L") {
        return Err(error("IMPORT_ENCODE_FAILED", "Python did not return a lossless WebP image"));
    }
    Ok(output.stdout)
}

fn encode(value: &ImportValue, asset: &AssetSpec) -> Result<Vec<u8>, Box<Diagnostic>> {
    match value {
        ImportValue::Bytes(bytes) if wants_flac(asset) => crate::flac::encode_wav(bytes)
            .map_err(|e| error("IMPORT_ENCODE_FAILED", format!("asset '{}': {e}", asset.id))),
        ImportValue::Bytes(bytes) if wants_mp3(asset) => crate::mp3::encode_wav(bytes)
            .map_err(|e| error("IMPORT_ENCODE_FAILED", format!("asset '{}': {e}", asset.id))),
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
            encoder.write_header().and_then(|mut writer| writer.write_image_data(rgba))
                .map_err(|e| error("IMPORT_ENCODE_FAILED", e.to_string()))?;
            if let Some(indexed) = indexed_png(*width, *height, rgba)
                .map_err(|e| error("IMPORT_ENCODE_FAILED", e.to_string()))?
                && indexed.len() < bytes.len()
            {
                return Ok(indexed);
            }
            Ok(bytes)
        }
    }
}

// The cache keeps each product's data beside a description of its type.
fn cache_store(dir: &Path, outputs: &BTreeMap<String, ImportValue>) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let mut meta = serde_json::Map::new();
    for (port, value) in outputs {
        let (kind, data) = match value {
            ImportValue::Bytes(bytes) => (json!({"type": "bytes"}), bytes.clone()),
            ImportValue::Image { width, height, rgba } => (json!({"type": "image", "width": width, "height": height}), rgba.clone()),
            ImportValue::Json(value) => (json!({"type": "json"}), value.to_string().into_bytes()),
        };
        std::fs::write(dir.join(format!("{port}.bin")), data)?;
        meta.insert(port.clone(), kind);
    }
    std::fs::write(dir.join("meta.json"), Value::Object(meta).to_string())
}
fn cache_load(dir: &Path) -> Option<BTreeMap<String, ImportValue>> {
    let meta: BTreeMap<String, Value> = serde_json::from_slice(&std::fs::read(dir.join("meta.json")).ok()?).ok()?;
    let mut outputs = BTreeMap::new();
    for (port, kind) in meta {
        let data = std::fs::read(dir.join(format!("{port}.bin"))).ok()?;
        outputs.insert(port, match kind["type"].as_str()? {
            "bytes" => ImportValue::Bytes(data),
            "image" => ImportValue::Image { width: kind["width"].as_u64()? as u32, height: kind["height"].as_u64()? as u32, rgba: data },
            "json" => ImportValue::Json(serde_json::from_slice(&data).ok()?),
            _ => return None,
        });
    }
    Some(outputs)
}

/// `${NAME}` expands an environment variable; an unset one leaves no match.
fn expand(text: &str) -> Option<String> {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("${") {
        let end = rest[start..].find('}')? + start;
        out.push_str(&rest[..start]);
        out.push_str(&std::env::var(&rest[start + 2..end]).ok()?);
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    Some(out)
}

/// Where each declared root is on this machine: the local file, then the
/// UNONE_IMPORT_ROOT_<NAME> variable, then the first existing candidate.
fn resolve_roots(project: &Path, config: &crate::ImportConfig) -> BTreeMap<String, Option<PathBuf>> {
    let local: BTreeMap<String, String> = std::fs::read(project.join(LOCAL_ROOTS_FILE)).ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
    config.roots.iter().map(|(name, root)| {
        let variable = format!("UNONE_IMPORT_ROOT_{}", name.to_ascii_uppercase().replace('-', "_"));
        let found = local.get(name).cloned().or_else(|| std::env::var(variable).ok()).into_iter()
            .chain(root.candidates.iter().filter_map(|c| expand(c)))
            .map(PathBuf::from).find(|path| path.is_dir());
        (name.clone(), found)
    }).collect()
}

/// A file's size and modification time; None when it does not exist.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct FileStamp { len: u64, modified_ns: u64 }
fn file_stamp(path: &Path) -> Option<FileStamp> {
    let meta = std::fs::metadata(path).ok()?;
    let modified = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some(FileStamp { len: meta.len(), modified_ns: u64::try_from(modified.as_nanos()).ok()? })
}

/// Every file the last successful prepare read or wrote, with where the roots
/// were, so an unchanged project is recognised by metadata alone (as make and
/// ninja do). A file whose time is not older than the stamp may have changed
/// within one clock tick of being recorded, so it never counts as unchanged.
/// The project file counts by what imports read of it (`config`), so adding a
/// test or a system to it leaves the imports up to date.
#[derive(Serialize, Deserialize)]
struct ImportStamp {
    engine: String,
    #[serde(default)]
    png_encoding: u8,
    written_ns: u64,
    #[serde(default)]
    config: String,
    roots: BTreeMap<String, Option<PathBuf>>,
    files: BTreeMap<PathBuf, Option<FileStamp>>,
    imports: usize,
    unverified: Vec<String>,
}
fn stamped_report(path: &Path, roots: &BTreeMap<String, Option<PathBuf>>, config: &str) -> Option<ImportReport> {
    let stamp: ImportStamp = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    if stamp.png_encoding != PNG_ENCODING_VERSION || stamp.engine != env!("CARGO_PKG_VERSION") || stamp.roots != *roots || stamp.config != config { return None; }
    for (file, recorded) in &stamp.files {
        if file_stamp(file) != *recorded || recorded.as_ref().is_some_and(|r| r.modified_ns >= stamp.written_ns) { return None; }
    }
    Some(ImportReport { imports: stamp.imports, up_to_date: true, unverified: stamp.unverified, ..ImportReport::default() })
}

enum Input<'a> { Root { root: &'a str, path: &'a str }, Asset(&'a str) }
fn parse_input(text: &str) -> Result<Input<'_>, Box<Diagnostic>> {
    if let Some(id) = text.strip_prefix("asset:") { return Ok(Input::Asset(id)); }
    let (root, path) = text.split_once(':').filter(|(r, p)| !r.is_empty() && !p.is_empty())
        .ok_or_else(|| error("IMPORT_INPUT_INVALID", format!("'{text}' must be <root>:<path> or asset:<id>")))?;
    Ok(Input::Root { root, path })
}

struct Importer { module: String, module_sha256: String, source: String, node: String, definition: crate::ImportNodeDefinition }

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
enum ImageEncoding { Png(u8), Webp(u8), Flac(u8), Mp3(u8) }

// Only read these two fields of each previous output, and only after a project stamp miss.
#[derive(Deserialize)]
struct PreviousOutput {
    encoded_image_key: Option<String>,
    sha256: String,
}

#[derive(Deserialize)]
struct PreviousProvenance {
    version: u32,
    assets: BTreeMap<String, PreviousOutput>,
}

fn verified_image_digest(previous: Option<&PreviousOutput>, image_key: &str, artifact: &Path) -> Option<(String, FileStamp)> {
    let previous = previous.filter(|row| row.encoded_image_key.as_deref() == Some(image_key))?;
    let stamp = file_stamp(artifact)?;
    let digest = sha256(&std::fs::read(artifact).ok()?);
    (digest == previous.sha256).then_some((digest, stamp))
}

/// Brings every imported asset's file up to date. Projects without imports
/// return at once; a project or manifest that cannot be read is left to the
/// host's own loading, which reports it.
pub fn prepare_imports(project_root: &Path) -> Result<ImportReport, Box<Diagnostic>> {
    let Ok((config, paths)) = crate::ProjectPaths::discover(project_root) else { return Ok(ImportReport::default()) };
    let config: ProjectConfig = config;
    if paths.asset_manifest.is_none() { return Ok(ImportReport::default()); }
    let Ok(manifest) = crate::asset::load_declared_manifest(&paths) else { return Ok(ImportReport::default()) };
    let imported: Vec<&AssetSpec> = manifest.assets.iter().filter(|a| a.import.is_some()).collect();
    let mut report = ImportReport { imports: imported.len(), ..ImportReport::default() };
    if imported.is_empty() { return Ok(report); }
    let root = paths.root.clone();
    let import_config = config.import.clone().unwrap_or_default();
    let roots = resolve_roots(&root, &import_config);
    let stamp_path = root.join(STAMP_FILE);
    // What imports read of the project file: its import section and where the manifest is.
    let mut stamp_config = json!({"import": config.import, "asset_manifest": config.asset_manifest});
    if imported.iter().any(|a| a.kind == "texture2d" && wants_webp(a)) {
        // An older preparer could have written PNG bytes under a WebP declaration.
        stamp_config["webp_encoding"] = json!(WEBP_ENCODING_VERSION);
    }
    if imported.iter().any(|a| wants_flac(a)) {
        // An older preparer wrote the WAV bytes as they were.
        stamp_config["flac_encoding"] = json!(FLAC_ENCODING_VERSION);
    }
    if imported.iter().any(|a| wants_mp3(a)) {
        stamp_config["mp3_encoding"] = json!(MP3_ENCODING_VERSION);
    }
    let config_digest = sha256(&serde_json::to_vec(&stamp_config).unwrap_or_default());
    if let Some(report) = stamped_report(&stamp_path, &roots, &config_digest) { return Ok(report); }
    let _ = std::fs::remove_file(&stamp_path);
    // Each file is stamped before it is read, so a change while reading shows next time.
    let mut files: BTreeMap<PathBuf, Option<FileStamp>> = BTreeMap::new();
    for path in [root.join(LOCAL_ROOTS_FILE)].into_iter().chain(paths.asset_manifest.clone()) {
        let stamp = file_stamp(&path);
        files.insert(path, stamp);
    }
    let mut importers = BTreeMap::new();
    for (name, spec) in &import_config.importers {
        let module = contained(&root, &spec.module)?;
        files.insert(module.clone(), file_stamp(&module));
        let source = std::fs::read_to_string(module)
            .map_err(|e| error("IMPORTER_MODULE_MISSING", format!("{}: {e}", spec.module)))?;
        let definition = crate::describe_import_nodes(&spec.module, &source).map_err(|e| error("IMPORTER_INVALID", e))?
            .into_iter().find(|n| n.name == spec.node)
            .ok_or_else(|| error("IMPORTER_NODE_MISSING", format!("{} has no node '{}'", spec.module, spec.node)))?;
        importers.insert(name.clone(), Importer { module: spec.module.clone(), module_sha256: sha256(source.as_bytes()), source, node: spec.node.clone(), definition });
    }
    let by_id: BTreeMap<&str, &AssetSpec> = manifest.assets.iter().map(|a| (a.id.as_str(), a)).collect();
    // Wiring: every importer input connected with a matching type.
    let mut dependencies: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for asset in &imported {
        let import = asset.import.as_ref().expect("filtered");
        let deps = dependencies.entry(asset.id.as_str()).or_default();
        if let Some(from) = &import.from {
            if import.importer.is_some() || import.product.is_some() || !import.inputs.is_empty() || !import.params.is_null() {
                return Err(error("IMPORT_DECLARATION_INVALID", format!("asset '{}' copies `from` one file, so it takes no importer, inputs, params or product", asset.id)));
            }
            match parse_input(from)? {
                Input::Root { root: name, .. } if !import_config.roots.contains_key(name) =>
                    return Err(error("IMPORT_ROOT_UNDECLARED", format!("'{}' reads root '{name}'", asset.id))),
                Input::Root { .. } => continue,
                Input::Asset(_) => return Err(error("IMPORT_INPUT_INVALID", format!("asset '{}' `from` must name a file under an import root: <root>:<path>", asset.id))),
            }
        }
        let (Some(importer_name), Some(product_name)) = (&import.importer, &import.product) else {
            return Err(error("IMPORT_DECLARATION_INVALID", format!("asset '{}' import needs `from` (copy one file) or `importer` with `product`", asset.id)));
        };
        let importer = importers.get(importer_name)
            .ok_or_else(|| error("IMPORTER_UNKNOWN", format!("asset '{}' uses unregistered importer '{importer_name}'", asset.id)))?;
        let product = importer.definition.outputs.get(product_name)
            .ok_or_else(|| error("IMPORT_PRODUCT_UNKNOWN", format!("'{importer_name}' produces no '{product_name}'")))?;
        if *product == ImportPortType::Image && asset.kind != "texture2d" {
            return Err(error("IMPORT_PRODUCT_KIND", format!("asset '{}' holds an image product, so its kind must be texture2d", asset.id)));
        }
        if *product == ImportPortType::Image && wants_webp(asset)
            && (!Path::new(&asset.source).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("webp"))
                || asset.encoding.as_ref().is_some_and(|e| e.format != "webp" || e.mime != "image/webp" || e.decoder != "image")) {
            return Err(error("IMPORT_IMAGE_ENCODING", format!(
                "asset '{}' needs a .webp source with format=webp, mime=image/webp and decoder=image", asset.id
            )));
        }
        if wants_flac(asset) && (*product != ImportPortType::Bytes
            || !Path::new(&asset.source).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("flac"))
            || asset.encoding.as_ref().is_some_and(|e| e.format != "flac" || e.mime != "audio/flac" || e.decoder != "audio")) {
            return Err(error("IMPORT_AUDIO_ENCODING", format!(
                "asset '{}' needs a bytes product (PCM WAV) and a .flac source with format=flac, mime=audio/flac and decoder=audio", asset.id
            )));
        }
        if wants_mp3(asset) && (*product != ImportPortType::Bytes
            || !Path::new(&asset.source).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("mp3"))
            || asset.encoding.as_ref().is_some_and(|e| e.format != "mp3" || e.mime != "audio/mpeg" || e.decoder != "audio")) {
            return Err(error("IMPORT_AUDIO_ENCODING", format!(
                "asset '{}' needs a bytes product (PCM WAV) and a .mp3 source with format=mp3, mime=audio/mpeg and decoder=audio", asset.id
            )));
        }
        for (port, kind) in &importer.definition.inputs {
            let text = import.inputs.get(port).ok_or_else(|| error("IMPORT_INPUT_MISSING", format!("asset '{}' needs input '{port}'", asset.id)))?;
            let given = match parse_input(text)? {
                Input::Root { root: name, .. } => {
                    if !import_config.roots.contains_key(name) { return Err(error("IMPORT_ROOT_UNDECLARED", format!("'{}' reads root '{name}'", asset.id))); }
                    ImportPortType::Bytes
                }
                Input::Asset(id) => {
                    let target = by_id.get(id).ok_or_else(|| error("IMPORT_INPUT_INVALID", format!("'{}' reads unknown asset '{id}'", asset.id)))?;
                    if let Some(other) = &target.import {
                        deps.insert(target.id.as_str());
                        other.importer.as_ref().and_then(|name| importers.get(name))
                            .zip(other.product.as_ref()).and_then(|(i, product)| i.definition.outputs.get(product))
                            .copied().unwrap_or(ImportPortType::Bytes)
                    } else if *kind == ImportPortType::Image && target.kind == "texture2d"
                        && Path::new(&target.source).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
                        && target.encoding.as_ref().is_none_or(|e| e.format.eq_ignore_ascii_case("png")) {
                        ImportPortType::Image
                    } else { ImportPortType::Bytes }
                }
            };
            if given != *kind { return Err(error("IMPORT_TYPE_MISMATCH", format!("'{}' input '{port}' needs {kind:?}, gets {given:?}", asset.id))); }
        }
        if let Some(extra) = import.inputs.keys().find(|port| !importer.definition.inputs.contains_key(*port)) {
            return Err(error("IMPORT_INPUT_INVALID", format!("'{}' importer '{importer_name}' has no input '{extra}'", asset.id)));
        }
    }
    let mut order = Vec::new();
    let mut done = BTreeSet::new();
    while order.len() < dependencies.len() {
        let ready: Vec<&str> = dependencies.iter().filter(|(id, deps)| !done.contains(*id) && deps.iter().all(|d| done.contains(d))).map(|(id, _)| *id).collect();
        if ready.is_empty() { return Err(error("IMPORT_CYCLE", "imported assets read each other's products in a cycle")); }
        for id in ready { done.insert(id); order.push(id); }
    }
    let mut reads: BTreeMap<String, (Vec<u8>, String, PathBuf, Option<FileStamp>)> = BTreeMap::new();
    let mut runs: BTreeMap<String, BTreeMap<String, ImportValue>> = BTreeMap::new();
    let mut products: BTreeMap<&str, Option<ImportValue>> = BTreeMap::new();
    let mut provenance = BTreeMap::new();
    let path = root.join(PROVENANCE_FILE);
    let previous = std::cell::LazyCell::new(|| {
        std::fs::read(&path).ok()
            .and_then(|bytes| serde_json::from_slice::<PreviousProvenance>(&bytes).ok())
            .filter(|report| report.version == 1)
            .map(|report| report.assets).unwrap_or_default()
    });
    // A root file, read once however many imports use it; None when its root
    // is not on this machine.
    let mut read_root = |name: &str, path: &str| -> Result<Option<(Vec<u8>, Value)>, Box<Diagnostic>> {
        let Some(dir) = roots[name].as_ref() else { return Ok(None) };
        let key = format!("{name}:{path}");
        if !reads.contains_key(&key) {
            let file = contained(dir, path)?;
            let stamp = file_stamp(&file);
            let bytes = std::fs::read(&file).map_err(|e| error("IMPORT_SOURCE_READ", format!("{key}: {e}")))?;
            let digest = sha256(&bytes);reads.insert(key.clone(), (bytes, digest, file, stamp));
        }
        let (bytes, digest, _, _) = &reads[&key];
        Ok(Some((bytes.clone(), json!({"root": name, "path": path, "sha256": digest, "bytes": bytes.len()}))))
    };
    let write_file = |artifact: &Path, bytes: &[u8], report: &mut ImportReport| -> Result<(), Box<Diagnostic>> {
        if std::fs::read(artifact).ok().as_deref() == Some(bytes) { report.unchanged += 1; return Ok(()) }
        if let Some(parent) = artifact.parent() { std::fs::create_dir_all(parent).map_err(|e| error("IMPORT_WRITE_FAILED", e.to_string()))?; }
        // Written beside it and renamed over it: a copy of the project hard-linked
        // to the old product keeps its bytes, and a failure leaves the old one whole.
        let mut temporary = artifact.as_os_str().to_owned();
        temporary.push(".importing");
        let temporary = PathBuf::from(temporary);
        std::fs::write(&temporary, bytes)
            .and_then(|()| std::fs::rename(&temporary, artifact))
            .map_err(|e| error("IMPORT_WRITE_FAILED", format!("{}: {e}", artifact.display())))?;
        report.written += 1;
        Ok(())
    };
    for id in order {
        let asset = by_id[id];
        let import = asset.import.as_ref().expect("filtered");
        let artifact = contained(&root, &asset.source)?;
        if let Some(from) = &import.from {
            let Input::Root { root: name, path } = parse_input(from)? else { unreachable!("checked while wiring") };
            let Some((bytes, record)) = read_root(name, path)? else {
                if !artifact.is_file() {
                    return Err(error("IMPORT_ROOT_UNAVAILABLE", format!("asset '{id}' needs {name}; name the directory in {LOCAL_ROOTS_FILE} or UNONE_IMPORT_ROOT_<NAME>")));
                }
                report.unverified.push(id.to_string());products.insert(id, None);
                files.insert(artifact.clone(), file_stamp(&artifact));continue;
            };
            write_file(&artifact, &bytes, &mut report)?;
            files.insert(artifact.clone(), file_stamp(&artifact));
            provenance.insert(id.to_string(), json!({"source": asset.source, "sha256": sha256(&bytes), "from": record}));
            products.insert(id, Some(ImportValue::Bytes(bytes)));
            continue;
        }
        let importer = &importers[import.importer.as_ref().expect("checked while wiring")];
        let product = import.product.as_ref().expect("checked while wiring");
        let (mut inputs, mut records, mut missing) = (BTreeMap::new(), BTreeMap::new(), None);
        for (port, text) in &import.inputs {
            match parse_input(text)? {
                Input::Root { root: name, path } => {
                    let Some((bytes, record)) = read_root(name, path)? else { missing = Some(name.to_string()); continue };
                    records.insert(port.clone(), record);
                    inputs.insert(port.clone(), ImportValue::Bytes(bytes));
                }
                Input::Asset(other) => {
                    let value = match products.get(other) {
                        Some(Some(value)) => value.clone(),
                        Some(None) => { missing = Some(format!("asset:{other}")); continue }
                        None => {
                            let file = contained(&root, &by_id[other].source)?;
                            files.insert(file.clone(), file_stamp(&file));
                            if importer.definition.inputs[port] == ImportPortType::Image {
                                read_png_input(other, &file)?
                            } else {
                                ImportValue::Bytes(std::fs::read(&file).map_err(|e| error("IMPORT_SOURCE_READ", format!("asset:{other}: {e}")))?)
                            }
                        }
                    };
                    records.insert(port.clone(), json!({"asset": other, "sha256": value_hash(&value)}));
                    inputs.insert(port.clone(), value);
                }
            }
        }
        if let Some(missing) = missing {
            // Without its sources the file cannot be checked, only kept.
            if !artifact.is_file() {
                return Err(error("IMPORT_ROOT_UNAVAILABLE", format!("asset '{id}' needs {missing}; name the directory in {LOCAL_ROOTS_FILE} or UNONE_IMPORT_ROOT_<NAME>")));
            }
            report.unverified.push(id.to_string());products.insert(id, None);
            files.insert(artifact.clone(), file_stamp(&artifact));continue;
        }
        let key = sha256(json!({"module_sha256": importer.module_sha256, "node": importer.node, "params": import.params,
            "inputs": inputs.iter().map(|(p, v)| (p.clone(), value_hash(v))).collect::<BTreeMap<_, _>>()}).to_string().as_bytes());
        if !runs.contains_key(&key) {
            let cache = root.join(CACHE_DIR).join(&key);
            let outputs = match cache_load(&cache) {
                Some(outputs) => { report.cached += 1; outputs }
                None => {
                    let outputs = crate::run_import_node(&importer.module, &importer.source, &importer.node, &inputs, &import.params)
                        .map_err(|e| error("IMPORT_NODE_FAILED", e))?;
                    cache_store(&cache, &outputs).map_err(|e| error("IMPORT_CACHE_FAILED", e.to_string()))?;
                    report.ran += 1;
                    outputs
                }
            };
            runs.insert(key.clone(), outputs);
        }
        let value = runs[&key][product].clone();
        let encoding = match value {
            ImportValue::Image { .. } if wants_webp(asset) => Some(ImageEncoding::Webp(WEBP_ENCODING_VERSION)),
            ImportValue::Image { .. } => Some(ImageEncoding::Png(PNG_ENCODING_VERSION)),
            ImportValue::Bytes(_) if wants_flac(asset) => Some(ImageEncoding::Flac(FLAC_ENCODING_VERSION)),
            ImportValue::Bytes(_) if wants_mp3(asset) => Some(ImageEncoding::Mp3(MP3_ENCODING_VERSION)),
            _ => None,
        };
        let image_key = encoding.map(|encoding| {
            let identity = json!([env!("CARGO_PKG_VERSION"), encoding, &asset.source, &key, product, &records, value_hash(&value)]);
            sha256(identity.to_string().as_bytes())
        });
        let verified = image_key.as_deref().and_then(|k| verified_image_digest(previous.get(id), k, &artifact));
        match (encoding, verified.is_some()) {
            (Some(ImageEncoding::Png(_)), true) => report.png_reused += 1,
            (Some(ImageEncoding::Png(_)), false) => report.png_encoded += 1,
            (Some(ImageEncoding::Webp(_)), true) => report.webp_reused += 1,
            (Some(ImageEncoding::Webp(_)), false) => report.webp_encoded += 1,
            (Some(ImageEncoding::Flac(_)), true) => report.flac_reused += 1,
            (Some(ImageEncoding::Flac(_)), false) => report.flac_encoded += 1,
            (Some(ImageEncoding::Mp3(_)), true) => report.mp3_reused += 1,
            (Some(ImageEncoding::Mp3(_)), false) => report.mp3_encoded += 1,
            (None, _) => {}
        }
        let (digest, stamp) = if let Some((digest, stamp)) = verified {
            report.unchanged += 1;
            (digest, Some(stamp))
        } else {
            let bytes = encode(&value, asset)?;
            write_file(&artifact, &bytes, &mut report)?;
            (sha256(&bytes), file_stamp(&artifact))
        };
        files.insert(artifact, stamp);
        let mut record = json!({"source": asset.source, "sha256": digest, "importer": import.importer,
            "module": importer.module, "module_sha256": importer.module_sha256, "node": importer.node, "product": product,
            "params": import.params, "inputs": records, "run": key});
        if let Some(image_key) = image_key { record["encoded_image_key"] = Value::String(image_key); }
        provenance.insert(id.to_string(), record);
        products.insert(id, Some(value));
    }
    let text = serde_json::to_string_pretty(&json!({"version": 1, "engine": env!("CARGO_PKG_VERSION"), "assets": provenance}))
        .map_err(|e| error("IMPORT_WRITE_FAILED", e.to_string()))? + "\n";
    if std::fs::read_to_string(&path).ok().as_deref() != Some(text.as_str()) {
        if let Some(parent) = path.parent() { let _ = std::fs::create_dir_all(parent); }
        std::fs::write(&path, text).map_err(|e| error("IMPORT_WRITE_FAILED", e.to_string()))?;
    }
    files.insert(path.clone(), file_stamp(&path));
    for (_, _, file, stamp) in reads.into_values() { files.insert(file, stamp); }
    let written_ns = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .ok().and_then(|now| u64::try_from(now.as_nanos()).ok()).unwrap_or(0);
    let stamp = ImportStamp { engine: env!("CARGO_PKG_VERSION").to_string(), png_encoding: PNG_ENCODING_VERSION, written_ns, config: config_digest, roots, files,
        imports: report.imports, unverified: report.unverified.clone() };
    if let Ok(text) = serde_json::to_vec(&stamp) { let _ = std::fs::write(&stamp_path, text); }
    Ok(report)
}
