//! `api.render`: adjust the passes the project declared in render_pipeline.
use super::namespace::{Arg, Fields, Namespace, Ungated};
use super::{Lua, Table};
use crate::{RenderParam, RenderPass};
use mlua::{IntoLua, Value};
use std::collections::BTreeMap;

pub(super) fn render(ns: &Namespace<'_, Ungated>) -> mlua::Result<()> {
    ns.change("setPass", |sim, (id, PassChange { enabled, params }): (String, PassChange)| {
        let mut world = sim.world_mut();
        let Some(pipeline) = world.render_pipeline.as_mut() else {
            return Err(mlua::Error::RuntimeError(
                "RENDER_PIPELINE_UNDECLARED: declare render_pipeline in project.unone.json before adjusting passes".into(),
            ));
        };
        pipeline.set_pass(&id, enabled, params).map_err(mlua::Error::RuntimeError)
    })?;
    ns.read("getPass", |sim, id: String| {
        let world = sim.world();
        let pass = world
            .render_pipeline
            .as_ref()
            .and_then(|pipeline| pipeline.passes.iter().find(|pass| pass.id == id))
            .ok_or_else(|| mlua::Error::RuntimeError(format!("RENDER_PASS_UNKNOWN: no pass '{id}' is declared")))?;
        Ok(Pass(pass.clone()))
    })
}

/// The change table of `setPass`: `enabled`, then each of `params`.
struct PassChange {
    enabled: Option<bool>,
    params: BTreeMap<String, RenderParam>,
}

impl Arg for PassChange {
    type Raw = Table;
    fn decode(change: Table) -> mlua::Result<Self> {
        let change = Fields::checked(change, &["enabled", "params"], "render.setPass change")?;
        let enabled: Option<bool> = change.get("enabled")?;
        let mut params = BTreeMap::new();
        if let Some(table) = change.get::<Option<Table>>("params")? {
            for pair in table.pairs::<String, Value>() {
                let (key, value) = pair?;
                let value = match value {
                    Value::Boolean(value) => RenderParam::Bool(value),
                    Value::Integer(value) => RenderParam::Number(value as f64),
                    Value::Number(value) => RenderParam::Number(value),
                    Value::String(value) => RenderParam::Text(value.to_str()?.to_string()),
                    other => {
                        return Err(mlua::Error::RuntimeError(format!(
                            "RENDER_PIPELINE_INVALID: param '{key}' must be a number, boolean or string, got {}",
                            other.type_name()
                        )));
                    }
                };
                params.insert(key, value);
            }
        }
        Ok(PassChange { enabled, params })
    }
}

/// What `getPass` returns: id, kind, enabled, then params by name.
struct Pass(RenderPass);

impl IntoLua for Pass {
    fn into_lua(self, lua: &Lua) -> mlua::Result<Value> {
        let pass = self.0;
        let result = lua.create_table()?;
        result.set("id", pass.id.as_str())?;
        result.set("kind", pass.kind.as_str())?;
        result.set("enabled", pass.enabled)?;
        let params = lua.create_table()?;
        for (key, value) in &pass.params {
            match value {
                RenderParam::Bool(value) => params.set(key.as_str(), *value)?,
                RenderParam::Number(value) => params.set(key.as_str(), *value)?,
                RenderParam::Text(value) => params.set(key.as_str(), value.as_str())?,
            }
        }
        result.set("params", params)?;
        Ok(Value::Table(result))
    }
}
