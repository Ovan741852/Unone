//! Every import declaration checked before anything runs, and the order the imports run in.
use super::encode::{wants_flac, wants_mp3, wants_webp};
use super::{Importer, Input, error, parse_input};
use crate::{AssetSpec, Diagnostic, ImportPortType};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Wiring: every import declaration checked against the registered importers
/// and the other assets, every importer input connected with a matching type.
pub(super) struct Wiring<'a> {
    pub(super) config: &'a crate::ImportConfig,
    pub(super) importers: &'a BTreeMap<String, Importer>,
    pub(super) by_id: &'a BTreeMap<&'a str, &'a AssetSpec>,
}

impl<'a> Wiring<'a> {
    /// For each imported asset, the imported assets whose products it reads.
    pub(super) fn dependencies(&self, imported: &[&'a AssetSpec]) -> Result<BTreeMap<&'a str, BTreeSet<&'a str>>, Box<Diagnostic>> {
        let mut dependencies: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for &asset in imported {
            let deps = dependencies.entry(asset.id.as_str()).or_default();
            self.wire(asset, deps)?;
        }
        Ok(dependencies)
    }

    /// Checks one import declaration; the imported assets it reads go into `deps`.
    fn wire(&self, asset: &AssetSpec, deps: &mut BTreeSet<&'a str>) -> Result<(), Box<Diagnostic>> {
        let import = asset.import.as_ref().expect("filtered");
        if let Some(from) = &import.from {
            return self.check_copy(asset, import, from);
        }
        let (Some(importer_name), Some(product_name)) = (&import.importer, &import.product) else {
            return Err(error(
                "IMPORT_DECLARATION_INVALID",
                format!("asset '{}' import needs `from` (copy one file) or `importer` with `product`", asset.id),
            ));
        };
        let importer = self
            .importers
            .get(importer_name)
            .ok_or_else(|| error("IMPORTER_UNKNOWN", format!("asset '{}' uses unregistered importer '{importer_name}'", asset.id)))?;
        let product = importer
            .definition
            .outputs
            .get(product_name)
            .ok_or_else(|| error("IMPORT_PRODUCT_UNKNOWN", format!("'{importer_name}' produces no '{product_name}'")))?;
        check_product_encoding(asset, *product)?;
        for (port, kind) in &importer.definition.inputs {
            let text = import
                .inputs
                .get(port)
                .ok_or_else(|| error("IMPORT_INPUT_MISSING", format!("asset '{}' needs input '{port}'", asset.id)))?;
            let given = self.input_type(asset, text, *kind, deps)?;
            if given != *kind {
                return Err(error("IMPORT_TYPE_MISMATCH", format!("'{}' input '{port}' needs {kind:?}, gets {given:?}", asset.id)));
            }
        }
        if let Some(extra) = import.inputs.keys().find(|port| !importer.definition.inputs.contains_key(*port)) {
            return Err(error("IMPORT_INPUT_INVALID", format!("'{}' importer '{importer_name}' has no input '{extra}'", asset.id)));
        }
        Ok(())
    }

    /// A `from` import copies one file under a declared root and takes nothing else.
    fn check_copy(&self, asset: &AssetSpec, import: &crate::AssetImport, from: &str) -> Result<(), Box<Diagnostic>> {
        if import.importer.is_some() || import.product.is_some() || !import.inputs.is_empty() || !import.params.is_null() {
            return Err(error(
                "IMPORT_DECLARATION_INVALID",
                format!("asset '{}' copies `from` one file, so it takes no importer, inputs, params or product", asset.id),
            ));
        }
        match parse_input(from)? {
            Input::Root { root: name, .. } if !self.config.roots.contains_key(name) => {
                Err(error("IMPORT_ROOT_UNDECLARED", format!("'{}' reads root '{name}'", asset.id)))
            }
            Input::Root { .. } => Ok(()),
            Input::Asset(_) => Err(error(
                "IMPORT_INPUT_INVALID",
                format!("asset '{}' `from` must name a file under an import root: <root>:<path>", asset.id),
            )),
        }
    }

    /// The type an input declaration delivers; an imported asset it reads becomes a dependency.
    fn input_type(
        &self,
        asset: &AssetSpec,
        text: &str,
        kind: ImportPortType,
        deps: &mut BTreeSet<&'a str>,
    ) -> Result<ImportPortType, Box<Diagnostic>> {
        Ok(match parse_input(text)? {
            Input::Root { root: name, .. } => {
                if !self.config.roots.contains_key(name) {
                    return Err(error("IMPORT_ROOT_UNDECLARED", format!("'{}' reads root '{name}'", asset.id)));
                }
                ImportPortType::Bytes
            }
            Input::Asset(id) => {
                let target = *self
                    .by_id
                    .get(id)
                    .ok_or_else(|| error("IMPORT_INPUT_INVALID", format!("'{}' reads unknown asset '{id}'", asset.id)))?;
                if let Some(other) = &target.import {
                    deps.insert(target.id.as_str());
                    other
                        .importer
                        .as_ref()
                        .and_then(|name| self.importers.get(name))
                        .zip(other.product.as_ref())
                        .and_then(|(i, product)| i.definition.outputs.get(product))
                        .copied()
                        .unwrap_or(ImportPortType::Bytes)
                } else if kind == ImportPortType::Image
                    && target.kind == "texture2d"
                    && Path::new(&target.source).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
                    && target.encoding.as_ref().is_none_or(|e| e.format.eq_ignore_ascii_case("png"))
                {
                    ImportPortType::Image
                } else {
                    ImportPortType::Bytes
                }
            }
        })
    }
}

/// A product fits the asset's kind and the encoding its file declares.
fn check_product_encoding(asset: &AssetSpec, product: ImportPortType) -> Result<(), Box<Diagnostic>> {
    if product == ImportPortType::Image && asset.kind != "texture2d" {
        return Err(error("IMPORT_PRODUCT_KIND", format!("asset '{}' holds an image product, so its kind must be texture2d", asset.id)));
    }
    if product == ImportPortType::Image
        && wants_webp(asset)
        && (!Path::new(&asset.source).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("webp"))
            || asset.encoding.as_ref().is_some_and(|e| e.format != "webp" || e.mime != "image/webp" || e.decoder != "image"))
    {
        return Err(error(
            "IMPORT_IMAGE_ENCODING",
            format!("asset '{}' needs a .webp source with format=webp, mime=image/webp and decoder=image", asset.id),
        ));
    }
    if wants_flac(asset)
        && (product != ImportPortType::Bytes
            || !Path::new(&asset.source).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("flac"))
            || asset.encoding.as_ref().is_some_and(|e| e.format != "flac" || e.mime != "audio/flac" || e.decoder != "audio"))
    {
        return Err(error(
            "IMPORT_AUDIO_ENCODING",
            format!(
                "asset '{}' needs a bytes product (PCM WAV) and a .flac source with format=flac, mime=audio/flac and decoder=audio",
                asset.id
            ),
        ));
    }
    if wants_mp3(asset)
        && (product != ImportPortType::Bytes
            || !Path::new(&asset.source).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("mp3"))
            || asset.encoding.as_ref().is_some_and(|e| e.format != "mp3" || e.mime != "audio/mpeg" || e.decoder != "audio"))
    {
        return Err(error(
            "IMPORT_AUDIO_ENCODING",
            format!(
                "asset '{}' needs a bytes product (PCM WAV) and a .mp3 source with format=mp3, mime=audio/mpeg and decoder=audio",
                asset.id
            ),
        ));
    }
    Ok(())
}

/// Imported assets ordered so each comes after the assets whose products it reads.
pub(super) fn import_order<'a>(dependencies: &BTreeMap<&'a str, BTreeSet<&'a str>>) -> Result<Vec<&'a str>, Box<Diagnostic>> {
    let mut order = Vec::new();
    let mut done = BTreeSet::new();
    while order.len() < dependencies.len() {
        let ready: Vec<&str> = dependencies
            .iter()
            .filter(|(id, deps)| !done.contains(*id) && deps.iter().all(|d| done.contains(d)))
            .map(|(id, _)| *id)
            .collect();
        if ready.is_empty() {
            return Err(error("IMPORT_CYCLE", "imported assets read each other's products in a cycle"));
        }
        for id in ready {
            done.insert(id);
            order.push(id);
        }
    }
    Ok(order)
}
