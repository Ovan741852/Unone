//! Development-only Lua tool registry. Callbacks execute between simulation ticks.
use std::collections::BTreeMap;

use mlua::{Function, Value};
use serde::{Deserialize, Serialize};

use super::{EngineRuntime, memory, observation_digest, profiling};
use crate::diagnostics::Diagnostic;

#[derive(Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct DebugTab {
    pub id: String,
    pub label: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum DebugControl {
    Button { id: String, tab: String, label: String },
    Label { id: String, tab: String, text: String },
    Checkbox { id: String, tab: String, label: String, checked: bool },
}
impl DebugControl {
    fn fields(&self) -> (&str, &str, &str) {
        match self {
            Self::Button { id, tab, label } | Self::Checkbox { id, tab, label, .. } => (id, tab, label),
            Self::Label { id, tab, text } => (id, tab, text),
        }
    }
}
#[derive(Default, Clone)]
pub(super) struct DebugTools {
    /// Goes up with every tab and control, so a host knows its list is old.
    revision: u64,
    tabs: BTreeMap<String, DebugTab>,
    controls: BTreeMap<String, DebugControl>,
    callbacks: BTreeMap<String, Function>,
}
impl DebugTools {
    /// No tools yet, at a revision that makes every list handed out so far old.
    #[cfg(feature = "dev-tools")]
    pub fn reload_candidate(&self) -> Self {
        Self { revision: self.revision + 1, ..Self::default() }
    }

    /// The callback of button `id`, or of checkbox `id` about to become `value`.
    /// The caller must have seen the tools at `revision`.
    fn callback(&self, id: &str, revision: u64, value: Option<bool>) -> mlua::Result<Function> {
        if revision != self.revision {
            return Err(error("DEBUG_STALE_REVISION: refresh tools before invoking"));
        }
        let takes_value = match self.controls.get(id) {
            None => return Err(error("DEBUG_CONTROL_NOT_FOUND: refresh tools and use a registered ID")),
            Some(DebugControl::Label { .. }) => None,
            Some(DebugControl::Button { .. }) => Some(false),
            Some(DebugControl::Checkbox { .. }) => Some(true),
        };
        if takes_value != Some(value.is_some()) {
            return Err(error("DEBUG_INVOKE_INVALID: checkbox needs boolean value; button takes no value; label cannot be invoked"));
        }
        self.callbacks.get(id).cloned().ok_or_else(|| error("DEBUG_CALLBACK_NOT_FOUND"))
    }

    fn describe(&self) -> serde_json::Value {
        serde_json::json!({"revision":self.revision,"tabs":self.tabs.values().collect::<Vec<_>>(),"controls":self.controls.values().collect::<Vec<_>>()})
    }
    pub fn tab(&mut self, tab: DebugTab) -> mlua::Result<()> {
        valid_id(&tab.id)?;
        valid_text(&tab.label)?;
        if self.tabs.contains_key(&tab.id) || self.tabs.len() >= 16 {
            return Err(error("DEBUG_TAB_INVALID: duplicate tab or limit of 16 tabs reached"));
        }
        self.tabs.insert(tab.id.clone(), tab);
        self.revision += 1;
        Ok(())
    }
    pub fn register(&mut self, control: DebugControl, callback: Option<Function>) -> mlua::Result<()> {
        let (id, tab, label) = control.fields();
        valid_id(id)?;
        valid_text(label)?;
        if !self.tabs.contains_key(tab) || self.controls.contains_key(id) || self.controls.len() >= 128 {
            return Err(error("DEBUG_CONTROL_INVALID: unknown tab, duplicate control or limit of 128 controls reached"));
        }
        if matches!(control, DebugControl::Label { .. }) != callback.is_none() {
            return Err(error("DEBUG_CALLBACK_INVALID: button/checkbox require a callback; label must not have one"));
        }
        let id = id.to_string();
        if let Some(callback) = callback {
            self.callbacks.insert(id.clone(), callback);
        }
        self.controls.insert(id, control);
        self.revision += 1;
        Ok(())
    }
    pub fn set(&mut self, id: &str, value: Value) -> mlua::Result<()> {
        match (self.controls.get_mut(id), value) {
            (Some(DebugControl::Label { text, .. }), Value::String(value)) => {
                let value = value.to_str()?.to_string();
                valid_text(&value)?;
                *text = value;
            }
            (Some(DebugControl::Checkbox { checked, .. }), Value::Boolean(value)) => *checked = value,
            _ => {
                return Err(error("DEBUG_VALUE_INVALID: set requires a known label/string or checkbox/boolean"));
            }
        };
        Ok(())
    }
}
fn error(message: &str) -> mlua::Error {
    mlua::Error::RuntimeError(message.into())
}
fn valid_id(value: &str) -> mlua::Result<()> {
    if value.is_empty() || value.len() > 80 || !value.bytes().all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c)) {
        return Err(error("DEBUG_ID_INVALID: use 1..80 ASCII letters, digits, dot, dash or underscore"));
    }
    Ok(())
}
fn valid_text(value: &str) -> mlua::Result<()> {
    if value.len() > 4096 {
        return Err(error("DEBUG_TEXT_LIMIT: maximum 4096 UTF-8 bytes"));
    }
    Ok(())
}

#[derive(Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(tag = "method", rename_all = "snake_case", deny_unknown_fields)]
pub enum PreviewRequest {
    Snapshot {},
    Tools {},
    Profile {},
    ProfileStart {
        #[serde(default)]
        sampling: bool,
    },
    ProfileStop {},
    /// Explicit diagnostic operation; collection is never automatic.
    MemorySample {
        label: String,
        #[serde(default)]
        collect: bool,
        #[serde(default)]
        warmup: bool,
    },
    MemoryReport {},
    MemoryReset {},
    Invoke {
        id: String,
        revision: u64,
        #[serde(default)]
        value: Option<bool>,
    },
}
impl EngineRuntime {
    pub fn preview_request(&mut self, request: PreviewRequest) -> Result<serde_json::Value, Box<Diagnostic>> {
        Panel(self).answer(request)
    }
}

/// The developer panel's requests, run between ticks.
struct Panel<'a>(&'a mut EngineRuntime);

impl Panel<'_> {
    fn answer(&mut self, request: PreviewRequest) -> Result<serde_json::Value, Box<Diagnostic>> {
        match request {
            PreviewRequest::MemorySample { label, collect, warmup } => self.0.memory_sample(&label, collect, warmup),
            PreviewRequest::MemoryReport {} => Ok(self.0.memory_report()),
            PreviewRequest::MemoryReset {} => {
                memory::reset(self.0.script.lua());
                Ok(self.0.memory_report())
            }
            PreviewRequest::Tools {} => Ok(serde_json::json!({"tools":self.0.cells.debug_tools.borrow().describe()})),
            PreviewRequest::ProfileStart { sampling } => {
                self.start_profile(sampling)?;
                Ok(self.profile_window())
            }
            PreviewRequest::ProfileStop {} => {
                self.stop_profile();
                Ok(self.profile_window())
            }
            PreviewRequest::Profile {} => Ok(self.profile_window()),
            PreviewRequest::Invoke { id, revision, value } => {
                self.invoke_tool(&id, revision, value)?;
                self.development_snapshot()
            }
            PreviewRequest::Snapshot {} => self.development_snapshot(),
        }
    }

    /// Opens a measurement window. Refuses one already active, and function
    /// sampling in the phase-only build.
    fn start_profile(&mut self, sampling: bool) -> Result<(), Box<Diagnostic>> {
        if cfg!(feature = "phase-profile") && sampling {
            return Err(Box::new(Diagnostic::error(
                "PROFILE_SAMPLING_UNAVAILABLE",
                "Function sampling is unavailable in the phase-only diagnostic",
                "Use sampling=false for production-bytecode Core timings, or an ordinary preview build for function and VM sampling.",
            )));
        }
        if profiling::state(self.0.script.lua()).borrow().is_active() {
            return Err(Box::new(Diagnostic::error(
                "PROFILE_ACTIVE",
                "A measurement is already active",
                "Call profile.stop before starting another window.",
            )));
        }
        self.0.measurements.restart();
        self.0.cells.ui_churn.borrow_mut().start_window();
        #[cfg(feature = "jobs")]
        self.0.cells.jobs.borrow_mut().profile_start();
        profiling::start(self.0.script.lua(), self.0.cells.frame(), sampling);
        Ok(())
    }

    fn stop_profile(&mut self) {
        #[cfg(feature = "jobs")]
        self.0.cells.jobs.borrow_mut().profile_stop();
        profiling::stop(self.0.script.lua());
        self.0.cells.ui_churn.borrow_mut().stop_window();
    }

    /// The measurement window, the frame costs and what build measured them.
    fn profile_window(&self) -> serde_json::Value {
        serde_json::json!({"performance":self.0.performance_report(),"window":profiling::state(self.0.script.lua()).borrow().report(),
        "build":{"debug_assertions":cfg!(debug_assertions),"preview_tools":true,"luau_execution":"interpreter","native_codegen_disabled_for_profiling":cfg!(feature="native-codegen")},"execution":crate::execution_mode(),"counts_frame":self.0.cells.frame(),"jobs":self.0.jobs().report()})
    }

    /// Runs a developer tool's callback: a button press, or a checkbox set to
    /// `value`. The tools must be at `revision`.
    fn invoke_tool(&mut self, id: &str, revision: u64, value: Option<bool>) -> Result<(), Box<Diagnostic>> {
        // No registry borrow survives arbitrary Lua execution. Failure can
        // leave Lua/game changes; do not promise rollback of a Lua heap.
        let callback = self.0.cells.debug_tools.borrow().callback(id, revision, value).map_err(|error| tool_failed(error, false))?;
        let _watch = self.0.script.watch("A developer tool callback");
        callback.call::<()>(value).map_err(|error| tool_failed(error, true))?;
        if let Some(checked) = value {
            self.0.cells.debug_tools.borrow_mut().set(id, Value::Boolean(checked)).map_err(|error| tool_failed(error, true))?;
        }
        Ok(())
    }

    /// The tools, the observation with its digest and save payload, the frame
    /// costs and the last 200 log lines.
    fn development_snapshot(&self) -> Result<serde_json::Value, Box<Diagnostic>> {
        let snapshot = self.0.observe();
        let digest = observation_digest(&snapshot).map_err(|error| {
            Box::new(Diagnostic::error("OBSERVATION_SERIALIZATION_FAILED", "Cannot read development snapshot", error.to_string()))
        })?;
        let trace = self.0.cells.trace.borrow();
        Ok(serde_json::json!({
            "tools":self.0.cells.debug_tools.borrow().describe(),
            "observation":{"project":self.0.config.name,"world":snapshot,"observation_digest":digest,"save_payload":self.0.save_payload()},
            "performance":self.0.performance_report(),
            "logs":trace.iter().rev().take(200).rev().collect::<Vec<_>>(),
        }))
    }
}

/// A developer tool that could not run, or stopped halfway.
fn tool_failed(error: mlua::Error, started: bool) -> Box<Diagnostic> {
    let aftermath = match started {
        true => "The callback had started and may have changed game state; inspect a fresh snapshot before retrying",
        false => "No callback ran, so nothing changed",
    };
    let mut diagnostic = Diagnostic::error("DEBUG_INVOKE_FAILED", "Developer tool invocation failed", format!("{error}. {aftermath}."));
    diagnostic.facts = serde_json::json!({"callback_started": started});
    Box::new(diagnostic)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn runtime() -> EngineRuntime {
        EngineRuntime::load_source("tools","main.luau",r#"
local Game={}
function Game.start(api)
 assert(api.debug.enabled)
 api.debug.registerTab({id="qa",label="QA"})
 api.debug.register({id="qa.label",tab="qa",kind="label",text="ready"})
 api.debug.register({id="qa.button",tab="qa",kind="button",label="Run"},function()
  api.debug.set("qa.label","done")
  api.observation.set("invoked",true)
 end)
 api.debug.register({id="qa.flag",tab="qa",kind="checkbox",label="Flag",checked=false},function(value) api.observation.set("flag",value) end)
end
function Game.update() end
return Game
"#,None).unwrap()
    }
    #[test]
    fn controls_are_inspectable_and_callbacks_are_explicit_between_ticks() {
        let mut r = runtime();
        let before = r.observe();
        let data = r.preview_request(PreviewRequest::Snapshot {}).unwrap();
        assert_eq!(observation_digest(&before).unwrap(), data["observation"]["observation_digest"]);
        let revision = data["tools"]["revision"].as_u64().unwrap();
        assert!(r.preview_request(PreviewRequest::Invoke { id: "qa.button".into(), revision: revision + 1, value: None }).is_err());
        assert!(r.preview_request(PreviewRequest::Invoke { id: "qa.flag".into(), revision, value: None }).is_err());
        assert!(r.preview_request(PreviewRequest::Invoke { id: "qa.label".into(), revision, value: None }).is_err());
        assert!(!r.observe().observations.contains_key("invoked"));
        let result = r.preview_request(PreviewRequest::Invoke { id: "qa.button".into(), revision, value: None }).unwrap();
        assert_eq!(result["observation"]["world"]["observations"]["invoked"], true);
        assert_eq!(r.observe().frame, before.frame);
        r.preview_request(PreviewRequest::Invoke { id: "qa.flag".into(), revision, value: Some(true) }).unwrap();
        assert_eq!(r.observe().observations["flag"], true);
    }
    #[test]
    fn malformed_definitions_and_requests_fail_closed() {
        assert!(serde_json::from_str::<PreviewRequest>(r#"{"method":"snapshot","typo":1}"#).is_err());
        assert!(serde_json::from_str::<DebugControl>(r#"{"kind":"button","id":"x","tab":"qa","label":"X","typo":1}"#).is_err());
        let mut tools = DebugTools::default();
        tools.tab(DebugTab { id: "qa".into(), label: "QA".into() }).unwrap();
        assert!(tools.tab(DebugTab { id: "qa".into(), label: "duplicate".into() }).is_err());
        assert!(tools.register(DebugControl::Button { id: "x".into(), tab: "qa".into(), label: "X".into() }, None).is_err());
    }
}
