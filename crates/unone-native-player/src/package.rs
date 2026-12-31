//! Reading a package: its manifest, the content files verified against it,
//! and the files read on first use.
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

use serde::Deserialize;
use serde_json::Value;
use unone_engine::{EngineRuntime, HostProject};

use crate::{R, ensure_native_supported, hash, presentation_raster, safe_package_path};

/// A game package's verified content files, by path under content/.
pub struct Package {
    pub(crate) files: BTreeMap<String, Vec<u8>>,
    /// sha256 of export.json.
    pub(crate) digest: String,
    /// Files left unread at startup (pictures and sounds; in startup-screen
    /// mode everything but the core files), read and verified on first `get`.
    pub(crate) on_demand: Option<OnDemandFiles>,
}
pub(crate) type DataReader = Box<dyn FnMut(&str) -> R<Vec<u8>> + Send>;
/// A loaded package and the reader for its on-demand data assets.
pub(crate) struct LoadedPackage(pub(crate) Package, pub(crate) Option<DataReader>);

pub(crate) struct OnDemandFiles {
    entries: BTreeMap<String, (Value, Value, OnceLock<Vec<u8>>)>,
    read: DataReaderCell,
}
type DataReaderCell = Arc<Mutex<DataReader>>;

#[cfg(test)]
impl OnDemandFiles {
    /// One file, read by `read`.
    pub(crate) fn one(path: &str, bytes: &[u8], read: impl FnMut(&str) -> R<Vec<u8>> + Send + 'static) -> Self {
        let entry = (Value::from(bytes.len()), Value::from(hash(bytes)), OnceLock::new());
        Self { entries: BTreeMap::from([(path.to_owned(), entry)]), read: Arc::new(Mutex::new(Box::new(read))) }
    }
}

#[cfg(test)]
impl From<Package> for LoadedPackage {
    fn from(package: Package) -> Self {
        Self(package, None)
    }
}

/// Reads and verifies a package's content files against its manifest, a few
/// at a time, so the startup screen can show how far it has got.
pub(crate) struct PackageLoader<F> {
    read: F,
    digest: String,
    /// Content entries in manifest order: path, declared bytes, declared sha256.
    entries: Vec<(String, Value, Value)>,
    next: usize,
    files: BTreeMap<String, Vec<u8>>,
    loaded_bytes: u64,
    total_bytes: u64,
    deferred: BTreeMap<String, (Value, Value)>,
    startup: Option<Vec<String>>,
    /// Pictures and sounds, left for first use.
    media: Vec<(String, Value, Value)>,
}
impl<F: FnMut(&str) -> R<Vec<u8>>> PackageLoader<F> {
    pub(crate) fn open(read: F) -> R<Self> {
        Self::open_with_startup(read, None)
    }
    /// `startup`: the files the first screen needs. Some selects startup-screen
    /// mode, where only those and the core metadata load before boot and the
    /// rest load on first use.
    pub(crate) fn open_with_startup(mut read: F, startup: Option<Vec<String>>) -> R<Self> {
        let manifest = read("export.json")?;
        let value: Value = serde_json::from_slice(&manifest).map_err(|e| e.to_string())?;
        let mut entries = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        for file in value["files"].as_array().ok_or("NATIVE_PACKAGE_INVALID")? {
            let path = file["path"].as_str().ok_or("NATIVE_PATH_MISSING")?;
            if !safe_package_path(path) {
                return Err("NATIVE_PATH_INVALID".into());
            }
            if !path.starts_with("content/") {
                continue;
            }
            if !seen.insert(path.to_owned()) {
                return Err("NATIVE_DUPLICATE_PATH".into());
            }
            entries.push((path.to_owned(), file["bytes"].clone(), file["sha256"].clone()));
        }
        let total_bytes = entries.iter().map(|entry| entry.1.as_u64().unwrap_or(0)).sum();
        let mut loader = Self {
            read, digest: hash(&manifest), entries, next: 0, files: BTreeMap::new(),
            loaded_bytes: 0, total_bytes, deferred: BTreeMap::new(), startup, media: Vec::new(),
        };
        loader.select_deferred()?;
        if loader.startup.is_none() { loader.defer_media()?; }
        Ok(loader)
    }
    /// Leave pictures and sounds for first use, except what the presentation names.
    fn defer_media(&mut self) -> R<()> {
        let Some(assets) = self.file("content/assets.json")? else { return Ok(()) };
        let assets: Value = serde_json::from_slice(&assets).map_err(|e| e.to_string())?;
        let mut paths: BTreeSet<String> = assets["assets"].as_array().into_iter().flatten()
            .filter(|asset| asset["kind"] == "texture2d" || asset["kind"] == "audio")
            .filter_map(|asset| asset["source"].as_str().map(str::to_owned)).collect();
        if let Some(presentation) = self.file("content/presentation.json")? {
            protect(&serde_json::from_slice(&presentation).map_err(|e| e.to_string())?, &mut paths);
        }
        let later = |entry: &(String, Value, Value)| entry.0.strip_prefix("content/").is_some_and(|source| paths.contains(source));
        let (media, entries) = std::mem::take(&mut self.entries).into_iter().partition(later);
        (self.media, self.entries) = (media, entries);
        self.total_bytes -= self.media.iter().map(|entry| entry.1.as_u64().unwrap_or(0)).sum::<u64>();
        Ok(())
    }
    /// Leave out of the eager load the data files project.json declares on
    /// demand, unless something else also reads them eagerly.
    fn select_deferred(&mut self) -> R<()> {
        let Some(index) = self
            .entries
            .iter()
            .position(|e| e.0 == "content/project.json")
        else {
            return Ok(());
        };
        self.load_entry(index)?;
        let Some(mut paths) = on_demand_sources(&self.files["content/project.json"])? else {
            return Ok(());
        };
        self.protect_eager_sources(&mut paths)?;
        self.defer(&paths);
        Ok(())
    }
    /// One physical file may also serve a startup texture, font or another
    /// presentation resource. Keep it eager for that independent consumer.
    fn protect_eager_sources(&mut self, paths: &mut BTreeSet<String>) -> R<()> {
        for file in ["content/assets.json", "content/presentation.json"] {
            let Some(index) = self.entries.iter().position(|e| e.0 == file) else {
                continue;
            };
            self.load_entry(index)?;
            let mut json: Value =
                serde_json::from_slice(&self.files[file]).map_err(|e| e.to_string())?;
            if file == "content/assets.json"
                && let Some(assets) = json["assets"].as_array_mut()
            {
                for a in assets {
                    if a["kind"] == "data" && a["encoding"]["on_demand"] == true {
                        a.as_object_mut().unwrap().remove("source");
                    }
                }
            }
            protect(&json, paths);
        }
        Ok(())
    }
    /// Move the entries in `paths` that are not loaded yet out of the eager list.
    fn defer(&mut self, paths: &BTreeSet<String>) {
        self.entries.retain(|(path, size, sha)| {
            if path
                .strip_prefix("content/")
                .is_some_and(|source| paths.contains(source))
                && !self.files.contains_key(path)
            {
                self.deferred
                    .insert(path.clone(), (size.clone(), sha.clone()));
                self.total_bytes -= size.as_u64().unwrap_or(0);
                false
            } else {
                true
            }
        });
    }
    fn load_entry(&mut self, index: usize) -> R<()> {
        let (path, bytes_declared, sha_declared) = &self.entries[index];
        if self.files.contains_key(path) {
            return Ok(());
        }
        let bytes = (self.read)(path)?;
        if *sha_declared != hash(&bytes) || *bytes_declared != bytes.len() as u64 {
            return Err(format!("NATIVE_HASH_MISMATCH: {path}"));
        }
        self.loaded_bytes += bytes.len() as u64;
        self.files.insert(path.clone(), bytes);
        Ok(())
    }
    /// One verified file ahead of the rest; None when the manifest lacks it.
    pub(crate) fn file(&mut self, path: &str) -> R<Option<Vec<u8>>> {
        let Some(index) = self.entries.iter().position(|entry| entry.0 == path) else { return Ok(None) };
        self.load_entry(index)?;
        Ok(self.files.get(path).cloned())
    }
    /// Loads files until `budget` has passed (at least one); true when all are in.
    pub(crate) fn advance(&mut self, budget: Duration) -> R<bool> {
        if let Some(startup) = self.startup.take() {
            // Core metadata and the first screen's declared files are read before boot;
            // all other consumers resolve their bytes from the same pinned package.
            self.startup = Some(Vec::new());
            for path in ["content/project.json", "content/presentation.json", "content/assets.json", ENGINE_API_PATH, crate::asset_groups::PLAN_PATH]
                .into_iter().chain(startup.iter().map(String::as_str)) {
                self.file(path)?;
            }
            return Ok(true);
        }
        let started = Instant::now();
        while self.next < self.entries.len() {
            self.load_entry(self.next)?;
            self.next += 1;
            if started.elapsed() >= budget {
                break;
            }
        }
        Ok(self.next == self.entries.len())
    }
    /// sha256 of export.json.
    pub(crate) fn digest(&self) -> &str {
        &self.digest
    }
    /// Loaded and declared bytes, then loaded and declared files.
    pub(crate) fn progress(&self) -> (u64, u64, usize, usize) {
        (self.loaded_bytes, self.total_bytes, self.files.len(), self.entries.len())
    }
    pub(crate) fn finish(mut self) -> R<LoadedPackage>
    where
        F: Send + 'static,
    {
        while !self.advance(Duration::MAX)? {}
        presentation_raster::validate(
            self.files
                .get("content/presentation.json")
                .map(Vec::as_slice),
        )?;
        let deferred = self.deferred;
        let read: DataReaderCell = Arc::new(Mutex::new(Box::new(self.read)));
        let on_demand = (self.startup.is_some() || !self.media.is_empty()).then(|| OnDemandFiles {
            entries: self.entries.into_iter().chain(self.media)
                .filter(|(path, _, _)| !self.files.contains_key(path))
                .map(|(path, size, sha)| (path, (size, sha, OnceLock::new())))
                .collect(),
            read: Arc::clone(&read),
        });
        let lazy: DataReader = Box::new(move |source| {
            let path = format!("content/{source}");
            let (size, sha) = deferred
                .get(&path)
                .ok_or_else(|| format!("NATIVE_FILE_MISSING: {path}"))?;
            let bytes = (read.lock().unwrap())(&path)?;
            if *sha != hash(&bytes) || *size != bytes.len() as u64 {
                return Err(format!("NATIVE_HASH_MISMATCH: {path}"));
            }
            Ok(bytes)
        });
        Ok(LoadedPackage(
            Package {
                files: self.files,
                digest: self.digest,
                on_demand,
            },
            Some(lazy),
        ))
    }
}
/// How a reader answers for a file that the app is still downloading (embed.rs).
pub(crate) use unone_engine::FILE_ARRIVING as ARRIVING;
/// Whether `error` only says that a file is still on its way.
pub(crate) fn is_arriving(error: &str) -> bool {
    error.starts_with(ARRIVING)
}
#[cfg(any(embedded, test))]
/// While this file is in the package directory, the app is still downloading files into it.
const ARRIVING_MARK: &str = "arriving";
/// Reads a file of the package in `base`. One that is not there yet answers `ARRIVING` and is noted in `wanted`.
#[cfg(any(embedded, test))]
pub(crate) fn read_installed(base: &std::path::Path, path: &str, wanted: &Mutex<std::collections::BTreeSet<String>>) -> R<Vec<u8>> {
    // Looked at first: the app removes the mark after the last file, so without it every file is there.
    let arriving = base.join(ARRIVING_MARK).exists();
    let file = match base.join(path).canonicalize() {
        Ok(file) => file,
        Err(_) if arriving => {
            wanted.lock().unwrap().insert(path.to_owned());
            return Err(format!("{}: {path}", ARRIVING));
        }
        Err(e) => return Err(format!("EMBED_ASSET_MISSING: {path} ({e})")),
    };
    if !file.starts_with(base) {
        return Err("NATIVE_PATH_ESCAPE".into());
    }
    std::fs::read(file).map_err(|e| e.to_string())
}
/// The engine APIs a game's scripts name, written by the export.
const ENGINE_API_PATH: &str = "content/engine-api.json";
impl Package {
    pub(crate) fn load(read: impl FnMut(&str) -> R<Vec<u8>> + Send + 'static) -> R<LoadedPackage> {
        PackageLoader::open(read)?.finish()
    }
    pub(crate) fn get(&self, path: &str) -> R<&[u8]> {
        if let Some(bytes) = self.files.get(path) { return Ok(bytes); }
        let on_demand = self.on_demand.as_ref().ok_or_else(|| format!("NATIVE_FILE_MISSING: {path}"))?;
        let (size, sha, cell) = on_demand.entries.get(path).ok_or_else(|| format!("NATIVE_FILE_MISSING: {path}"))?;
        if let Some(bytes) = cell.get() { return Ok(bytes); }
        let bytes = (on_demand.read.lock().unwrap())(path)?;
        if *sha != hash(&bytes) || *size != bytes.len() as u64 {
            return Err(format!("NATIVE_HASH_MISMATCH: {path}"));
        }
        Ok(cell.get_or_init(|| bytes))
    }
    /// Whether the app is still downloading `path`; asking tells the app that the game wants it now.
    pub(crate) fn arriving(&self, path: &str) -> bool {
        self.on_demand.is_some() && self.get(path).is_err_and(|error| is_arriving(&error))
    }
    #[cfg(test)]
    pub(crate) fn runtime(&self, seed: u64) -> R<EngineRuntime> {
        let project=self.host_project()?;
        let data=self.data_assets(&project)?;
        start_runtime(project,seed,None,data)
    }
    /// A game made with a later engine names APIs this one lacks; say so before it starts, not in the middle of play.
    fn ensure_engine_has_apis(&self) -> R<()> {
        // Exports from before this list existed carry none.
        let Some(bytes) = self.files.get(ENGINE_API_PATH) else { return Ok(()) };
        let list: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        let known: BTreeSet<&str> = unone_engine::API_NAMES.lines().collect();
        let missing: Vec<&str> = list["uses"].as_array().into_iter().flatten().filter_map(Value::as_str)
            .filter(|name| !known.contains(name)).collect();
        if missing.is_empty() { return Ok(()); }
        Err(format!("ENGINE_TOO_OLD: this player's engine has no {}; update the player", missing.join(", ")))
    }
    pub(crate) fn host_project(&self) -> R<HostProject> {
        self.ensure_engine_has_apis()?;
        let mut project=HostProject::parse(self.get("content/project.json")?).map_err(|e|e.explanation)?;
        // Core validates prepare() before Renderer exists. Resolve its catalog
        // from the same verified package manifest that the GPU adapter uses.
        if let Some(bytes)=self.files.get("content/assets.json") {
            let manifest:Value=serde_json::from_slice(bytes).map_err(|e|e.to_string())?;
            project.asset_catalog=manifest["assets"].as_array().ok_or("ASSET_MANIFEST_INVALID")?.iter()
                .filter(|asset| asset["kind"]=="texture2d").map(|asset| {
                Ok(unone_engine::AssetCatalogEntry {id:asset["id"].as_str().ok_or("ASSET_ID_MISSING")?.into(),
                    kind:asset["kind"].as_str().ok_or("ASSET_KIND_MISSING")?.into()})
            }).collect::<R<_>>()?;
        }
        Ok(project)
    }
    /// Hand eager data assets and precompiled scripts to the runtime by id.
    pub(crate) fn data_assets(&self, project:&HostProject) -> R<BTreeMap<String,Vec<u8>>> {
        project.staged_files().into_iter()
            .map(|(id, source)| Ok((id.to_string(), self.get(&format!("content/{source}"))?.to_vec())))
            .collect()
    }
}

/// Start the engine runtime on a parsed project and check that this host can
/// present its first snapshot.
pub(crate) fn start_runtime(mut project:HostProject, seed:u64, viewport:Option<[u32;2]>, data:BTreeMap<String,Vec<u8>>)->R<EngineRuntime> {
    if let Some(size)=viewport {project.viewport_size=Some(size);}
    let runtime=project.into_runtime_with_data(seed, data)
        .map_err(|e| e.explanation)?;
    ensure_native_supported(&runtime.observe())?;
    Ok(runtime)
}

/// The data sources project.json declares on demand that no eager
/// declaration or script bytecode also uses; None when it declares none.
fn on_demand_sources(project: &[u8]) -> R<Option<BTreeSet<String>>> {
    #[derive(Deserialize)]
    struct Header {
        #[serde(default)]
        data_assets: Vec<unone_engine::DataAssetDecl>,
        script_bytecode: Option<unone_engine::ScriptBytecodeDecl>,
        script_module_bytecode: Option<unone_engine::ScriptModuleBytecodeDecl>,
    }
    let header: Header = serde_json::from_slice(project).map_err(|e| e.to_string())?;
    let mut paths: BTreeSet<_> = header
        .data_assets
        .iter()
        .filter(|d| d.on_demand)
        .map(|d| d.source.clone())
        .collect();
    if paths.is_empty() {
        return Ok(None);
    }
    for d in header.data_assets.iter().filter(|d| !d.on_demand) {
        paths.remove(&d.source);
    }
    if let Some(d) = header.script_bytecode {
        paths.remove(&d.source);
    }
    if let Some(d) = header.script_module_bytecode {
        paths.remove(&d.source);
    }
    Ok(Some(paths))
}

/// Remove every string anywhere in `value` from `paths`.
fn protect(value: &Value, paths: &mut BTreeSet<String>) {
    match value {
        Value::String(s) => {
            paths.remove(s);
        }
        Value::Array(items) => {
            for item in items {
                protect(item, paths);
            }
        }
        Value::Object(fields) => {
            for value in fields.values() {
                protect(value, paths);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use serde_json::json;

    use super::{ARRIVING_MARK, LoadedPackage, PackageLoader, read_installed};
    use crate::hash;

    #[test]
    fn pictures_and_sounds_stay_unread_until_something_uses_them() {
        let assets = json!({"assets":[
            {"id":"logo","kind":"texture2d","source":"logo.png"}, {"id":"tree","kind":"texture2d","source":"tree.png"},
            {"id":"bell","kind":"audio","source":"bell.mp3"}, {"id":"hut","kind":"mesh3d","source":"hut.json"}
        ]});
        let files: std::collections::BTreeMap<String, Vec<u8>> = [
            ("content/project.json", json!({}).to_string()), ("content/assets.json", assets.to_string()),
            ("content/presentation.json", json!({"startup":{"logo":"logo.png"}}).to_string()),
            ("content/logo.png", "logo".into()), ("content/tree.png", "tree".into()),
            ("content/bell.mp3", "bell".into()), ("content/hut.json", "{}".into()),
        ].into_iter().map(|(path, text)| (path.to_owned(), text.into_bytes())).collect();
        let listed: Vec<_> = files.iter().map(|(path, bytes)| json!({"path":path,"bytes":bytes.len(),"sha256":hash(bytes)})).collect();
        let manifest = json!({"files":listed}).to_string().into_bytes();
        let reads = Arc::new(Mutex::new(Vec::<String>::new()));
        let log = Arc::clone(&reads);
        let LoadedPackage(package, _) = PackageLoader::open(move |path: &str| {
            log.lock().unwrap().push(path.to_owned());
            if path == "export.json" { Ok(manifest.clone()) } else { files.get(path).cloned().ok_or_else(|| "unexpected read".into()) }
        }).unwrap().finish().unwrap();
        assert!(!reads.lock().unwrap().iter().any(|path| path.contains("tree") || path.contains("bell")), "{:?}", reads.lock().unwrap());
        assert!(package.files.contains_key("content/logo.png") && package.files.contains_key("content/hut.json"));
        assert_eq!(package.get("content/bell.mp3").unwrap(), b"bell");
        assert_eq!(package.get("content/bell.mp3").unwrap(), b"bell");
        assert_eq!(reads.lock().unwrap().iter().filter(|path| path.contains("bell")).count(), 1);
    }

    #[test]
    fn a_file_the_app_is_still_downloading_is_asked_for_and_read_once_it_is_there() {
        let folder = std::env::temp_dir().join(format!("unone-arriving-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(folder.join("content")).unwrap();
        let base = folder.canonicalize().unwrap();
        let (tree, wanted) = (b"tree".to_vec(), Arc::new(Mutex::new(Default::default())));
        let assets = json!({"assets":[{"id":"tree","kind":"texture2d","source":"tree.png"}]}).to_string().into_bytes();
        let mut listed = vec![json!({"path":"content/tree.png","bytes":tree.len(),"sha256":hash(&tree)})];
        for (path, bytes) in [("content/project.json", b"{}".to_vec()), ("content/presentation.json", b"{}".to_vec()), ("content/assets.json", assets)] {
            listed.push(json!({"path":path,"bytes":bytes.len(),"sha256":hash(&bytes)}));
            std::fs::write(base.join(path), bytes).unwrap();
        }
        std::fs::write(base.join("export.json"), json!({"files":listed}).to_string()).unwrap();
        std::fs::write(base.join(ARRIVING_MARK), b"").unwrap();
        let (place, asked) = (base.clone(), Arc::clone(&wanted));
        let LoadedPackage(package, _) = PackageLoader::open(move |path: &str| read_installed(&place, path, &asked)).unwrap().finish().unwrap();
        assert!(wanted.lock().unwrap().is_empty(), "nothing the start reads is missing");
        assert!(package.arriving("content/tree.png") && wanted.lock().unwrap().contains("content/tree.png"));
        assert!(!package.arriving("content/assets.json"));
        std::fs::write(base.join("content/tree.png"), &tree).unwrap();
        assert!(!package.arriving("content/tree.png"));
        assert_eq!(package.get("content/tree.png").unwrap(), b"tree");
        std::fs::remove_file(base.join(ARRIVING_MARK)).unwrap();
        let lost = read_installed(&base, "content/none.png", &wanted).unwrap_err();
        assert!(lost.starts_with("EMBED_ASSET_MISSING"), "without the mark a missing file is a fault: {lost}");
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn a_game_for_a_later_engine_is_refused_before_it_starts() {
        let refused = |uses: serde_json::Value| {
            let list = json!({"version":1,"uses":uses}).to_string().into_bytes();
            let manifest = json!({"files":[{"path":"content/engine-api.json","bytes":list.len(),"sha256":hash(&list)}]});
            let manifest = manifest.to_string().into_bytes();
            let read = move |path: &str| Ok(if path == "export.json" { manifest.clone() } else { list.clone() });
            let LoadedPackage(package, _) = PackageLoader::open(read).unwrap().finish().unwrap();
            package.host_project().err().unwrap()
        };
        let error = refused(json!(["ui.setRoot", "hologram.show"]));
        assert!(error.starts_with("ENGINE_TOO_OLD") && error.contains("hologram.show") && !error.contains("ui.setRoot"), "{error}");
        assert!(!refused(json!(["ui.setRoot"])).starts_with("ENGINE_TOO_OLD"));
    }

    #[test]
    fn installed_package_checks_later_files_on_first_use() {
        let project = b"{}".to_vec();
        let menu = b"menu".to_vec();
        let level = b"level".to_vec();
        let manifest = json!({"files":[
            {"path":"content/project.json","bytes":project.len(),"sha256":hash(&project)},
            {"path":"content/assets/menu.png","bytes":menu.len(),"sha256":hash(&menu)},
            {"path":"content/assets/level.png","bytes":level.len(),"sha256":hash(&level)}
        ]}).to_string().into_bytes();
        let reads = Arc::new(Mutex::new(Vec::<String>::new()));
        let log = Arc::clone(&reads);
        let read = move |path: &str| {
            log.lock().unwrap().push(path.to_owned());
            Ok(match path {
                "export.json" => manifest.clone(),
                "content/project.json" => project.clone(),
                "content/assets/menu.png" => menu.clone(),
                "content/assets/level.png" => b"other".to_vec(),
                _ => return Err("unexpected read".into()),
            })
        };
        let LoadedPackage(package, _) = PackageLoader::open_with_startup(
            read, Some(vec!["content/assets/menu.png".into()])
        ).unwrap().finish().unwrap();
        assert_eq!(reads.lock().unwrap().as_slice(), ["export.json", "content/project.json", "content/assets/menu.png"]);
        assert_eq!(package.get("content/assets/menu.png").unwrap(), b"menu");
        assert!(package.get("content/assets/level.png").unwrap_err().starts_with("NATIVE_HASH_MISMATCH"));
    }
}
