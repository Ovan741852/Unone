use super::{ApiState, Lua, Table, Value};
use std::rc::Rc;
fn error(message: &str) -> mlua::Error {
    mlua::Error::RuntimeError(format!("PROJECTED_INVALID: {message}"))
}
fn text(v: Value) -> mlua::Result<String> {
    match v {
        Value::String(s) => Ok(s.to_str()?.to_owned()),
        _ => Err(error("string required")),
    }
}
fn boolean(t: &Table, k: &str) -> mlua::Result<bool> {
    match t.get::<Value>(k)? {
        Value::Nil => Ok(true),
        Value::Boolean(b) => Ok(b),
        _ => Err(error("boolean required")),
    }
}
/// An optional string field naming one of `choices`; absent, it is `default`.
fn choice<T: Copy>(t: &Table, k: &str, default: T, choices: &[(&str, T)], message: &str) -> mlua::Result<T> {
    match t.get::<Value>(k)? {
        Value::Nil => Ok(default),
        v => {
            let name = text(v)?;
            choices.iter().find(|(choice, _)| *choice == name).map(|(_, value)| *value).ok_or_else(|| error(message))
        }
    }
}
fn check_fields(t: &Table) -> mlua::Result<()> {
    for pair in t.clone().pairs::<Value, Value>() {
        let (key, _) = pair?;
        let key = text(key)?;
        if ![
            "texture", "vertices", "indices", "order", "depth_test", "depth_write", "scissor", "color_mode", "filter", "sampling_space",
            "address_mode", "alpha_cutoff", "alpha_compare", "blend",
        ]
        .contains(&key.as_str())
        {
            return Err(error("unknown field"));
        }
    }
    Ok(())
}
fn order(t: &Table) -> mlua::Result<i32> {
    match t.get::<Value>("order")? {
        Value::Nil => Ok(0),
        Value::Integer(n) if (-32768..=32767).contains(&n) => Ok(n as i32),
        Value::Number(n) if n.is_finite() && n.fract() == 0. && (-32768.0..=32767.0).contains(&n) => Ok(n as i32),
        _ => Err(error("bounded integer order required")),
    }
}
fn scissor(t: &Table, view: crate::projected::DesignView) -> mlua::Result<Option<crate::ProjectedScissor>> {
    match t.get::<Value>("scissor")? {
        Value::Nil => Ok(None),
        value => {
            let value = crate::lua::value::lua_value_to_json(value).map_err(mlua::Error::RuntimeError)?;
            let scissor = serde_json::from_value::<crate::ProjectedScissor>(value)
                .map_err(|_| error("exact scissor{x,y,width,height} integers required"))?;
            scissor.validate().map_err(mlua::Error::RuntimeError)?;
            Ok(Some(view.physical_scissor(scissor)))
        }
    }
}
/// How a batch samples, tests and blends its texture: the material fields, decoded in field order.
struct Material {
    color_mode: crate::ProjectedColorMode,
    filter: crate::ProjectedFilter,
    sampling_space: crate::ProjectedSamplingSpace,
    address_mode: crate::ProjectedAddressMode,
    alpha_cutoff: f32,
    alpha_compare: crate::ProjectedAlphaCompare,
    blend: crate::ProjectedBlend,
}
impl Material {
    fn decode(t: &Table) -> mlua::Result<Self> {
        use crate::{ProjectedAddressMode as Address, ProjectedAlphaCompare as Compare, ProjectedBlend as Blend};
        use crate::{ProjectedColorMode as Color, ProjectedFilter as Filter, ProjectedSamplingSpace as Space};
        let color_mode = [("linear", Color::Linear), ("encoded", Color::Encoded)];
        let color_mode = choice(t, "color_mode", Color::Linear, &color_mode, "color_mode linear or encoded required")?;
        let filter = [("nearest", Filter::Nearest), ("linear", Filter::Linear)];
        let filter = choice(t, "filter", Filter::Nearest, &filter, "filter nearest or linear required")?;
        let space = [("linear", Space::Linear), ("encoded", Space::Encoded)];
        let sampling_space = choice(t, "sampling_space", Space::Linear, &space, "sampling_space linear or encoded required")?;
        let address = [("clamp", Address::Clamp), ("repeat", Address::Repeat)];
        let address_mode = choice(t, "address_mode", Address::Clamp, &address, "address_mode clamp or repeat required")?;
        let alpha_cutoff = match t.get::<Value>("alpha_cutoff")? {
            Value::Nil => 0.05,
            Value::Number(n) if n.is_finite() && (0.0..=1.0).contains(&n) => n as f32,
            Value::Integer(n) if (0..=1).contains(&n) => n as f32,
            _ => return Err(error("finite alpha_cutoff in0..1 required")),
        };
        let compare = [("greater_equal", Compare::GreaterEqual), ("greater", Compare::Greater)];
        let alpha_compare = choice(t, "alpha_compare", Compare::GreaterEqual, &compare, "alpha_compare greater_equal or greater required")?;
        let blend = [("opaque", Blend::Opaque), ("source_over", Blend::SourceOver), ("add", Blend::Add)];
        let blend = choice(t, "blend", Blend::Opaque, &blend, "blend opaque, source_over or add required")?;
        Ok(Material { color_mode, filter, sampling_space, address_mode, alpha_cutoff, alpha_compare, blend })
    }
    fn apply(self, batch: crate::ProjectedBatch) -> Result<crate::ProjectedBatch, String> {
        batch
            .with_material(self.color_mode, self.filter, self.alpha_cutoff)
            .map(|batch| {
                batch.with_sampling_space(self.sampling_space).with_address_mode(self.address_mode).with_alpha_compare(self.alpha_compare)
            })
            .and_then(|batch| batch.with_blend(self.blend))
    }
}
// view: what the game's pixels are (display.pixels): its scissor is in those pixels and becomes physical here.
fn decode(t: Table, view: crate::projected::DesignView) -> mlua::Result<crate::ProjectedBatch> {
    check_fields(&t)?;
    let order = order(&t)?;
    let vertices = t.get::<mlua::Buffer>("vertices")?;
    let indices = t.get::<mlua::Buffer>("indices")?;
    if vertices.len() > 40 * crate::projected::MAX_PROJECTED_VERTICES || indices.len() > 4 * crate::projected::MAX_PROJECTED_INDICES {
        return Err(error("packed geometry budget exceeded"));
    }
    let scissor = scissor(&t, view)?;
    let material = Material::decode(&t)?;
    crate::ProjectedBatch::new(
        text(t.get("texture")?)?,
        vertices.to_vec(),
        indices.to_vec(),
        order,
        boolean(&t, "depth_test")?,
        boolean(&t, "depth_write")?,
    )
    .and_then(|batch| batch.with_scissor(scissor))
    .and_then(|batch| material.apply(batch))
    .map_err(mlua::Error::RuntimeError)
}
pub(super) fn bind(lua: &Lua, state: &ApiState) -> mlua::Result<Table> {
    let api = lua.create_table()?;
    let world = Rc::clone(&state.world);
    super::projected_frame::install(lua, state, &api)?;
    // set, remove, setFrame and setWorldVisible change the world, so they refuse inside renderItem.
    let view = Rc::clone(&state.pure_view);
    api.set(
        "set",
        lua.create_function(move |_, (id, t): (Value, Table)| {
            super::ensure_not_view(&view, "projected.set")?;
            let view = world.borrow().projection.design_view();
            let batch = decode(t, view)?;
            world.borrow_mut().projection.set_batch(text(id)?, batch).map_err(mlua::Error::RuntimeError)
        })?,
    )?;
    let (world, view) = (Rc::clone(&state.world), Rc::clone(&state.pure_view));
    api.set(
        "remove",
        lua.create_function(move |_, id: Value| {
            super::ensure_not_view(&view, "projected.remove")?;
            world.borrow_mut().projection.remove_batch(&text(id)?).map_err(mlua::Error::RuntimeError)
        })?,
    )?;
    let world = Rc::clone(&state.world);
    api.set(
        "getViewport",
        lua.create_function(move |lua, ()| {
            // In design pixels (display.pixels "design") the design size scaled to fit; scale: physical pixels per pixel.
            let world = world.borrow();
            let v = world.projection.design_view();
            let t = lua.create_table()?;
            t.set("width", v.width)?;
            t.set("height", v.height)?;
            t.set("aspect", f64::from(v.width) / f64::from(v.height))?;
            t.set("scale", v.scale)?;
            t.set("revision", world.projection.viewport_revision())?;
            Ok(t)
        })?,
    )?;
    let (world, view) = (Rc::clone(&state.world), Rc::clone(&state.pure_view));
    api.set(
        "setWorldVisible",
        lua.create_function(move |_, value: Value| {
            super::ensure_not_view(&view, "projected.setWorldVisible")?;
            let Value::Boolean(b) = value else {
                return Err(error("boolean required"));
            };
            world.borrow_mut().projection.show_world(b);
            Ok(())
        })?,
    )?;
    Ok(api)
}
