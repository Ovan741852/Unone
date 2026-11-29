use super::super::TraceEvent;
use super::value::{json_to_lua, lua_value_to_json, observation_value_to_json, observation_array, portable_value_to_json};
use super::{ApiState, Lua, Table, Value};
use crate::ui::{UiPublishError, UiTree};
use std::{rc::Rc, sync::Arc};
#[cfg(feature = "phase-profile")]
use super::super::phase_profile::{self, Phase};

pub(super) fn observation(lua: &Lua, state: &ApiState) -> mlua::Result<Table> {
    let observations = Rc::clone(&state.observations);
    let observation_api = lua.create_table()?;
    observation_api.set("array", lua.create_function(observation_array)?)?;
    observation_api.set(
        "wanted",
        lua.create_function(|_, key: Option<String>| Ok(crate::observation_scope::wanted(key.as_deref())))?,
    )?;
    let array_observations = Rc::clone(&observations);
    let view = Rc::clone(&state.pure_view);
    observation_api.set(
        "setArray",
        lua.create_function(move |lua, (key, values): (String, Option<Table>)| {
            super::ensure_not_view(&view, "observation.setArray")?;
            if key.trim().is_empty() {
                return Err(mlua::Error::RuntimeError(
                    "observation key must not be empty".to_string(),
                ));
            }
            let values = observation_array(lua, values)?;
            let value = observation_value_to_json(lua, Value::Table(values))
                .map_err(mlua::Error::RuntimeError)?;
            array_observations.borrow_mut().set(key, value);
            Ok(())
        })?,
    )?;
    let observation_state = Rc::clone(&observations);
    let view = Rc::clone(&state.pure_view);
    observation_api.set(
        "set",
        lua.create_function(move |lua, (key, value): (String, Value)| {
            super::ensure_not_view(&view, "observation.set")?;
            if key.trim().is_empty() {
                return Err(mlua::Error::RuntimeError(
                    "observation key must not be empty".to_string(),
                ));
            }
            let value = observation_value_to_json(lua, value).map_err(mlua::Error::RuntimeError)?;
            observation_state.borrow_mut().set(key, value);
            Ok(())
        })?,
    )?;
    Ok(observation_api)
}

#[cfg(feature = "ui")]
pub(super) fn ui(lua: &Lua, state: &ApiState) -> mlua::Result<Table> {
    let ui = Rc::clone(&state.ui);
    let viewport = Rc::clone(&state.ui_viewport);
    let ui_api = lua.create_table()?;
    let pure_depth=Rc::clone(&state.pure_view);
    let resources=lua.create_table()?;
    let define_world=Rc::clone(&state.world);
    let define_ui=Rc::clone(&ui);
    let define_pure=Rc::clone(&pure_depth);
    resources.set("define",lua.create_function(move |_lua,(id,value):(String,Value)| {
        if define_pure.get()>0 { return Err(mlua::Error::RuntimeError("UI_PURE_VIEW: image batch resources cannot be defined inside renderItem; define them in Game.start/update".into())); }
        #[cfg(feature = "phase-profile")]
        let value=phase_profile::measure(_lua,Phase::ImageBatchConvert,||lua_value_to_json(value));
        #[cfg(not(feature = "phase-profile"))]
        let value=lua_value_to_json(value);
        let value=value.map_err(mlua::Error::RuntimeError)?;
        let admit=|| {
            let definition=serde_json::from_value::<crate::UiImageBatchDefinition>(value)
                .map_err(|e|mlua::Error::RuntimeError(format!("UI_IMAGE_BATCH_DEFINITION: {e}")))?;
            define_world.borrow_mut().define_ui_image_batch(id,definition,define_ui.borrow_mut().as_mut())
                .map_err(mlua::Error::RuntimeError)
        };
        #[cfg(feature = "phase-profile")]
        { phase_profile::measure(_lua,Phase::ImageBatchValidateCommit,admit) }
        #[cfg(not(feature = "phase-profile"))]
        { admit() }
    })?)?;
    let remove_world=Rc::clone(&state.world);
    let remove_ui=Rc::clone(&ui);
    let remove_pure=Rc::clone(&pure_depth);
    resources.set("remove",lua.create_function(move |_lua,id:String| {
        if remove_pure.get()>0 { return Err(mlua::Error::RuntimeError("UI_PURE_VIEW: image batch resources cannot be removed inside renderItem".into())); }
        let remove=|| remove_world.borrow_mut().remove_ui_image_batch(&id,remove_ui.borrow().as_deref()).map_err(mlua::Error::RuntimeError);
        #[cfg(feature = "phase-profile")]
        { phase_profile::measure(_lua,Phase::ImageBatchRemove,remove) }
        #[cfg(not(feature = "phase-profile"))]
        { remove() }
    })?)?;
    ui_api.set("imageBatch",resources)?;
    super::ui_cursor::install(lua,state,&ui_api)?;
    let viewport_state = Rc::clone(&viewport);
    ui_api.set("getViewport", lua.create_function(move |lua, ()| {
        let v = *viewport_state.borrow();
        let rect = v.safe_rect();
        json_to_lua(lua, serde_json::json!({
            "aspect":v.aspect, "revision":v.revision, "safeInsets":v.insets, "safeRect":rect,
            "safeBounds":{"left":rect.x, "top":v.insets.top, "width":rect.width, "height":rect.height}
        }))
    })?)?;
    let fit_viewport = Rc::clone(&viewport);
    ui_api.set("fitSafeArea", lua.create_function(move |lua, value: Value| {
        let json = lua_value_to_json(value).map_err(mlua::Error::RuntimeError)?;
        let rect: crate::UiRect = serde_json::from_value(json)
            .map_err(|e| mlua::Error::RuntimeError(format!("UI_SAFE_RECT_INVALID: {e}")))?;
        if rect.width < 0.0 || rect.height < 0.0 {
            return Err(mlua::Error::RuntimeError("UI_SAFE_RECT_INVALID: width and height must be nonnegative".into()));
        }
        json_to_lua(lua, serde_json::json!(fit_viewport.borrow().fit(rect)))
    })?)?;
    let ui_state = Rc::clone(&ui);
    let inspect_state = Rc::clone(&ui);
    let inspect_errors = Rc::clone(&state.errors);
    ui_api.set("inspect", lua.create_function(move |lua, ()| {
        let errors = inspect_errors.borrow();
        json_to_lua(lua, serde_json::json!({"contract": crate::ui::ui_contract(), "usage": inspect_state.borrow().as_deref().map(UiTree::usage),
            "rejections": errors.ui_rejections, "last_rejection": errors.last_ui_rejection}))
    })?)?;
    let ui_viewport = viewport;
    let resource_world=Rc::clone(&state.world);
    let publish_errors = Rc::clone(&state.errors);
    // The last immutable root and the publication stamp of the tree built from it.
    let published: std::cell::RefCell<Option<(Table, u64)>> = std::cell::RefCell::new(None);
    let stamps = std::cell::Cell::new(0_u64);
    // Unchanged frozen subtrees (the UI package freezes its nodes) convert once.
    let conversion = std::cell::RefCell::new(super::value::UiConversionCache::default());
    ui_api.set(
        "setRoot",
        // True when the tree is published. A capacity rejection (UI_NODE_LIMIT
        // and the other UiRejection::CODES) is recorded for api.ui.inspect();
        // it raises under the strict default, and returns false with the
        // previous screen still published under ui_capacity=keep_previous.
        lua.create_function(move |_lua, (value, immutable): (Value, Option<bool>)| -> mlua::Result<bool> {
            // An immutable root (deeply frozen by the UI package, no live
            // virtual handle) that already built the committed tree for this
            // viewport is that tree: converting and validating it again would
            // rebuild it unchanged. Developer edits rebuild the tree without a
            // stamp; image batch definitions refresh it as a rebuild would.
            let root = match (&value, immutable) { (Value::Table(table), Some(true)) => Some(table.clone()), _ => None };
            if let (Some(root), Some((last, stamp))) = (&root, published.borrow().as_ref()) {
                if root.to_pointer() == last.to_pointer() && ui_state.borrow().as_ref()
                    .is_some_and(|tree| tree.publication == *stamp && tree.viewport_aspect == ui_viewport.borrow().aspect) {
                    return Ok(true);
                }
            }
            #[cfg(feature = "phase-profile")]
            let value=phase_profile::measure(_lua,Phase::UiConvert,||super::value::ui_value_to_json(value,&mut conversion.borrow_mut()));
            #[cfg(not(feature = "phase-profile"))]
            let value=super::value::ui_value_to_json(value,&mut conversion.borrow_mut());
            let value = value.map_err(mlua::Error::RuntimeError)?;
            // Anchored nodes resolve against the host's real viewport, so the
            // same declaration lands in the same corner on any screen shape.
            // Name the vocabulary this build accepts. A host binary that is
            // older than the CLI fails here, and without this the message sends
            // the author to debug their game instead of their toolchain.
            let parse=|| UiTree::try_from_json_for_viewport_with_resources(value, ui_viewport.borrow().aspect,&resource_world.borrow().ui_image_batches);
            #[cfg(feature = "phase-profile")]
            let parsed=phase_profile::measure(_lua,Phase::UiValidate,parse);
            #[cfg(not(feature = "phase-profile"))]
            let parsed=parse();
            let mut tree = match parsed {
                Ok(tree) => tree,
                Err(UiPublishError::Rejected(mut rejection)) => {
                    // The frame whose snapshot would have carried this tree.
                    rejection.frame = Some({ let world = resource_world.borrow(); world.frame + u64::from(world.ticking) });
                    let message = rejection.message.clone();
                    if publish_errors.borrow_mut().reject_ui(rejection) { return Ok(false); }
                    return Err(mlua::Error::RuntimeError(message));
                }
                // The placement hint below would only mislead here.
                Err(UiPublishError::Invalid(error)) if error.starts_with("UI_SCREEN_EMPTY") =>
                    return Err(mlua::Error::RuntimeError(error)),
                Err(UiPublishError::Invalid(error)) => return Err(mlua::Error::RuntimeError(format!(
                    "{error} — this engine build accepts node placement as                          rect{{x,y,width,height}} or anchor+size (anchors: top_left, top,                          top_right, left, center, right, bottom_left, bottom, bottom_right);                          the design space is 0..100 on both axes with y pointing up"
                ))),
            };
            stamps.set(stamps.get() + 1);
            tree.publication = stamps.get();
            *published.borrow_mut() = root.map(|root| (root, stamps.get()));
            let commit=|| { *ui_state.borrow_mut() = Some(Arc::new(tree)); };
            #[cfg(feature = "phase-profile")]
            phase_profile::measure(_lua,Phase::UiCommitDrop,commit);
            #[cfg(not(feature = "phase-profile"))]
            commit();
            Ok(true)
        })?,
    )?;
    let pure=lua.create_function(move |_,(callback,args):(mlua::Function,mlua::Variadic<Value>)| {
        let old=pure_depth.get();
        pure_depth.set(old+1);
        let result=callback.call::<mlua::MultiValue>(args);
        pure_depth.set(old);
        result
    })?;
    let helpers: Table = lua.load(include_str!("scroll.luau")).set_name("@engine/ui-scroll")
        .call((ui_api.get::<mlua::Function>("setRoot")?,pure))?;
    for name in ["scrollView", "virtualList", "virtualGrid", "setRoot"] {
        ui_api.set(name, helpers.get::<mlua::Function>(name)?)?;
    }
    ui_api.set("_materialize", helpers.get::<mlua::Function>("request")?)?;
    let package_info = crate::runtime_packages::ui_components_info();
    let declared = state.runtime_packages.get("@unone/ui")
        .is_some_and(|version| package_info["version"].as_str() == Some(version.as_str()));
    let components: Table = lua.load(crate::runtime_packages::ui_components_source())
        .set_name("@packages/unone-ui")
        .call((json_to_lua(lua, package_info)?, declared,
            helpers.get::<mlua::Function>("isManagedNode")?, helpers))?;
    ui_api.set("components", components)?;
    Ok(ui_api)
}

#[cfg(feature = "save")]
pub(super) fn save(lua: &Lua, state: &ApiState) -> mlua::Result<Table> {
    let save_payload = Rc::clone(&state.save_payload);
    let save_api = lua.create_table()?;
    let save_state = Rc::clone(&save_payload);
    let view = Rc::clone(&state.pure_view);
    save_api.set(
        "set",
        lua.create_function(move |lua, value: Value| {
            super::ensure_not_view(&view, "save.set")?;
            let value = portable_value_to_json(lua, value).map_err(mlua::Error::RuntimeError)?;
            save_state.borrow_mut().replace(Some(value));
            Ok(())
        })?,
    )?;
    let save_state = Rc::clone(&save_payload);
    save_api.set(
        "get",
        lua.create_function(move |lua, ()| {
            let Some(value) = save_state.borrow().owned() else {
                return Ok(Value::Nil);
            };
            json_to_lua(lua, value)
        })?,
    )?;
    Ok(save_api)
}

pub(super) fn log(lua: &Lua, state: &ApiState, api: &Table) -> mlua::Result<()> {
    let trace = Rc::clone(&state.trace);
    let world = Rc::clone(&state.world);
    let log_trace = Rc::clone(&trace);
    let log_world = Rc::clone(&world);
    api.set(
        "log",
        lua.create_function(move |_, message: String| {
            if message.len() > 8192 {
                return Err(mlua::Error::RuntimeError(
                    "LOG_MESSAGE_LIMIT: maximum 8192 UTF-8 bytes".into(),
                ));
            }
            let mut trace = log_trace.borrow_mut();
            if trace.len() >= 512 {
                trace.remove(0);
            }
            trace.push(TraceEvent {
                frame: log_world.borrow().frame,
                event: "script_log".to_string(),
                details: serde_json::json!({"message": message}),
            });
            Ok(())
        })?,
    )?;
    Ok(())
}
