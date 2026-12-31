//! The code that was made ready for a package, and how it is found: by the text it was compiled from and by the places
//! its bind groups give what it reads. A text of another engine or of a changed material is another text, and is compiled
//! here, as everything is without the file.
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicUsize, Ordering},
    },
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{Group, Text};
use crate::R;

/// The file beside a package's export.json. It is not the game's, and no manifest lists it: who publishes the game makes
/// it, for each engine that plays it.
pub(crate) const CODE_FILE: &str = "ready-code.bin";
/// Then the length of the index, the index and the code.
const MAGIC: &[u8; 8] = b"UNONEGC1";

/// What a text is translated by (unone_shader::msl). A change there that gives other code needs another number here.
const TRANSLATION: &str = "naga 30.0.1, options 1";

/// The kinds of places Metal counts, each on its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Buffer,
    Texture,
    Sampler,
}

impl Kind {
    pub(super) fn of(entry: &wgpu::BindGroupLayoutEntry) -> Option<Self> {
        match entry.ty {
            wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, .. } if entry.count.is_none() => Some(Self::Buffer),
            wgpu::BindingType::Texture { .. } if entry.count.is_none() => Some(Self::Texture),
            wgpu::BindingType::Sampler(_) if entry.count.is_none() => Some(Self::Sampler),
            // Code that reads a storage buffer needs its size, which wgpu hands only to what it translated.
            _ => None,
        }
    }
}

/// None with a bind group that code cannot be made ready for.
pub(super) fn key(language: &str, text: &str, groups: &[&Group]) -> Option<String> {
    let mut hash = Sha256::new();
    for part in [TRANSLATION, language, text] {
        hash.update((part.len() as u64).to_le_bytes());
        hash.update(part);
    }
    for (group, entry) in (0u8..).zip(groups).flat_map(|(group, layout)| layout.entries.iter().map(move |entry| (group, entry))) {
        hash.update([group, Kind::of(entry)? as u8, entry.visibility.bits() as u8]);
        hash.update(entry.binding.to_le_bytes());
    }
    Some(hash.finalize()[..16].iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Where the code of one text is, and what is in it.
#[derive(Serialize, Deserialize)]
struct Entry {
    at: usize,
    bytes: usize,
    sha256: String,
    functions: Vec<String>,
}

/// The code of one text and its functions.
type Code<'a> = (&'a [u8], &'a [String]);

/// Empty without the file, and for one that is not whole.
#[derive(Clone, Default)]
pub(crate) struct ReadyCode(Arc<Contents>);

#[derive(Default)]
struct Contents {
    entries: BTreeMap<String, Entry>,
    code: Vec<u8>,
    /// How many texts were found.
    found: AtomicUsize,
    /// The labels of those that were not, though there is a file.
    missing: Mutex<BTreeSet<String>>,
    #[cfg(any(target_os = "macos", test))]
    collected: Option<super::make::Collected>,
}

impl ReadyCode {
    pub(crate) fn read(file: Option<Vec<u8>>) -> Self {
        let Some(mut file) = file else { return Self::default() };
        let index = || {
            let length = u32::from_le_bytes(file.strip_prefix(MAGIC)?.get(..4)?.try_into().ok()?) as usize;
            let start = MAGIC.len() + 4 + length;
            Some((start, serde_json::from_slice(file.get(start - length..start)?).ok()?))
        };
        let Some((start, entries)) = index() else {
            eprintln!("READY_CODE_INVALID: {CODE_FILE} is not a file of this engine's; everything is compiled here");
            return Self::default();
        };
        Self(Arc::new(Contents { entries, code: file.split_off(start), ..Default::default() }))
    }

    /// The code of each part of `text`, or None unless all of it is there and whole.
    pub(super) fn find(&self, text: &Text<'_>, groups: &[&Group]) -> Option<[Code<'_>; 2]> {
        if self.0.entries.is_empty() {
            return None;
        }
        let parts: Vec<_> = text.parts().into_iter().map(|(language, text)| self.get(&key(language, text, groups)?)).collect::<Option<_>>()?;
        self.0.found.fetch_add(parts.len(), Ordering::Relaxed);
        Some([*parts.first()?, *parts.last()?])
    }

    fn get(&self, key: &str) -> Option<Code<'_>> {
        let entry = self.0.entries.get(key)?;
        let code = self.0.code.get(entry.at..entry.at.checked_add(entry.bytes)?)?;
        (crate::hash(code) == entry.sha256).then_some((code, &entry.functions[..]))
    }

    /// `text` is compiled here. Says so once for a label, if there is a file: who made it did not see the game draw this.
    pub(super) fn missing(&self, label: &str, text: &Text<'_>, groups: &[&Group]) -> R<()> {
        #[cfg(any(target_os = "macos", test))]
        if let Some(collected) = &self.0.collected {
            collected.add(label, text, groups)?;
        }
        let _ = (text, groups);
        if !self.0.entries.is_empty() && self.0.missing.lock().unwrap_or_else(PoisonError::into_inner).insert(label.to_owned()) {
            eprintln!("READY_CODE_MISSING: {label}; it is compiled here");
        }
        Ok(())
    }

    /// Whether it collects what a game draws with, to make that ready.
    pub(crate) fn is_making(&self) -> bool {
        #[cfg(any(target_os = "macos", test))]
        return self.0.collected.is_some();
        #[cfg(not(any(target_os = "macos", test)))]
        false
    }

    /// For a run's report.
    pub(crate) fn report(&self) -> serde_json::Value {
        let missing = self.0.missing.lock().unwrap_or_else(PoisonError::into_inner);
        serde_json::json!({"found": self.0.found.load(Ordering::Relaxed), "missing": *missing})
    }
}

/// What only `make` does with it.
#[cfg(any(target_os = "macos", test))]
impl ReadyCode {
    pub(super) fn collecting() -> Self {
        Self(Arc::new(Contents { collected: Some(Default::default()), ..Default::default() }))
    }

    pub(super) fn collected(&self) -> &super::make::Collected {
        self.0.collected.as_ref().expect("asked of what `collecting` gave")
    }

    /// The file with the code of each key and its functions.
    pub(super) fn file(made: impl IntoIterator<Item = (String, Vec<u8>, Vec<String>)>) -> R<Vec<u8>> {
        let (mut entries, mut all) = (BTreeMap::new(), Vec::new());
        for (key, code, functions) in made {
            entries.insert(key, Entry { at: all.len(), bytes: code.len(), sha256: crate::hash(&code), functions });
            all.extend(code);
        }
        let index = serde_json::to_vec(&entries).map_err(|error| error.to_string())?;
        let length = u32::try_from(index.len()).map_err(|error| error.to_string())?.to_le_bytes();
        Ok([&MAGIC[..], &length, &index, &all].concat())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_of_the_translator_is_a_change_of_the_key() {
        let lock = include_str!("../../Cargo.lock").replace('\r', "");
        let version = lock.split("name = \"naga\"\nversion = \"").nth(1).and_then(|rest| rest.split('"').next()).unwrap();
        assert!(TRANSLATION.starts_with(&format!("naga {version},")), "naga is {version} now: TRANSLATION says {TRANSLATION}");
    }

    #[test]
    fn a_file_gives_back_what_was_put_into_it_and_nothing_that_was_damaged() {
        let made = [("aa".to_owned(), vec![1, 2, 3], vec!["vs".to_owned(), "fs".to_owned()]), ("bb".to_owned(), vec![4], vec!["fs".to_owned()])];
        let file = ReadyCode::file(made).unwrap();
        let ready = ReadyCode::read(Some(file.clone()));
        assert_eq!(ready.get("aa"), Some((&[1, 2, 3][..], &["vs".to_owned(), "fs".to_owned()][..])));
        assert_eq!(ready.get("bb").map(|(code, _)| code), Some(&[4][..]));
        assert_eq!(ready.get("cc"), None);
        let mut damaged = file.clone();
        *damaged.last_mut().unwrap() = 9;
        let damaged = ReadyCode::read(Some(damaged));
        assert!(damaged.get("bb").is_none() && damaged.get("aa").is_some());
        assert!(ReadyCode::read(Some(file[..file.len() - 1].to_vec())).get("bb").is_none(), "cut off");
        for not_a_file in [&file[..10], b"<html>not found</html>", b""] {
            assert!(ReadyCode::read(Some(not_a_file.to_vec())).0.entries.is_empty());
        }
    }
}
