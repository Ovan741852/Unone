//! Shared host ingestion contract. Platform adapters own transport and storage,
//! never a separate interpretation of game configuration or replay input.
use crate::{Diagnostic, EngineRuntime, InputFrame, ProjectConfig, SourceProject};
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct HostProject {
    pub config: ProjectConfig,
    /// Entry script source; empty when `script_bytecode` declares a precompiled chunk.
    #[serde(default)]
    pub script: String,
    /// Precompiled entry script in place of `script`. Its bytes travel beside this
    /// JSON as staged data SCRIPT_BYTECODE_DATA_ID, never inside it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script_bytecode: Option<crate::ScriptBytecodeDecl>,
    #[serde(default)]
    pub job_sources: BTreeMap<String, String>,
    /// Modules the entry script may `require`, keyed by path relative to the
    /// entry script's directory ("world/terrain.luau"), as source text.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub script_modules: BTreeMap<String, String>,
    /// Precompiled modules in place of `script_modules`. Their bytes travel
    /// beside this JSON as staged data SCRIPT_MODULE_BYTECODE_DATA_ID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script_module_bytecode: Option<crate::ScriptModuleBytecodeDecl>,
    // Preserve original JSON locations for the common scene validator.
    #[serde(default)]
    #[cfg_attr(feature = "dev-tools", schemars(with = "Option<crate::SceneFile>"))]
    pub scene: Option<Box<serde_json::value::RawValue>>,
    /// Restored state is available in Game.start, never injected after startup.
    #[serde(default)]
    pub restored_save: Option<serde_json::Value>,
    /// What the host knows before the game begins (the player's language, the device, the clock): one JSON value per
    /// channel, read with api.input.getHostData in Game.start. The first tick reads its own frame's data instead.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub host_data: BTreeMap<String, serde_json::Value>,
    /// UI viewport aspect, supplied before Game.start; defaults to the
    /// project's declared display shape, else 16:9.
    /// Ignored when viewport_size is present: the physical size then defines
    /// the aspect exactly, so hosts may send a rounded CSS aspect alongside it.
    #[serde(default)]
    pub viewport_aspect: Option<f64>,
    /// Physical render-target pixels, supplied before Game.start when known.
    #[serde(default)]
    pub viewport_size: Option<[u32; 2]>,
    /// Stage safe area at startup, left/top/right/bottom in percentages of their respective axes.
    #[serde(default)]
    pub viewport_safe_area: Option<[f64; 4]>,
    /// Data assets the game reads with api.assets.load. The host delivers their
    /// bytes beside this JSON (into_runtime_with_data), never inside it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub data_assets: Vec<crate::DataAssetDecl>,
    /// Declared presentation assets; bytes and decoded/GPU objects stay in the host.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub asset_catalog: Vec<crate::AssetCatalogEntry>,
    /// How this runtime answers recoverable errors. Omitted means strict:
    /// only a player presenting a released game sends a lenient policy.
    #[serde(default)]
    pub error_policy: Option<crate::ErrorPolicy>,
    /// Named bundles in the project's image plan (player.image-assets.json).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub image_groups: Vec<String>,
    /// Texture IDs that may be requested individually through api.assets.imagePreloads.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub image_streams: Vec<String>,
    /// Set by a host that applies api.assets.imageGroups requests and reports
    /// each group's state as recorded input; status reads unsupported otherwise.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub image_group_host: bool,
}

/// The field a JSON error's position falls in, such as `asset_catalog[0].source`;
/// serde reports only the line and column of a payload that is one long line.
fn field_at(bytes: &[u8], line: usize, column: usize) -> String {
    let line_start = bytes.split_inclusive(|byte| *byte == b'\n').take(line.saturating_sub(1)).map(<[u8]>::len).sum::<usize>();
    let end = (line_start + column).min(bytes.len());
    let mut levels = Levels::default();
    let mut at = 0;
    while at < end {
        let byte = bytes[at];
        at += 1;
        levels.read(byte);
        if byte == b'"' {
            let start = at;
            while at < bytes.len() && bytes[at] != b'"' {
                at += if bytes[at] == b'\\' { 2 } else { 1 };
            }
            levels.text(&bytes[start..at.min(bytes.len())]);
            at += 1;
        }
    }
    levels.field()
}

enum Level {
    Object { key: Option<String>, names_key: bool },
    Array { index: usize, started: bool },
}

/// The objects and arrays of a JSON text that are open where it has been read to.
#[derive(Default)]
struct Levels(Vec<Level>);

impl Levels {
    /// A character outside every text, or the one that opens a text.
    fn read(&mut self, byte: u8) {
        if !byte.is_ascii_whitespace()
            && byte != b']'
            && let Some(Level::Array { started, .. }) = self.0.last_mut()
        {
            *started = true;
        }
        match (byte, self.0.last_mut()) {
            (b'{', _) => self.0.push(Level::Object { key: None, names_key: true }),
            (b'[', _) => self.0.push(Level::Array { index: 0, started: false }),
            (b'}' | b']', _) => drop(self.0.pop()),
            (b':', Some(Level::Object { names_key, .. })) => *names_key = false,
            (b',', Some(Level::Object { names_key, .. })) => *names_key = true,
            (b',', Some(Level::Array { index, .. })) => *index += 1,
            _ => {}
        }
    }

    /// A whole text: the name of the next value, where a name belongs.
    fn text(&mut self, text: &[u8]) {
        if let Some(Level::Object { key, names_key: true }) = self.0.last_mut() {
            *key = Some(String::from_utf8_lossy(text).into_owned());
        }
    }

    /// The path of the value being read, like `items[2].name`.
    fn field(&self) -> String {
        let mut field = String::new();
        for level in &self.0 {
            match level {
                Level::Object { key: Some(key), .. } => {
                    if !field.is_empty() {
                        field.push('.');
                    }
                    field.push_str(key);
                }
                Level::Array { index, started: true } => field.push_str(&format!("[{index}]")),
                _ => {}
            }
        }
        field
    }
}

/// The host payload is not a project this engine can start.
fn invalid(message: String) -> Box<Diagnostic> {
    Box::new(Diagnostic::error("HOST_PROJECT_INVALID", "Invalid host project payload", message))
}

impl HostProject {
    pub fn parse(bytes: &[u8]) -> Result<Self, Box<Diagnostic>> {
        serde_json::from_slice(bytes).map_err(|error| {
            let field = field_at(bytes, error.line(), error.column());
            invalid(if field.is_empty() {
                error.to_string()
            } else {
                format!("{field}: {error}. `game schema host-project` prints the accepted shape.")
            })
        })
    }

    /// Content files a host stages beside this payload, as (staged id,
    /// content-relative source): declared data assets, then the precompiled
    /// entry script and modules. The Web host's `payloadDataSources` lists the same.
    pub fn staged_files(&self) -> Vec<(&str, &str)> {
        let mut files: Vec<(&str, &str)> =
            self.data_assets.iter().filter(|asset| !asset.on_demand).map(|asset| (asset.id.as_str(), asset.source.as_str())).collect();
        if let Some(decl) = &self.script_bytecode {
            files.push((crate::SCRIPT_BYTECODE_DATA_ID, &decl.source));
        }
        if let Some(decl) = &self.script_module_bytecode {
            files.push((crate::SCRIPT_MODULE_BYTECODE_DATA_ID, &decl.source));
        }
        files
    }

    pub fn into_runtime(self, seed: u64) -> Result<EngineRuntime, Box<Diagnostic>> {
        self.into_runtime_with_data(seed, BTreeMap::new())
    }

    /// Start the runtime with the bytes of every declared data asset, keyed by id.
    pub fn into_runtime_with_data(self, seed: u64, mut data: BTreeMap<String, Vec<u8>>) -> Result<EngineRuntime, Box<Diagnostic>> {
        let script_bytecode = self.staged_script_bytecode(&mut data)?;
        let script_module_bytecode = self.staged_module_bytecode(&mut data)?;
        let error_policy = self.error_policy.unwrap_or_default();
        error_policy.validate().map_err(|error| invalid(error.into()))?;
        let scene = self.scene.as_deref().map(|raw| crate::parse_scene_fragment(raw.get())).transpose()?;
        EngineRuntime::load_source_project(SourceProject {
            config: self.config,
            source: self.script,
            script_bytecode,
            job_sources: self.job_sources,
            script_modules: self.script_modules,
            script_module_bytecode,
            scene,
            seed,
            restored_save: self.restored_save,
            host_data: self.host_data,
            viewport_aspect: self.viewport_aspect,
            viewport_size: self.viewport_size,
            viewport_safe_area: self.viewport_safe_area,
            data_assets: self.data_assets,
            asset_catalog: self.asset_catalog,
            data,
            error_policy,
            image_groups: self.image_groups,
            image_streams: self.image_streams,
            image_group_host: self.image_group_host,
        })
    }

    /// The main script's bytecode, taken from the staged data when declared
    /// (instead of source); staged bytecode without a declaration is refused.
    fn staged_script_bytecode(&self, data: &mut BTreeMap<String, Vec<u8>>) -> Result<Option<Vec<u8>>, Box<Diagnostic>> {
        match &self.script_bytecode {
            Some(decl) => {
                if !self.script.is_empty() {
                    return Err(invalid("SCRIPT_BYTECODE_INVALID: declare either script or script_bytecode".into()));
                }
                let bytes = data.remove(crate::SCRIPT_BYTECODE_DATA_ID).ok_or_else(|| {
                    invalid(format!("SCRIPT_BYTECODE_MISSING: stage {} as {}", decl.source, crate::SCRIPT_BYTECODE_DATA_ID))
                })?;
                Ok(Some(crate::script_bytecode::admit(decl, bytes).map_err(invalid)?))
            }
            None if data.contains_key(crate::SCRIPT_BYTECODE_DATA_ID) => {
                Err(invalid("SCRIPT_BYTECODE_UNDECLARED: staged bytecode needs a script_bytecode declaration".into()))
            }
            None => Ok(None),
        }
    }

    /// The modules' bytecode, the same way: declared instead of module
    /// sources, and never staged without a declaration.
    fn staged_module_bytecode(&self, data: &mut BTreeMap<String, Vec<u8>>) -> Result<BTreeMap<String, Vec<u8>>, Box<Diagnostic>> {
        match &self.script_module_bytecode {
            Some(decl) => {
                if !self.script_modules.is_empty() {
                    return Err(invalid("SCRIPT_BYTECODE_INVALID: declare either script_modules or script_module_bytecode".into()));
                }
                let bytes = data.remove(crate::SCRIPT_MODULE_BYTECODE_DATA_ID).ok_or_else(|| {
                    invalid(format!("SCRIPT_BYTECODE_MISSING: stage {} as {}", decl.source, crate::SCRIPT_MODULE_BYTECODE_DATA_ID))
                })?;
                crate::script_bytecode::admit_modules(decl, bytes).map_err(invalid)
            }
            None if data.contains_key(crate::SCRIPT_MODULE_BYTECODE_DATA_ID) => {
                Err(invalid("SCRIPT_BYTECODE_UNDECLARED: staged module bytecode needs a script_module_bytecode declaration".into()))
            }
            None => Ok(BTreeMap::new()),
        }
    }
}

pub fn parse_input_frame(bytes: &[u8]) -> Result<InputFrame, Box<Diagnostic>> {
    let frame: InputFrame = serde_json::from_slice(bytes)
        .map_err(|error| Box::new(Diagnostic::error("INPUT_FRAME_INVALID", "Invalid normalized input frame", error.to_string())))?;
    frame.validate()?;
    Ok(frame)
}

/// Canonical EngineResult diagnostic fields, with legacy aliases during migration.
pub fn host_error(kind: &str, diagnostic: &Diagnostic) -> serde_json::Value {
    serde_json::json!({"ok": false, "value": null, "diagnostics": [diagnostic], "effects": [],
        "kind": kind, "diagnostic": diagnostic, "error": diagnostic.explanation,
        "message": diagnostic.explanation})
}

/// Scalar device events are held until released; explicit normalized frames
/// are consumed once. Mixing the two never resurrects an old pressed pointer.
#[derive(Default)]
pub struct HostInputState {
    pointer: Option<crate::PointerInput>,
    actions: BTreeMap<String, bool>,
    queued: Option<InputFrame>,
}

impl HostInputState {
    pub fn try_queue_frame(&mut self, frame: InputFrame) -> Result<(), String> {
        frame.validate().map_err(|e| e.explanation.clone())?;
        if self.queued.as_ref().is_some_and(|old| old.data_assets.is_some()) {
            return Err("DEFERRED_DATA_ALREADY_QUEUED: tick the queued data receipts first".into());
        }
        if self.queued.as_ref().is_some_and(|old| old.physical.is_some()) {
            return Err("INPUT_PHYSICAL_ALREADY_QUEUED: tick the accepted batch before another input frame".into());
        }
        self.queued = Some(frame);
        Ok(())
    }
    pub fn queue_frame(&mut self, frame: InputFrame) -> Result<(), String> {
        self.try_queue_frame(frame)
    }

    pub fn set_pointer(&mut self, position: crate::Vec2, down: bool) -> Result<(), Box<Diagnostic>> {
        crate::values::validate_vec2(position, "Pointer position")?;
        self.pointer = Some(crate::PointerInput { position, down, screen_position: None });
        Ok(())
    }

    pub fn set_screen_pointer(&mut self, position: crate::Vec2) -> Result<(), Box<Diagnostic>> {
        crate::values::validate_vec2(position, "Pointer screen position")?;
        self.pointer
            .get_or_insert(crate::PointerInput { position: crate::Vec2::default(), down: false, screen_position: None })
            .screen_position = Some(position);
        Ok(())
    }

    pub fn set_action(&mut self, name: String, down: bool) {
        self.actions.insert(name, down);
    }

    pub fn release_all(&mut self) {
        self.actions.clear();
        // Held state is released, but an accepted physical batch is a sequenced
        // transaction: dropping it here would leave the producer's cursor ahead
        // of the receipt and fail every later batch with INPUT_PHYSICAL_CURSOR.
        // Semantic UI edits (text submit, slider end) are likewise one-shot. Host data is not
        // user input: releasing held keys keeps the latest state a renderer sent.
        if let Some(frame) = &mut self.queued {
            frame.actions.clear();
            if let Some(pointer) = &mut frame.pointer {
                pointer.down = false;
            }
            if frame.data_assets.is_none()
                && frame.physical.is_none()
                && frame.ui_sliders.is_empty()
                && frame.ui_text_inputs.is_empty()
                && frame.host_data.is_empty()
                && frame.visibility.is_none()
            {
                self.queued = None;
            }
        }
        if let Some(pointer) = &mut self.pointer {
            pointer.down = false;
        }
    }

    pub fn consume_frame(&mut self) -> InputFrame {
        if let Some(frame) = self.queued.take() {
            self.actions.clear();
            if let Some(pointer) = &frame.pointer {
                self.pointer = Some(pointer.clone());
            }
            if let Some(pointer) = &mut self.pointer {
                pointer.down = false;
            }
            return frame;
        }
        InputFrame { actions: std::mem::take(&mut self.actions), pointer: self.pointer.clone(), ..InputFrame::default() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn typo_payloads_and_nested_input_fail_before_running() {
        assert!(HostProject::parse(br#"{"config":{"name":"p","system":{}},"script":"return {}"}"#).is_err());
        for input in [r#"{"action":{}}"#, r#"{"pointer":{"position":{"x":1,"y":2,"z":3}}}"#, r#"{"actions":{" ":true}}"#] {
            assert!(parse_input_frame(input.as_bytes()).is_err(), "{input}");
        }
    }

    #[test]
    fn queued_frames_never_resurrect_held_inputs() {
        let mut input = HostInputState::default();
        input.set_pointer(crate::Vec2 { x: 9.0, y: 8.0 }, true).unwrap();
        input.set_action("old".into(), true);
        input.queue_frame(parse_input_frame(br#"{"pointer":{"position":{"x":1,"y":2},"down":true}}"#).unwrap()).unwrap();
        assert!(input.consume_frame().pointer.unwrap().down);
        let next = input.consume_frame();
        assert!(next.actions.is_empty());
        let pointer = next.pointer.unwrap();
        assert!(!pointer.down);
        assert_eq!(pointer.position.x, 1.0);
        input.set_action("tap".into(), true);
        input.release_all();
        assert!(input.consume_frame().actions.is_empty());
    }

    #[test]
    fn release_all_keeps_an_accepted_physical_batch_and_releases_held_state() {
        let mut input = HostInputState::default();
        input
            .queue_frame(
                parse_input_frame(
                    br#"{"actions":{"Fire":true},"pointer":{"position":{"x":1,"y":2},"down":true},
            "physical":{"profile":"ordered_physical_v1","epoch":1,"after_sequence":0,"through_sequence":1,
            "events":[{"sequence":1,"received_us":5,"origin":"fixture","route":"control","kind":"reset","scope":"all","reason":"load"}]}}"#,
                )
                .unwrap(),
            )
            .unwrap();
        input.release_all();
        let frame = input.consume_frame();
        assert_eq!(frame.physical.unwrap().through_sequence, 1);
        assert!(frame.actions.is_empty());
        assert!(!frame.pointer.unwrap().down);
    }

    #[test]
    fn startup_restores_save_and_tick_observation_has_completed_audio_lifecycle() {
        let bytes = serde_json::to_vec(&json!({"config":{"name":"contract",
            "systems":{"physics2d":false},"audio":{"categories":{"music":{"fade_in_frames":1}}}},"restored_save":{"credits":9},
            "script": "local Game = {} function Game.start(api) api.observation.set('saved',api.save.get()) api.audio.loop('music://test',{category='music'}) end function Game.update(api,dt) end return Game"
        })).unwrap();
        let mut runtime = HostProject::parse(&bytes).unwrap().into_runtime(7).unwrap();
        assert_eq!(runtime.observe().observations["saved"], json!({"credits":9}));
        let tick = runtime.tick().unwrap();
        assert_eq!(serde_json::to_value(&tick).unwrap(), serde_json::to_value(runtime.observe()).unwrap());
        assert_eq!(tick.audio_loops[0].phase, crate::audio::AudioPhase::Playing);
    }
}
