//! `api.ui`. Not registered through the namespace API yet: every function
//! here is on its UNMIGRATED list.
#[cfg(feature = "phase-profile")]
use super::super::profiling::phases::{self, Phase};
use super::super::ui_viewport::UiViewportState;
use super::{ApiState, Lua, Table, Value};
use crate::error_policy::ErrorState;
use crate::lua::value::{UiConversionCache, json_to_lua, lua_value_to_json};
use crate::ui::{ReuseCounts, UiPublishError, UiReuse, UiTree};
use crate::world::World;
use std::cell::{Cell, RefCell};
use std::{rc::Rc, sync::Arc};

pub(super) fn bind(lua: &Lua, state: &ApiState) -> mlua::Result<Table> {
    let ui_api = lua.create_table()?;
    ui_api.set("imageBatch", image_batch(lua, state)?)?;
    super::ui_cursor::install(lua, state, &ui_api)?;
    viewport_functions(lua, state, &ui_api)?;
    ui_api.set("inspect", inspect(lua, state)?)?;
    ui_api.set("setRoot", Publisher::new(state).into_function(lua)?)?;
    let helpers = scroll_helpers(lua, state, &ui_api)?;
    ui_api.set("components", components(lua, state, helpers)?)?;
    ui_api.set("skeleton", skeleton(lua, state)?)?;
    Ok(ui_api)
}

/// `api.ui.imageBatch`: define and remove the image batch resources UI nodes
/// draw from. Neither runs inside a UI view (renderItem).
fn image_batch(lua: &Lua, state: &ApiState) -> mlua::Result<Table> {
    let resources = lua.create_table()?;
    let define_world = Rc::clone(&state.world);
    let define_ui = Rc::clone(&state.ui);
    let define_pure = Rc::clone(&state.pure_view);
    resources.set(
        "define",
        lua.create_function(move |_lua, (id, value): (String, Value)| {
            if define_pure.get() > 0 {
                return Err(mlua::Error::RuntimeError(
                    "UI_PURE_VIEW: image batch resources cannot be defined inside renderItem; define them in Game.start/update".into(),
                ));
            }
            #[cfg(feature = "phase-profile")]
            let value = phases::measure(_lua, Phase::ImageBatchConvert, || lua_value_to_json(value));
            #[cfg(not(feature = "phase-profile"))]
            let value = lua_value_to_json(value);
            let value = value.map_err(mlua::Error::RuntimeError)?;
            let admit = || {
                let definition = serde_json::from_value::<crate::UiImageBatchDefinition>(value)
                    .map_err(|e| mlua::Error::RuntimeError(format!("UI_IMAGE_BATCH_DEFINITION: {e}")))?;
                define_world
                    .borrow_mut()
                    .ui_images
                    .define(id, definition, define_ui.borrow_mut().as_mut())
                    .map_err(mlua::Error::RuntimeError)
            };
            #[cfg(feature = "phase-profile")]
            {
                phases::measure(_lua, Phase::ImageBatchValidateCommit, admit)
            }
            #[cfg(not(feature = "phase-profile"))]
            {
                admit()
            }
        })?,
    )?;
    let remove_world = Rc::clone(&state.world);
    let remove_ui = Rc::clone(&state.ui);
    let remove_pure = Rc::clone(&state.pure_view);
    resources.set(
        "remove",
        lua.create_function(move |_lua, id: String| {
            if remove_pure.get() > 0 {
                return Err(mlua::Error::RuntimeError("UI_PURE_VIEW: image batch resources cannot be removed inside renderItem".into()));
            }
            let remove =
                || remove_world.borrow_mut().ui_images.remove(&id, remove_ui.borrow().as_deref()).map_err(mlua::Error::RuntimeError);
            #[cfg(feature = "phase-profile")]
            {
                phases::measure(_lua, Phase::ImageBatchRemove, remove)
            }
            #[cfg(not(feature = "phase-profile"))]
            {
                remove()
            }
        })?,
    )?;
    Ok(resources)
}

/// `api.ui.getViewport` and `api.ui.fitSafeArea`, which read the host's
/// viewport and its safe area.
fn viewport_functions(lua: &Lua, state: &ApiState, ui_api: &Table) -> mlua::Result<()> {
    let viewport_state = Rc::clone(&state.ui_viewport);
    ui_api.set(
        "getViewport",
        lua.create_function(move |lua, ()| {
            let v = *viewport_state.borrow();
            let rect = v.safe_rect();
            json_to_lua(
                lua,
                serde_json::json!({
                    "aspect":v.aspect(), "revision":v.revision(), "safeInsets":v.insets(), "safeRect":rect,
                    "safeBounds":{"left":rect.x, "top":v.insets().top, "width":rect.width, "height":rect.height}
                }),
            )
        })?,
    )?;
    let fit_viewport = Rc::clone(&state.ui_viewport);
    ui_api.set(
        "fitSafeArea",
        lua.create_function(move |lua, value: Value| {
            let json = lua_value_to_json(value).map_err(mlua::Error::RuntimeError)?;
            let rect: crate::UiRect =
                serde_json::from_value(json).map_err(|e| mlua::Error::RuntimeError(format!("UI_SAFE_RECT_INVALID: {e}")))?;
            if rect.width < 0.0 || rect.height < 0.0 {
                return Err(mlua::Error::RuntimeError("UI_SAFE_RECT_INVALID: width and height must be nonnegative".into()));
            }
            json_to_lua(lua, serde_json::json!(fit_viewport.borrow().fit(rect)))
        })?,
    )?;
    Ok(())
}

/// `api.ui.inspect`: the UI contract, the published tree's usage, and the
/// capacity rejections recorded so far.
fn inspect(lua: &Lua, state: &ApiState) -> mlua::Result<mlua::Function> {
    let inspect_state = Rc::clone(&state.ui);
    let inspect_errors = Rc::clone(&state.errors);
    lua.create_function(move |lua, ()| {
        let errors = inspect_errors.borrow();
        json_to_lua(
            lua,
            serde_json::json!({"contract": crate::ui::ui_contract(), "usage": inspect_state.borrow().as_deref().map(UiTree::usage),
            "rejections": errors.ui_rejections(), "last_rejection": errors.last_ui_rejection()}),
        )
    })
}

/// `api.ui.setRoot`, and what it keeps between calls. That lives in the
/// function's closure: checkpoints copy and restore the published tree, not
/// this, and a restored tree keeps its own stamp, so it matches `published`
/// only if it is the tree built from that root.
struct Publisher {
    ui: Rc<RefCell<Option<Arc<UiTree>>>>,
    // Publishing changes what the host shows, so it refuses inside renderItem.
    view: Rc<Cell<usize>>,
    viewport: Rc<RefCell<UiViewportState>>,
    world: Rc<RefCell<World>>,
    errors: Rc<RefCell<ErrorState>>,
    // The last immutable root and the publication stamp of the tree built from it.
    published: RefCell<Option<(Table, u64)>>,
    stamps: Cell<u64>,
    // Unchanged frozen subtrees (the UI package freezes its nodes) convert once.
    conversion: RefCell<UiConversionCache>,
    // ...and are checked once: a republish parses only the nodes that changed.
    reuse: RefCell<UiReuse>,
    // What each publication repeats of the one before, while measured.
    #[cfg(feature = "preview-tools")]
    churn: Rc<RefCell<super::super::ui_churn::UiChurn>>,
}

impl Publisher {
    fn new(state: &ApiState) -> Self {
        Self {
            ui: Rc::clone(&state.ui),
            view: Rc::clone(&state.pure_view),
            viewport: Rc::clone(&state.ui_viewport),
            world: Rc::clone(&state.world),
            errors: Rc::clone(&state.errors),
            published: RefCell::new(None),
            stamps: Cell::new(0_u64),
            conversion: RefCell::new(UiConversionCache::default()),
            reuse: RefCell::new(UiReuse::default()),
            #[cfg(feature = "preview-tools")]
            churn: Rc::clone(&state.ui_churn),
        }
    }

    // True when the tree is published. A capacity rejection (UI_NODE_LIMIT
    // and the other UiRejection::CODES) is recorded for api.ui.inspect();
    // it raises under the strict default, and returns false with the
    // previous screen still published under ui_capacity=keep_previous.
    fn into_function(self, lua: &Lua) -> mlua::Result<mlua::Function> {
        lua.create_function(move |lua, (value, immutable): (Value, Option<bool>)| -> mlua::Result<bool> {
            super::ensure_not_view(&self.view, "ui.setRoot")?;
            self.set_root(lua, value, immutable)
        })
    }

    fn set_root(&self, lua: &Lua, value: Value, immutable: Option<bool>) -> mlua::Result<bool> {
        let root = match (&value, immutable) {
            (Value::Table(table), Some(true)) => Some(table.clone()),
            _ => None,
        };
        if self.is_published(root.as_ref()) {
            #[cfg(feature = "preview-tools")]
            self.churn.borrow_mut().skipped();
            return Ok(true);
        }
        let (mut tree, _counts) = match self.reusing(lua, &value) {
            Some(built) => built,
            None => {
                let value = self.convert(lua, value)?;
                match self.validate(lua, value) {
                    Ok(tree) => (tree, None),
                    Err(error) => return self.refuse(error),
                }
            }
        };
        #[cfg(feature = "preview-tools")]
        {
            let mut churn = self.churn.borrow_mut();
            if churn.counting() {
                churn.publish(self.ui.borrow().as_deref(), &tree, _counts.map(|counts| (counts.parsed, counts.reused)));
            }
        }
        self.stamps.set(self.stamps.get() + 1);
        tree.publication = self.stamps.get();
        *self.published.borrow_mut() = root.map(|root| (root, self.stamps.get()));
        let commit = || {
            *self.ui.borrow_mut() = Some(Arc::new(tree));
        };
        #[cfg(feature = "phase-profile")]
        phases::measure(lua, Phase::UiCommitDrop, commit);
        #[cfg(not(feature = "phase-profile"))]
        commit();
        Ok(true)
    }

    // An immutable root (deeply frozen by the UI package, no live
    // virtual handle) that already built the committed tree for this
    // viewport is that tree: converting and validating it again would
    // rebuild it unchanged. Developer edits rebuild the tree without a
    // stamp; image batch definitions refresh it as a rebuild would.
    fn is_published(&self, root: Option<&Table>) -> bool {
        if let (Some(root), Some((last, stamp))) = (root, self.published.borrow().as_ref())
            && root.to_pointer() == last.to_pointer()
            && self
                .ui
                .borrow()
                .as_ref()
                .is_some_and(|tree| tree.publication == *stamp && tree.viewport_aspect == self.viewport.borrow().aspect())
        {
            return true;
        }
        false
    }

    // The tree built from the root with the subtrees the last tree built here
    // checked (`UiReuse`), when that can be proven to be the tree the full
    // conversion and check below build; None sends the root to them.
    fn reusing(&self, _lua: &Lua, value: &Value) -> Option<(UiTree, Option<ReuseCounts>)> {
        let Value::Table(root) = value else { return None };
        let aspect = self.viewport.borrow().aspect();
        let world = self.world.borrow();
        let resources = world.ui_images.all();
        let walk = || super::ui_source::ui_source(root, &self.reuse.borrow(), &mut self.conversion.borrow_mut(), aspect, resources);
        #[cfg(feature = "phase-profile")]
        let source = phases::measure(_lua, Phase::UiConvert, walk)?;
        #[cfg(not(feature = "phase-profile"))]
        let source = walk()?;
        let build = || self.reuse.borrow_mut().build(source, aspect, resources);
        #[cfg(feature = "phase-profile")]
        let (tree, counts) = phases::measure(_lua, Phase::UiValidate, build)?;
        #[cfg(not(feature = "phase-profile"))]
        let (tree, counts) = build()?;
        Some((tree, Some(counts)))
    }

    fn convert(&self, _lua: &Lua, value: Value) -> mlua::Result<serde_json::Value> {
        #[cfg(feature = "phase-profile")]
        let value =
            phases::measure(_lua, Phase::UiConvert, || crate::lua::value::ui_value_to_json(value, &mut self.conversion.borrow_mut()));
        #[cfg(not(feature = "phase-profile"))]
        let value = crate::lua::value::ui_value_to_json(value, &mut self.conversion.borrow_mut());
        value.map_err(mlua::Error::RuntimeError)
    }

    // Anchored nodes resolve against the host's real viewport, so the
    // same declaration lands in the same corner on any screen shape.
    fn validate(&self, _lua: &Lua, value: serde_json::Value) -> Result<UiTree, UiPublishError> {
        let parse = || {
            if self.errors.borrow().mends_ui() {
                let world = self.world.borrow();
                let (tree, repairs) = UiTree::mended_from_json(value, self.viewport.borrow().aspect(), world.ui_images.all())?;
                self.errors.borrow_mut().mended_ui(world.clock.first_shown(), repairs);
                return Ok(tree);
            }
            UiTree::try_from_json_for_viewport_with_resources(value, self.viewport.borrow().aspect(), self.world.borrow().ui_images.all())
        };
        #[cfg(feature = "phase-profile")]
        {
            phases::measure(_lua, Phase::UiValidate, parse)
        }
        #[cfg(not(feature = "phase-profile"))]
        {
            parse()
        }
    }

    fn refuse(&self, error: UiPublishError) -> mlua::Result<bool> {
        match error {
            UiPublishError::Rejected(mut rejection) => {
                // The frame whose snapshot would have carried this tree.
                rejection.frame = Some(self.world.borrow().clock.first_shown());
                let message = rejection.message.clone();
                if self.errors.borrow_mut().reject_ui(*rejection) {
                    return Ok(false);
                }
                Err(mlua::Error::RuntimeError(message))
            }
            // The placement hint below would only mislead here.
            UiPublishError::Invalid(error) if error.starts_with("UI_SCREEN_EMPTY") => Err(mlua::Error::RuntimeError(error)),
            // Name the vocabulary this build accepts. A host binary that is
            // older than the CLI fails here, and without this the message sends
            // the author to debug their game instead of their toolchain.
            UiPublishError::Invalid(error) => Err(mlua::Error::RuntimeError(format!(
                "{error} — this engine build accepts node placement as rect{{x,y,width,height}} or anchor+size (anchors: top_left, top, top_right, left, center, right, bottom_left, bottom, bottom_right); the design space is 0..100 on both axes with y pointing up"
            ))),
        }
    }
}

/// The scroll views and virtual lists of scroll.luau, its `setRoot` in place
/// of the native one it wraps, and its `request` as `_materialize`. Item views
/// run through `pure`, inside which simulation changes refuse.
fn scroll_helpers(lua: &Lua, state: &ApiState, ui_api: &Table) -> mlua::Result<Table> {
    let pure_depth = Rc::clone(&state.pure_view);
    let pure = lua.create_function(move |_, (callback, args): (mlua::Function, mlua::Variadic<Value>)| {
        let old = pure_depth.get();
        pure_depth.set(old + 1);
        let result = callback.call::<mlua::MultiValue>(args);
        pure_depth.set(old);
        result
    })?;
    let helpers: Table =
        lua.load(include_str!("scroll.luau")).set_name("@engine/ui-scroll").call((ui_api.get::<mlua::Function>("setRoot")?, pure))?;
    for name in ["scrollView", "virtualList", "virtualGrid", "setRoot"] {
        ui_api.set(name, helpers.get::<mlua::Function>(name)?)?;
    }
    ui_api.set("_materialize", helpers.get::<mlua::Function>("request")?)?;
    Ok(helpers)
}

/// `api.ui.skeleton`: the bundled @unone/skeleton package. It only computes
/// quads, so it may also run inside a UI view.
fn skeleton(lua: &Lua, state: &ApiState) -> mlua::Result<Table> {
    let info = crate::runtime_packages::skeleton_info();
    let declared = state.runtime_packages.get("@unone/skeleton").is_some_and(|version| info["version"].as_str() == Some(version.as_str()));
    lua.load(crate::runtime_packages::skeleton_source()).set_name("@packages/unone-skeleton").call((json_to_lua(lua, info)?, declared))
}

/// `api.ui.components`: the bundled @unone/ui package, told whether the
/// project declares this version, built on the scroll helpers.
fn components(lua: &Lua, state: &ApiState, helpers: Table) -> mlua::Result<Table> {
    let package_info = crate::runtime_packages::ui_components_info();
    let declared =
        state.runtime_packages.get("@unone/ui").is_some_and(|version| package_info["version"].as_str() == Some(version.as_str()));
    lua.load(crate::runtime_packages::ui_components_source()).set_name("@packages/unone-ui").call((
        json_to_lua(lua, package_info)?,
        declared,
        helpers.get::<mlua::Function>("isManagedNode")?,
        helpers,
    ))
}
