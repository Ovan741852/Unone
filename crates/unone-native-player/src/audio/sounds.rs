//! The encoded sounds of a package, each read the first time it is played and kept for the next.
use std::{collections::BTreeMap, io::Cursor, sync::Arc};

use rodio::Decoder;
use serde_json::Value;

use crate::{Package, R, beside::Beside};

type Bytes = Arc<[u8]>;

pub(super) struct Sounds {
    package: Arc<Package>,
    /// Path by asset id.
    declared: BTreeMap<String, String>,
    read: BTreeMap<String, Bytes>,
    beside: Option<Beside<R<Bytes>>>,
}

impl Sounds {
    pub(super) fn none(package: Arc<Package>) -> Self {
        Self { package, declared: BTreeMap::new(), read: BTreeMap::new(), beside: None }
    }

    pub(super) fn declared(package: Arc<Package>) -> R<Self> {
        let bytes = package.get("content/assets.json").map_err(|_| "NATIVE_AUDIO_ASSET_MANIFEST_MISSING".to_string())?;
        let manifest: Value = serde_json::from_slice(&bytes).map_err(|error| format!("NATIVE_AUDIO_ASSET_MANIFEST_INVALID: {error}"))?;
        let mut declared = BTreeMap::new();
        for asset in manifest["assets"].as_array().into_iter().flatten().filter(|asset| asset["kind"] == "audio") {
            let id = asset["id"].as_str().ok_or("NATIVE_AUDIO_ASSET_ID_MISSING")?;
            let source = asset["source"].as_str().ok_or("NATIVE_AUDIO_ASSET_SOURCE_MISSING")?;
            let path = format!("content/{source}");
            if package.on_demand.is_none() {
                package.get(&path)?;
            }
            declared.insert(id.to_owned(), path);
        }
        drop(bytes);
        Ok(Self { declared, ..Self::none(package) })
    }

    pub(super) fn count(&self) -> usize {
        self.declared.len()
    }

    fn path(&self, asset: &str) -> R<&str> {
        self.declared.get(asset).map(String::as_str).ok_or_else(|| format!("NATIVE_AUDIO_ASSET_MISSING: {asset}"))
    }

    /// For a sound of this moment.
    pub(super) fn now(&mut self, asset: &str) -> R<Decoder<Cursor<Bytes>>> {
        let bytes = match self.read.get(asset) {
            Some(bytes) => Arc::clone(bytes),
            None => {
                let bytes: Bytes = self.package.get(self.path(asset)?)?.into();
                self.keep(asset, bytes)
            }
        };
        decoder(asset, bytes)
    }

    /// For a source the game holds on to: a voice is of this moment too, and only what goes on may begin late.
    pub(super) fn held(&mut self, asset: &str, once: bool) -> R<Option<Decoder<Cursor<Bytes>>>> {
        if once { self.now(asset).map(Some) } else { self.soon(asset) }
    }

    /// For music, which is long and can begin a moment later: None while it is read beside the frames.
    fn soon(&mut self, asset: &str) -> R<Option<Decoder<Cursor<Bytes>>>> {
        let path = self.path(asset)?.to_owned();
        let beside = self.beside.get_or_insert_with(|| Beside::new("unone-sounds"));
        if self.read.contains_key(asset) || !beside.available() {
            return self.now(asset).map(Some);
        }
        let read = beside.take(asset, || {
            let file = self.package.file(&path)?;
            Ok(Box::new(move || file.read().map(Bytes::from)))
        })?;
        let Some(read) = read else { return Ok(None) };
        let bytes = self.keep(asset, read?);
        decoder(asset, bytes).map(Some)
    }

    fn keep(&mut self, asset: &str, bytes: Bytes) -> Bytes {
        self.read.insert(asset.to_owned(), Arc::clone(&bytes));
        bytes
    }
}

fn decoder(asset: &str, bytes: Bytes) -> R<Decoder<Cursor<Bytes>>> {
    Decoder::try_from(Cursor::new(bytes)).map_err(|error| format!("NATIVE_AUDIO_DECODE_FAILED: {asset}: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sound_decodes_without_an_output_device() {
        // A decoder test must not depend on the CI machine having speakers.
        let wav = b"RIFF\x24\x00\x00\x00WAVEfmt \x10\x00\x00\x00\x01\x00\x01\x00\x44\xac\x00\x00\x88\x58\x01\x00\x02\x00\x10\x00data\x00\x00\x00\x00".to_vec();
        let assets = br#"{"assets":[{"id":"audio://tone","kind":"audio","source":"tone.wav"}]}"#.to_vec();
        let package = Package { on_demand: None, code: Default::default(), digest: String::new(), files: BTreeMap::from([
            ("content/assets.json".into(), assets), ("content/tone.wav".into(), wav)]) };
        let mut sounds = Sounds::declared(Arc::new(package)).unwrap();
        assert_eq!(sounds.count(), 1);
        assert!(sounds.held("audio://tone", true).unwrap().is_some(), "a voice is heard when it is asked for");
        sounds.read.clear();
        while sounds.held("audio://tone", false).unwrap().is_none() {
            std::thread::yield_now();
        }
        assert!(sounds.now("audio://tone").is_ok());
        assert!(sounds.now("audio://missing").err().unwrap().contains("NATIVE_AUDIO_ASSET_MISSING"));
        assert!(sounds.soon("audio://missing").err().unwrap().contains("NATIVE_AUDIO_ASSET_MISSING"));
    }
}
