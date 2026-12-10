//! Producing each imported asset's file: reading its inputs, running or reusing the importer, encoding and writing.
use super::cache::{cache_load, cache_store};
use super::encode::{encode, product_encoding};
use super::provenance::{PreviousOutput, read_previous_provenance, verified_image_digest, write_provenance_file};
use super::stamp::{FileStamp, ImportStamp, file_stamp};
use super::{CACHE_DIR, ImportReport, Importer, Input, LOCAL_ROOTS_FILE, PROVENANCE_FILE, contained, error, parse_input, sha256};
use crate::{AssetSpec, Diagnostic, ImportPortType, ImportValue};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The run phase: produces each imported asset's file in dependency order and
/// collects what the provenance file and the stamp record.
pub(super) struct ImportRun<'a> {
    root: &'a Path,
    roots: BTreeMap<String, Option<PathBuf>>,
    importers: &'a BTreeMap<String, Importer>,
    by_id: &'a BTreeMap<&'a str, &'a AssetSpec>,
    provenance_path: PathBuf,
    /// The last provenance file, read only when a product's file might be reused.
    previous: std::cell::OnceCell<BTreeMap<String, PreviousOutput>>,
    /// Root files by `<root>:<path>`: bytes, digest, file and its stamp from before the read.
    reads: BTreeMap<String, (Vec<u8>, String, PathBuf, Option<FileStamp>)>,
    /// Importer outputs by run key, shared by imports with the same run.
    runs: BTreeMap<String, BTreeMap<String, ImportValue>>,
    /// Each produced asset's value for the imports that read it; None when kept unverified.
    products: BTreeMap<&'a str, Option<ImportValue>>,
    provenance: BTreeMap<String, Value>,
    files: BTreeMap<PathBuf, Option<FileStamp>>,
    report: ImportReport,
}

/// One importer import's inputs as read: the values the node runs on, the
/// provenance record of each, and the last source not on this machine.
#[derive(Default)]
struct Inputs {
    values: BTreeMap<String, ImportValue>,
    records: BTreeMap<String, Value>,
    missing: Option<String>,
}

impl<'a> ImportRun<'a> {
    pub(super) fn new(
        root: &'a Path,
        roots: BTreeMap<String, Option<PathBuf>>,
        importers: &'a BTreeMap<String, Importer>,
        by_id: &'a BTreeMap<&'a str, &'a AssetSpec>,
        files: BTreeMap<PathBuf, Option<FileStamp>>,
        report: ImportReport,
    ) -> Self {
        ImportRun {
            root,
            roots,
            importers,
            by_id,
            provenance_path: root.join(PROVENANCE_FILE),
            previous: std::cell::OnceCell::new(),
            reads: BTreeMap::new(),
            runs: BTreeMap::new(),
            products: BTreeMap::new(),
            provenance: BTreeMap::new(),
            files,
            report,
        }
    }

    /// Produces one imported asset's file; the assets it reads were produced before it.
    pub(super) fn import_asset(&mut self, id: &'a str) -> Result<(), Box<Diagnostic>> {
        let asset = self.by_id[id];
        let import = asset.import.as_ref().expect("filtered");
        let artifact = contained(self.root, &asset.source)?;
        match &import.from {
            Some(from) => self.copy_from_root(id, asset, from, artifact),
            None => self.run_importer(id, asset, import, artifact),
        }
    }

    /// A `from` import: the root file's bytes become the asset's file as they are.
    fn copy_from_root(&mut self, id: &'a str, asset: &AssetSpec, from: &str, artifact: PathBuf) -> Result<(), Box<Diagnostic>> {
        let Input::Root { root: name, path } = parse_input(from)? else { unreachable!("checked while wiring") };
        let Some((bytes, record)) = self.read_root(name, path)? else { return self.keep_unverified(id, artifact, name) };
        write_file(&artifact, &bytes, &mut self.report)?;
        self.files.insert(artifact.clone(), file_stamp(&artifact));
        self.provenance.insert(id.to_string(), json!({"source": asset.source, "sha256": sha256(&bytes), "from": record}));
        self.products.insert(id, Some(ImportValue::Bytes(bytes)));
        Ok(())
    }

    /// Without its sources the file cannot be checked, only kept; with no file
    /// to keep, the import fails.
    fn keep_unverified(&mut self, id: &'a str, artifact: PathBuf, missing: &str) -> Result<(), Box<Diagnostic>> {
        if !artifact.is_file() {
            return Err(error(
                "IMPORT_ROOT_UNAVAILABLE",
                format!("asset '{id}' needs {missing}; name the directory in {LOCAL_ROOTS_FILE} or UNONE_IMPORT_ROOT_<NAME>"),
            ));
        }
        self.report.unverified.push(id.to_string());
        self.products.insert(id, None);
        self.files.insert(artifact.clone(), file_stamp(&artifact));
        Ok(())
    }

    /// An importer import: its node runs (or an earlier run answers) and the
    /// product is encoded into the asset's file unless that file already holds it.
    fn run_importer(
        &mut self,
        id: &'a str,
        asset: &AssetSpec,
        import: &crate::AssetImport,
        artifact: PathBuf,
    ) -> Result<(), Box<Diagnostic>> {
        let importers = self.importers;
        let importer = &importers[import.importer.as_ref().expect("checked while wiring")];
        let product = import.product.as_ref().expect("checked while wiring");
        let inputs = self.read_inputs(importer, import)?;
        if let Some(missing) = inputs.missing {
            return self.keep_unverified(id, artifact, &missing);
        }
        let key = sha256(
            json!({"module_sha256": importer.module_sha256, "node": importer.node, "params": import.params,
            "inputs": inputs.values.iter().map(|(p, v)| (p.clone(), value_hash(v))).collect::<BTreeMap<_, _>>()})
            .to_string()
            .as_bytes(),
        );
        let value = self.run_outputs(&key, importer, &inputs.values, &import.params)?[product].clone();
        let encoding = product_encoding(&value, asset);
        let image_key = encoding.map(|encoding| {
            let identity = json!([env!("CARGO_PKG_VERSION"), encoding, &asset.source, &key, product, &inputs.records, value_hash(&value)]);
            sha256(identity.to_string().as_bytes())
        });
        let verified = image_key.as_deref().and_then(|k| verified_image_digest(self.previous_output(id), k, &artifact));
        self.report.count_encoding(encoding, verified.is_some());
        let (digest, stamp) = if let Some((digest, stamp)) = verified {
            self.report.unchanged += 1;
            (digest, Some(stamp))
        } else {
            let bytes = encode(&value, asset)?;
            write_file(&artifact, &bytes, &mut self.report)?;
            (sha256(&bytes), file_stamp(&artifact))
        };
        self.files.insert(artifact, stamp);
        let mut record = json!({"source": asset.source, "sha256": digest, "importer": import.importer,
            "module": importer.module, "module_sha256": importer.module_sha256, "node": importer.node, "product": product,
            "params": import.params, "inputs": inputs.records, "run": key});
        if let Some(image_key) = image_key {
            record["encoded_image_key"] = Value::String(image_key);
        }
        self.provenance.insert(id.to_string(), record);
        self.products.insert(id, Some(value));
        Ok(())
    }

    /// Reads every input of an importer import, going on past a missing source.
    fn read_inputs(&mut self, importer: &Importer, import: &crate::AssetImport) -> Result<Inputs, Box<Diagnostic>> {
        let mut inputs = Inputs::default();
        for (port, text) in &import.inputs {
            match parse_input(text)? {
                Input::Root { root: name, path } => {
                    let Some((bytes, record)) = self.read_root(name, path)? else {
                        inputs.missing = Some(name.to_string());
                        continue;
                    };
                    inputs.records.insert(port.clone(), record);
                    inputs.values.insert(port.clone(), ImportValue::Bytes(bytes));
                }
                Input::Asset(other) => {
                    let value = match self.products.get(other) {
                        Some(Some(value)) => value.clone(),
                        Some(None) => {
                            inputs.missing = Some(format!("asset:{other}"));
                            continue;
                        }
                        None => self.read_asset_file(other, importer.definition.inputs[port])?,
                    };
                    inputs.records.insert(port.clone(), json!({"asset": other, "sha256": value_hash(&value)}));
                    inputs.values.insert(port.clone(), value);
                }
            }
        }
        Ok(inputs)
    }

    /// A root file, read once however many imports use it; None when its root
    /// is not on this machine.
    fn read_root(&mut self, name: &str, path: &str) -> Result<Option<(Vec<u8>, Value)>, Box<Diagnostic>> {
        let Some(dir) = self.roots[name].as_ref() else { return Ok(None) };
        let key = format!("{name}:{path}");
        if !self.reads.contains_key(&key) {
            let file = contained(dir, path)?;
            let stamp = file_stamp(&file);
            let bytes = std::fs::read(&file).map_err(|e| error("IMPORT_SOURCE_READ", format!("{key}: {e}")))?;
            let digest = sha256(&bytes);
            self.reads.insert(key.clone(), (bytes, digest, file, stamp));
        }
        let (bytes, digest, _, _) = &self.reads[&key];
        Ok(Some((bytes.clone(), json!({"root": name, "path": path, "sha256": digest, "bytes": bytes.len()}))))
    }

    /// An asset input no import produces: the asset's own file, decoded when the port takes an image.
    fn read_asset_file(&mut self, id: &str, kind: ImportPortType) -> Result<ImportValue, Box<Diagnostic>> {
        let file = contained(self.root, &self.by_id[id].source)?;
        self.files.insert(file.clone(), file_stamp(&file));
        if kind == ImportPortType::Image {
            read_png_input(id, &file)
        } else {
            Ok(ImportValue::Bytes(std::fs::read(&file).map_err(|e| error("IMPORT_SOURCE_READ", format!("asset:{id}: {e}")))?))
        }
    }

    /// The outputs of the run with this key: this prepare's, else the cache's, else the importer node's.
    fn run_outputs(
        &mut self,
        key: &str,
        importer: &Importer,
        inputs: &BTreeMap<String, ImportValue>,
        params: &Value,
    ) -> Result<&BTreeMap<String, ImportValue>, Box<Diagnostic>> {
        if !self.runs.contains_key(key) {
            let cache = self.root.join(CACHE_DIR).join(key);
            let outputs = match cache_load(&cache) {
                Some(outputs) => {
                    self.report.cached += 1;
                    outputs
                }
                None => {
                    let outputs = crate::run_import_node(&importer.module, &importer.source, &importer.node, inputs, params)
                        .map_err(|e| error("IMPORT_NODE_FAILED", e))?;
                    cache_store(&cache, &outputs).map_err(|e| error("IMPORT_CACHE_FAILED", e.to_string()))?;
                    self.report.ran += 1;
                    outputs
                }
            };
            self.runs.insert(key.to_string(), outputs);
        }
        Ok(&self.runs[key])
    }

    /// What the last prepare recorded for an asset; the provenance file is read the first time.
    fn previous_output(&self, id: &str) -> Option<&PreviousOutput> {
        self.previous.get_or_init(|| read_previous_provenance(&self.provenance_path)).get(id)
    }

    /// Writes the provenance file (when its text changed) and stamps it.
    pub(super) fn write_provenance(&mut self) -> Result<(), Box<Diagnostic>> {
        write_provenance_file(&self.provenance_path, &self.provenance)?;
        self.files.insert(self.provenance_path.clone(), file_stamp(&self.provenance_path));
        Ok(())
    }

    /// Stamps every file this prepare read or wrote, so an unchanged project skips the next one.
    pub(super) fn write_stamp(mut self, stamp_path: &Path, config: String) -> ImportReport {
        for (_, _, file, stamp) in self.reads.into_values() {
            self.files.insert(file, stamp);
        }
        ImportStamp::new(config, self.roots, self.files, &self.report).write(stamp_path);
        self.report
    }
}

/// Writes a product's file unless it already holds these bytes.
fn write_file(artifact: &Path, bytes: &[u8], report: &mut ImportReport) -> Result<(), Box<Diagnostic>> {
    if std::fs::read(artifact).ok().as_deref() == Some(bytes) {
        report.unchanged += 1;
        return Ok(());
    }
    if let Some(parent) = artifact.parent() {
        std::fs::create_dir_all(parent).map_err(|e| error("IMPORT_WRITE_FAILED", e.to_string()))?;
    }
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
}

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

fn value_hash(value: &ImportValue) -> String {
    let mut hasher = Sha256::new();
    match value {
        ImportValue::Bytes(bytes) => {
            hasher.update(b"bytes\0");
            hasher.update(bytes);
        }
        ImportValue::Image { width, height, rgba } => {
            hasher.update(b"image\0");
            hasher.update(width.to_le_bytes());
            hasher.update(height.to_le_bytes());
            hasher.update(rgba);
        }
        ImportValue::Json(value) => {
            hasher.update(b"json\0");
            hasher.update(value.to_string().as_bytes());
        }
    }
    format!("{:x}", hasher.finalize())
}
