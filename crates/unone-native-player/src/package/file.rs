//! Files of a package that are read when they are wanted, and not kept: what a picture, a sound or a data file becomes
//! stays, its bytes do not.
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}},
};

use serde_json::Value;
use unone_engine::DataFile;

use super::{ARRIVING, Package};
use crate::{R, beside::Beside, hash};

pub(crate) type DataReader = Box<dyn FnMut(&str) -> R<Vec<u8>> + Send>;

/// A file of the package, to be read wherever there is time for it.
#[derive(Clone)]
pub(crate) enum PackageFile {
    Here(Arc<Vec<u8>>),
    OnDemand(Arc<OnDemand>),
}

impl PackageFile {
    /// Its bytes, as the manifest declares them. `ARRIVING` while the app is still downloading it.
    pub(crate) fn read(&self) -> R<Vec<u8>> {
        match self {
            Self::Here(bytes) => Ok(bytes.as_ref().clone()),
            Self::OnDemand(file) => file.read(),
        }
    }

    /// The same for the scripts, with the hash its receipt tells.
    fn data(&self) -> R<DataFile> {
        let bytes = self.read()?;
        Ok(match self {
            Self::OnDemand(file) if let Some(sha256) = file.sha256.as_str() => DataFile::verified(bytes, sha256.to_owned()),
            _ => DataFile::new(bytes),
        })
    }
}

pub(crate) struct OnDemand {
    path: String,
    bytes: Value,
    sha256: Value,
    /// Whether it was once found to be what the manifest declares.
    verified: AtomicBool,
    read: Arc<Mutex<DataReader>>,
}

impl OnDemand {
    fn read(&self) -> R<Vec<u8>> {
        let bytes = (self.read.lock().unwrap())(&self.path)?;
        if self.bytes != bytes.len() as u64 || !self.verified.load(Ordering::Relaxed) && self.sha256 != hash(&bytes) {
            return Err(format!("NATIVE_HASH_MISMATCH: {}", self.path));
        }
        self.verified.store(true, Ordering::Relaxed);
        Ok(bytes)
    }
}

/// By path under content/.
#[derive(Default)]
pub(crate) struct OnDemandFiles(BTreeMap<String, Arc<OnDemand>>);

impl OnDemandFiles {
    /// `files`: path, declared bytes and declared sha256.
    pub(super) fn new(files: impl Iterator<Item = (String, Value, Value)>, read: &Arc<Mutex<DataReader>>) -> Self {
        let file = |(path, bytes, sha256): (String, Value, Value)| (path.clone(), Arc::new(OnDemand { path, bytes, sha256, verified: AtomicBool::new(false), read: Arc::clone(read) }));
        Self(files.map(file).collect())
    }

    /// One file, read by `read`.
    #[cfg(test)]
    pub(crate) fn one(path: &str, bytes: &[u8], read: impl FnMut(&str) -> R<Vec<u8>> + Send + 'static) -> Self {
        let file = (path.to_owned(), Value::from(bytes.len()), Value::from(hash(bytes)));
        Self::new(std::iter::once(file), &Arc::new(Mutex::new(Box::new(read))))
    }

    pub(crate) fn file(&self, path: &str) -> R<PackageFile> {
        self.0.get(path).cloned().map(PackageFile::OnDemand).ok_or_else(|| format!("NATIVE_FILE_MISSING: {path}"))
    }
}

/// The data files the scripts ask for while the game runs.
pub(crate) struct DataFiles {
    package: Arc<Package>,
    /// Those only the scripts read.
    data: OnDemandFiles,
    /// Reads them while the ticks go on; None where a request has to be answered in the next tick.
    beside: Option<Beside<R<DataFile>>>,
}

impl DataFiles {
    pub(crate) fn new(package: Arc<Package>, data: OnDemandFiles, at_once: bool) -> Self {
        Self { package, data, beside: (!at_once).then(|| Beside::new("unone-data")) }
    }

    /// The file of a declared source; `ARRIVING` until it is read.
    pub(crate) fn read(&mut self, source: &str) -> R<DataFile> {
        let file = || {
            let path = format!("content/{source}");
            self.package.file(&path).or_else(|_| self.data.file(&path))
        };
        match self.beside.as_mut().filter(|beside| beside.available()) {
            None => file()?.data(),
            Some(beside) => {
                let read = beside.take(source, || file().map(|file| Box::new(move || file.data()) as _))?;
                read.unwrap_or_else(|| Err(ARRIVING.into()))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    #[test]
    fn a_data_file_is_read_beside_the_ticks_or_at_once() {
        for at_once in [true, false] {
            let package = Package { on_demand: None, code: Default::default(), digest: String::new(), files: BTreeMap::new() };
            let data = OnDemandFiles::one("content/x.bin", b"abc", |_| Ok(b"abc".to_vec()));
            let mut files = DataFiles::new(Arc::new(package), data, at_once);
            let first = files.read("x.bin");
            assert_eq!(first.is_ok(), at_once);
            let begun = Instant::now();
            while !at_once && files.read("x.bin").is_err_and(|error| super::super::is_arriving(&error)) {
                assert!(begun.elapsed() < Duration::from_secs(10), "it never came");
                std::thread::yield_now();
            }
            assert!(files.read("none.bin").is_err_and(|error| error.starts_with("NATIVE_FILE_MISSING")));
        }
    }

    #[test]
    fn a_file_other_than_declared_is_refused_every_time() {
        let files = OnDemandFiles::one("content/x.bin", b"abc", |_| Ok(b"abd".to_vec()));
        for _ in 0..2 {
            assert!(files.file("content/x.bin").unwrap().read().unwrap_err().starts_with("NATIVE_HASH_MISMATCH"));
        }
    }
}
