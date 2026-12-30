//! One web generation: every file of an export under a name made from all of their bytes.
use super::{digest, replace_required};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::{fs, path::Path, rc::Rc};

struct WebFileContent {
    bytes: Vec<u8>,
    sha256: String,
}

impl WebFileContent {
    fn new(bytes: Vec<u8>) -> Self {
        let sha256 = digest(&bytes);
        Self { bytes, sha256 }
    }
}

pub(super) struct WebGeneration {
    root: String,
    files: Vec<(String, Rc<WebFileContent>)>,
}

impl WebGeneration {
    /// The folder of this generation inside an export.
    pub(super) fn root(&self) -> &str {
        &self.root
    }

    pub(super) fn total_bytes(&self) -> usize {
        self.files.iter().map(|(_, content)| content.bytes.len()).sum()
    }

    pub(super) fn inventory(&self) -> Vec<Value> {
        self.files.iter().map(|(path, content)| json!({"path": path, "bytes": content.bytes.len(), "sha256": content.sha256})).collect()
    }

    fn write_files(&self, output: &Path) -> Result<()> {
        for (path, content) in &self.files {
            // A legacy alias is independently writable after export.
            let destination = output.join(path);
            fs::create_dir_all(destination.parent().unwrap())?;
            fs::write(destination, &content.bytes)?;
        }
        Ok(())
    }
}

/// The generation and each legacy destination share their in-memory bytes and digest.
pub(super) fn seal_web_generation(files: Vec<(String, Vec<u8>)>, index: &str) -> Result<WebGeneration> {
    ensure!(!index.contains("<base"), coded!("PLAYER_BASE_CONFLICT", "template must not supply a base element"));
    let mut files: Vec<_> = files.into_iter().map(|(path, bytes)| (path, Rc::new(WebFileContent::new(bytes)))).collect();
    // Identity includes every supplied row, even when equivalent destinations coalesce below.
    let mut inventory: Vec<_> = files.iter().map(|(path, content)| (path, &content.sha256)).collect();
    inventory.sort_unstable();
    let identity = serde_json::to_vec(&(index, inventory))?;
    let root = format!("releases/{}/", digest(&identity));
    let index = replace_required(index.to_owned(), "<head>", &format!("<head><base href=\"{root}\">"))?;

    let count = files.len();
    files.reserve(count + 1);
    for i in 0..count {
        let (path, content) = &files[i];
        files.push((format!("{root}{path}"), Rc::clone(content)));
    }
    files.push(("index.html".to_owned(), Rc::new(WebFileContent::new(index.into_bytes()))));
    files.sort_by(|a, b| a.0.cmp(&b.0));
    files.dedup_by(|a, b| a.0 == b.0 && a.1.bytes == b.1.bytes);
    let mut seen = std::collections::BTreeSet::new();
    for (path, _) in &files {
        ensure!(seen.insert(path.replace('\\', "/").to_lowercase()), "export destination collision: {path}");
    }
    Ok(WebGeneration { root, files })
}

/// Writes the sealed generation and its report, removing the output tree again if any write fails.
pub(super) fn write_web_export(output: &Path, generation: &WebGeneration, report: &Value) -> Result<()> {
    fs::create_dir_all(output)?;
    let write = (|| -> Result<()> {
        generation.write_files(output)?;
        fs::write(output.join("export.json"), serde_json::to_vec_pretty(report)?)?;
        Ok(())
    })();
    if write.is_err() {
        let _ = fs::remove_dir_all(output);
    }
    write
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub(in crate::export) fn verify_written_inventory(output: &Path, inventory: &[Value]) -> usize {
        let mut total_bytes = 0;
        for row in inventory {
            let bytes = fs::read(output.join(row["path"].as_str().unwrap())).unwrap();
            assert_eq!(row["bytes"], bytes.len());
            assert_eq!(row["sha256"], digest(&bytes));
            total_bytes += bytes.len();
        }
        assert!(inventory.windows(2).all(|w| w[0]["path"].as_str() < w[1]["path"].as_str()));
        total_bytes
    }

    pub(in crate::export) fn write_test_generation(files: Vec<(String, Vec<u8>)>, html: &str) -> (WebGeneration, tempfile::TempDir) {
        let generation = seal_web_generation(files, html).unwrap();
        let dir = tempfile::tempdir().unwrap();
        generation.write_files(dir.path()).unwrap();
        verify_written_inventory(dir.path(), &generation.inventory());
        (generation, dir)
    }

    #[test]
    fn web_generation_pins_all_resources_and_changes_on_any_input() {
        let input = vec![
            ("runtime/core.js".into(), b"js".to_vec()),
            ("runtime/core.wasm".into(), b"wasm".to_vec()),
            ("web/player/main.js".into(), b"host".to_vec()),
            ("content/project.json".into(), b"project".to_vec()),
        ];
        let html = "<html><head></head></html>";
        let (generation, dir) = write_test_generation(input.clone(), html);
        let root = &generation.root;
        assert_eq!(root, "releases/7e36e54bd4ab262ffe93b1eb8a37bd56ef1e10f3ff3a6ec885ac10e161c0b6dd/");
        assert!(fs::read_to_string(dir.path().join("index.html")).unwrap().contains(&format!("<base href=\"{root}\">")));
        assert_eq!(generation.files.len(), 2 * input.len() + 1);
        for (path, bytes) in &input {
            let find = |name: &str| &generation.files.iter().find(|(p, _)| p == name).unwrap().1;
            assert!(Rc::ptr_eq(find(path), find(&format!("{root}{path}"))));
            let alias = dir.path().join(path);
            let release = dir.path().join(root).join(path);
            assert_eq!(&fs::read(&alias).unwrap(), bytes);
            fs::write(alias, "mutable alias").unwrap();
            assert_eq!(&fs::read(release).unwrap(), bytes);
        }
        let mut reversed = input.clone();
        reversed.reverse();
        assert_eq!(&write_test_generation(reversed, html).0.root, root);
        for i in 0..input.len() {
            let mut changed = input.clone();
            changed[i].1.push(1);
            let (next, output) = write_test_generation(changed.clone(), html);
            assert_ne!(&next.root, root);
            for (path, bytes) in changed {
                assert_eq!(fs::read(output.path().join(&next.root).join(&path)).unwrap(), bytes);
                assert_eq!(fs::read(output.path().join(path)).unwrap(), bytes);
            }
        }
        assert_ne!(&write_test_generation(input.clone(), "<head>new</head>").0.root, root);
        assert!(seal_web_generation(input, "<head><base href='x'></head>").is_err());
    }

    #[test]
    fn web_generation_keeps_duplicate_identity_and_rejects_conflicting_destinations() {
        let file = ("assets/a".to_owned(), vec![1, 2, 3]);
        let html = "<head></head>";
        let (single, _dir) = write_test_generation(vec![file.clone()], html);
        let (duplicate, _dir) = write_test_generation(vec![file.clone(), file.clone()], html);
        assert_ne!(single.root, duplicate.root);
        assert_eq!(duplicate.inventory().len(), 3);
        for (collision, bytes) in [("assets/a", vec![4]), ("Assets/A", file.1.clone()), ("assets\\a", file.1.clone())] {
            assert!(seal_web_generation(vec![file.clone(), (collision.to_owned(), bytes)], html).is_err());
        }
    }
}
