//! `ui.setRoot` reuses the subtrees an earlier publication checked, and still
//! commits exactly the tree the full conversion and check build from the same
//! input, or refuses it with the same error.
use std::sync::Arc;

use mlua::{Function, Table, Value};

use super::EngineRuntime;
use crate::{lua::value::lua_value_to_json, ui::UiTree};

/// Frozen nodes built the way the UI package builds them: a node built the
/// same way again is the same table.
const KIT: &str = r#"
local F = table.freeze
local K = {}
function K.rect(x, y, w, h) return F({x=x, y=y, width=w or 10, height=h or 5}) end
function K.text(id, text, x) return F({kind='text', id=id, text=text or id, rect=K.rect(x or 1, 2)}) end
function K.button(id) return F({kind='button', id=id, text=id, action='Go', rect=K.rect(1, 2)}) end
function K.anchored(id) return F({kind='text', id=id, text=id, anchor='bottom_right', offset=F({x=4, y=4}), size=F({width=30, height=10})}) end
function K.card(id, n, x, w)
  local kids = {}
  for i = 1, n do kids[i] = K.text(id .. '-' .. i, 'v' .. i, i) end
  return F({kind='component', id=id, component='card', rect=K.rect(x or 0, 0, w or 50, 50), children=F(kids)})
end
function K.holder(id, kids, extra)
  local node = {kind='component', id=id, component='holder', rect=K.rect(0, 0, 60, 60), children=table.isfrozen(kids) and kids or F(kids)}
  for key, value in pairs(extra or {}) do node[key] = value end
  return F(node)
end
-- The same node with child i replaced: a new table, its other children shared.
function K.replace(node, i, child)
  local kids = table.clone(node.children)
  kids[i] = child
  local copy = table.clone(node)
  copy.children = F(kids)
  return F(copy)
end
function K.screen(kids, budget) return {kind='screen', id='screen', node='screen', children=kids, budget=budget} end
function K.scroll(id, kids)
  return {kind='scroll_view', id=id, viewport={left=10, top=10, width=60, height=60}, scroll={}, children=kids}
end
return F(K)
"#;

struct Harness {
    runtime: EngineRuntime,
    set_root: Function,
    kit: Table,
}

impl Harness {
    fn new() -> Self {
        let runtime = EngineRuntime::load_source("Reuse", "main.luau", "return {start=function()end,update=function()end}", None).unwrap();
        let set_root = runtime.script.api().get::<Table>("ui").unwrap().get("setRoot").unwrap();
        let kit = runtime.script.lua().load(KIT).eval().unwrap();
        runtime.cells.ui_churn.borrow_mut().start_window();
        Self { runtime, set_root, kit }
    }

    /// A value from the kit: `call("card", ("a", 3))`.
    fn call<R: mlua::FromLuaMulti>(&self, name: &str, args: impl mlua::IntoLuaMulti) -> R {
        self.kit.get::<Function>(name).unwrap().call(args).unwrap()
    }

    fn screen(&self, children: Vec<Table>) -> Table {
        self.call("screen", self.runtime.script.lua().create_sequence_from(children).unwrap())
    }

    fn eval<R: mlua::FromLuaMulti>(&self, chunk: &str) -> R {
        self.runtime.script.lua().load(chunk).call(self.kit.clone()).unwrap()
    }

    /// Publishes `root`, then checks the result against the full check of the
    /// same value: the same committed tree, or the same error with the
    /// previous tree kept. Returns the nodes parsed and reused.
    fn publish(&self, root: &Table) -> Result<(u64, u64), String> {
        let before = self.counts();
        let previous = self.runtime.cells.ui.borrow().clone();
        let published = self.set_root.call::<bool>(root.clone()).map_err(|error| error.to_string());
        match self.full_check(root) {
            Ok(expected) => {
                assert!(published.is_ok(), "{published:?}");
                let committed = self.committed();
                assert_eq!(*committed, expected);
                assert_eq!(committed.string_bytes, expected.string_bytes);
                assert_eq!(serde_json::to_string(&*committed).unwrap(), serde_json::to_string(&expected).unwrap());
                let after = self.counts();
                Ok((after.0 - before.0, after.1 - before.1))
            }
            Err(expected) => {
                let error = published.expect_err("the full check refuses this tree");
                assert!(error.contains(&expected), "{error} should report {expected}");
                let kept = self.runtime.cells.ui.borrow().clone();
                assert!(previous.zip(kept).is_some_and(|(previous, kept)| Arc::ptr_eq(&previous, &kept)));
                Err(expected)
            }
        }
    }

    fn full_check(&self, root: &Table) -> Result<UiTree, String> {
        let value = lua_value_to_json(Value::Table(root.clone()))?;
        let world = self.runtime.cells.world.borrow();
        UiTree::try_from_json_for_viewport_with_resources(value, self.runtime.viewport_aspect(), world.ui_images.all())
            .map_err(String::from)
    }

    fn committed(&self) -> Arc<UiTree> {
        self.runtime.cells.ui.borrow().clone().unwrap()
    }

    /// Nodes parsed and reused so far.
    fn counts(&self) -> (u64, u64) {
        let report = self.runtime.cells.ui_churn.borrow().report().unwrap().ui;
        (report.nodes_parsed, report.nodes_reused)
    }
}

#[test]
fn a_republish_parses_only_the_changed_path_and_builds_the_full_checks_tree() {
    let h = Harness::new();
    let (a, b, c): (Table, Table, Table) = (h.call("card", ("a", 5)), h.call("card", ("b", 5)), h.call("card", ("c", 5)));
    assert_eq!(h.publish(&h.screen(vec![a.clone(), b.clone(), c.clone()])), Ok((18, 0)));
    // The same nodes in a new root: nothing is parsed.
    assert_eq!(h.publish(&h.screen(vec![a.clone(), b.clone(), c.clone()])), Ok((0, 18)));
    // One text of b changes: b and that text are parsed, the rest is reused.
    let changed: Table = h.call("text", ("b-3", "changed", 3));
    let b2: Table = h.call("replace", (b.clone(), 3, changed));
    assert_eq!(h.publish(&h.screen(vec![a.clone(), b2.clone(), c.clone()])), Ok((2, 16)));
    // Three levels down, the path is still all that is parsed.
    let inner: Table = h.call("card", ("inner", 4));
    let outer: Table = h.call("holder", ("outer", h.runtime.script.lua().create_sequence_from([inner.clone()]).unwrap()));
    assert_eq!(h.publish(&h.screen(vec![outer.clone(), b2.clone(), c.clone()])), Ok((6, 12)));
    let leaf: Table = h.call("text", ("inner-2", "moved", 7));
    let outer2: Table = h.call("replace", (outer, 1, h.call::<Table>("replace", (inner, 2, leaf))));
    assert_eq!(h.publish(&h.screen(vec![outer2, b2, c])), Ok((3, 15)));
    // A subtree moved one level deeper is parsed again for its new depth.
    let deeper: Table = h.call("holder", ("deeper", h.runtime.script.lua().create_sequence_from([a]).unwrap()));
    assert_eq!(h.publish(&h.screen(vec![deeper])), Ok((7, 0)));
    // The churn report counts reused nodes as published unchanged.
    let report = h.runtime.cells.ui_churn.borrow().report().unwrap().ui;
    assert_eq!(report.nodes_parsed + report.nodes_reused, report.nodes_published);
    assert_eq!(report.nodes_published, 18 * 5 + 7);
    assert!(report.nodes_unchanged >= report.nodes_reused, "{report:?}");
}

#[test]
fn an_aspect_change_rebuilds_anchored_subtrees_for_the_new_viewport() {
    let mut h = Harness::new();
    let corner: Table = h.call("anchored", "corner");
    let holder: Table = h.call("holder", ("hud", h.runtime.script.lua().create_sequence_from([corner]).unwrap()));
    let card: Table = h.call("card", ("card", 2));
    assert_eq!(h.publish(&h.screen(vec![holder.clone(), card.clone()])), Ok((5, 0)));
    let before = *h.committed().children[0].children()[0].rect();
    h.runtime.set_viewport_aspect(4.0 / 3.0).unwrap();
    assert_eq!(h.publish(&h.screen(vec![holder.clone(), card.clone()])), Ok((5, 0)), "nothing checked for another aspect is reused");
    assert_ne!(*h.committed().children[0].children()[0].rect(), before);
    assert_eq!(h.publish(&h.screen(vec![holder, card])), Ok((0, 5)));
}

#[test]
fn redefining_an_image_batch_reparses_the_subtrees_that_draw_it() {
    let h = Harness::new();
    let define = |quads: usize| {
        h.runtime
            .script
            .lua()
            .load(format!(
                "local q = {{}} for i = 1, {quads} do q[i] = {{asset='texture://tile', rect={{x=0, y=0, width=10, height=10}}}} end
                 return function(api) api.ui.imageBatch.define('art', {{bounds={{x=0, y=0, width=10, height=10}}, quads=q}}) end"
            ))
            .eval::<Function>()
            .unwrap()
            .call::<()>(h.runtime.script.api().clone())
            .unwrap();
    };
    define(1);
    let art: Table = h.eval(
        "local K = ... return K.holder('art-holder', table.freeze({table.freeze({kind='image_batch', id='art', content='art', rect=K.rect(0, 0, 10, 10)})}))",
    );
    let card: Table = h.call("card", ("card", 2));
    assert_eq!(h.publish(&h.screen(vec![art.clone(), card.clone()])), Ok((5, 0)));
    assert_eq!(h.publish(&h.screen(vec![art.clone(), card.clone()])), Ok((0, 5)));
    define(3);
    assert_eq!(h.publish(&h.screen(vec![art.clone(), card.clone()])), Ok((2, 3)), "only what draws the new revision is parsed");
    let committed = h.committed();
    let crate::ui::UiNode::ImageBatch { resource_quad_count, .. } = &committed.children[0].children()[0] else { panic!() };
    assert_eq!(*resource_quad_count, 3);
    assert_eq!(h.publish(&h.screen(vec![art, card])), Ok((0, 5)));
}

#[test]
fn duplicate_ids_across_reused_and_new_subtrees_are_still_refused() {
    let h = Harness::new();
    let (a, b): (Table, Table) = (h.call("card", ("a", 3)), h.call("card", ("b", 3)));
    let accepted = h.screen(vec![a.clone(), b.clone()]);
    assert_eq!(h.publish(&accepted), Ok((8, 0)));
    let duplicated = "ui.setRoot node id 'a-1' is duplicated";
    // A new node takes an id a reused subtree holds.
    let clash: Table = h.call("replace", (b.clone(), 2, h.call::<Table>("text", ("a-1", "clash", 2))));
    assert_eq!(h.publish(&h.screen(vec![a.clone(), clash])), Err(duplicated.into()));
    // The same subtree twice, and a subtree beside one of its own nodes.
    assert_eq!(h.publish(&h.screen(vec![a.clone(), a.clone()])).unwrap_err(), "ui.setRoot node id 'a' is duplicated");
    let a1: Table = a.get::<Table>("children").unwrap().get(1).unwrap();
    let beside: Table = h.call("holder", ("beside", h.runtime.script.lua().create_sequence_from([a1.clone()]).unwrap()));
    assert_eq!(h.publish(&h.screen(vec![a.clone(), beside.clone()])), Err(duplicated.into()));
    // Two new nodes with one id.
    let twins: Table = h.call(
        "holder",
        (
            "twins",
            h.runtime
                .script
                .lua()
                .create_sequence_from([h.call::<Table>("text", ("t", "1", 1)), h.call::<Table>("text", ("t", "2", 2))])
                .unwrap(),
        ),
    );
    assert_eq!(h.publish(&h.screen(vec![a.clone(), twins])), Err("ui.setRoot node id 't' is duplicated".into()));
    // Refusals keep nothing: the accepted tree is reused whole again.
    assert_eq!(h.publish(&accepted), Ok((0, 8)));
    // A reused node at its own depth beside the subtree that holds it.
    assert_eq!(h.publish(&h.screen(vec![a.clone(), beside.clone(), b.clone()])), Err(duplicated.into()));
    // Without its old holder, a reused node may sit anywhere at its depth.
    assert_eq!(h.publish(&h.screen(vec![beside, b.clone()])), Ok((1, 5)));
    let lua = &h.runtime.script.lua();
    let renamed: Table = h.call("holder", ("beside", lua.create_sequence_from([h.call::<Table>("text", ("x", "x", 1))]).unwrap()));
    let again: Table = h.call("holder", ("again", lua.create_sequence_from([a1]).unwrap()));
    assert_eq!(h.publish(&h.screen(vec![renamed, again, b])), Ok((3, 5)));
}

#[test]
fn a_reused_subtree_counts_toward_the_node_budget_and_a_refusal_keeps_the_cache() {
    let h = Harness::new();
    let (a, b): (Table, Table) = (h.call("card", ("a", 4)), h.call("card", ("b", 4)));
    let budget: Table = h.eval("return {max_nodes = 10}");
    let fits: Table = h.call("screen", (h.runtime.script.lua().create_sequence_from([a.clone(), b.clone()]).unwrap(), budget.clone()));
    assert_eq!(h.publish(&fits), Ok((10, 0)));
    let extra: Table = h.call("text", ("extra", "x", 1));
    let over: Table =
        h.call("screen", (h.runtime.script.lua().create_sequence_from([a.clone(), b.clone(), extra]).unwrap(), budget.clone()));
    let error = h.publish(&over).unwrap_err();
    assert!(error.starts_with("UI_NODE_LIMIT") && error.contains("used=11, limit=10"), "{error}");
    let fits: Table = h.call("screen", (h.runtime.script.lua().create_sequence_from([a, b]).unwrap(), budget));
    assert_eq!(h.publish(&fits), Ok((0, 10)));
}

#[test]
fn scopes_above_a_reused_subtree_are_checked_again_where_it_lands() {
    let h = Harness::new();
    // A frozen backdrop that declares the component above it as its scope.
    let backdrop: Table = h.eval(
        "local K = ... return table.freeze({kind='panel', id='backdrop', background_for=table.freeze({component='frame'}), rect=K.rect(5, 5, 40, 40)})",
    );
    // A frame rebuilt every time (not frozen), `width` wide, around it.
    let make = |width: u32| -> Table {
        h.eval::<Function>(&format!(
            "local K = ... return function(kid) return {{kind='component', id='frame', component='frame', rect=K.rect(0, 0, {width}, 50), children={{kid}}}} end"
        ))
        .call(backdrop.clone())
        .unwrap()
    };
    assert_eq!(h.publish(&h.screen(vec![make(50)])), Ok((2, 0)));
    assert_eq!(h.publish(&h.screen(vec![make(60)])), Ok((1, 1)));
    let refused = h.publish(&h.screen(vec![make(30)])).unwrap_err();
    assert!(refused.starts_with("UI_BACKGROUND_BOUNDS: node 'backdrop'"), "{refused}");
    // Moved under a component that is not its scope, it is refused too.
    let other: Table = h.call("holder", ("other", h.runtime.script.lua().create_sequence_from([backdrop]).unwrap()));
    assert!(h.publish(&h.screen(vec![other])).unwrap_err().starts_with("UI_BACKGROUND_SCOPE"));
}

#[test]
fn a_new_following_component_checks_the_reused_nodes_below_it() {
    let h = Harness::new();
    let controls: Table =
        h.call("holder", ("controls", h.runtime.script.lua().create_sequence_from([h.call::<Table>("button", "press")]).unwrap()));
    let plain: Table = h.call("holder", ("plate", h.runtime.script.lua().create_sequence_from([controls.clone()]).unwrap()));
    assert_eq!(h.publish(&h.screen(vec![plain])), Ok((3, 0)));
    let follow: Table = h.eval("return {follow = table.freeze({entity = 'hero'})}");
    let following: Table = h.call("holder", ("plate", h.runtime.script.lua().create_sequence_from([controls]).unwrap(), follow));
    let error = h.publish(&h.screen(vec![following])).unwrap_err();
    assert!(error.starts_with("UI_FOLLOW_INTERACTIVE"), "{error}");
}

#[test]
fn a_subtree_moved_into_scroll_content_is_checked_for_its_new_space() {
    let h = Harness::new();
    let (text, corner): (Table, Table) = (h.call("text", ("label", "x", 1)), h.call("anchored", "corner"));
    let lua = &h.runtime.script.lua();
    assert_eq!(h.publish(&h.screen(vec![text.clone(), corner.clone()])), Ok((2, 0)));
    let scroll: Table = h.call("scroll", ("list", lua.create_sequence_from([text.clone()]).unwrap()));
    assert_eq!(h.publish(&h.screen(vec![scroll, corner.clone()])), Ok((2, 1)), "the label is parsed again as scroll content");
    let scroll: Table = h.call("scroll", ("list", lua.create_sequence_from([corner]).unwrap()));
    let error = h.publish(&h.screen(vec![scroll, text])).unwrap_err();
    assert!(error.starts_with("UI_SCROLL_LOCAL_RECT"), "{error}");
}

/// A view built with the UI package as a game rebuilds it every update, and
/// an update that publishes it only when it is another table.
const PACKAGE_VIEW: &str = r#"
local api = ...
local ui = api.ui.components.create()
local V = {title = 'Bag', published = 0}
local items = {}
for i = 1, 100 do items[i] = {key = 'k' .. i, name = 'Item ' .. i} end
function V.view()
  local list = ui.virtualList({id = 'bag', viewport = {left = 10, top = 10, width = 40, height = 20}, items = items, key = 'key',
    rowHeight = 4, renderItem = function(item)
      return {ui.text({id = 'row-' .. item.key, text = item.name, rect = {x = 0, y = 0, width = 40, height = 4}})}
    end})
  local window = ui.component({id = 'window', component = 'window', rect = {x = 5, y = 5, width = 50, height = 80},
    children = {ui.text({id = 'title', text = V.title, rect = {x = 6, y = 80, width = 20, height = 4}}), list}})
  return ui.screen({id = 'screen', node = 'screen',
    children = {ui.text({id = 'hud', text = 'HUD', rect = {x = 80, y = 90, width = 10, height = 5}}), window}})
end
function V.update()
  local root = V.view()
  if root ~= V.last then
    api.ui.setRoot(root)
    V.last = root
    V.published += 1
  end
  return root
end
return V
"#;

fn package_runtime() -> EngineRuntime {
    let manifest: serde_json::Value = serde_json::from_str(include_str!("../../../../packages/unone-ui/package.unone.json")).unwrap();
    let config = serde_json::json!({"name":"reuse","entry_script":"main.luau","systems":{"ui":true},
        "runtime_packages":{"@unone/ui":manifest["version"]}});
    let runtime = EngineRuntime::load_source_project(super::SourceProject {
        config: serde_json::from_value(config).unwrap(),
        source: "return {start=function()end,update=function()end}".into(),
        ..Default::default()
    })
    .unwrap();
    runtime.cells.ui_churn.borrow_mut().start_window();
    runtime
}

/// The committed tree, after checking it is the one the full conversion and
/// check build from `root` as it is now; and the ids of the rows it shows.
fn committed_rows(runtime: &EngineRuntime, root: &Table) -> (serde_json::Value, Vec<String>) {
    let value = lua_value_to_json(Value::Table(root.clone())).unwrap();
    let expected = {
        let world = runtime.cells.world.borrow();
        UiTree::try_from_json_for_viewport_with_resources(value, runtime.viewport_aspect(), world.ui_images.all()).unwrap()
    };
    let committed = runtime.cells.ui.borrow().clone().unwrap();
    assert_eq!(*committed, expected);
    let json = serde_json::to_value(&*committed).unwrap();
    let list = &json["children"][1]["children"][1];
    assert_eq!(list["id"], "bag");
    let rows = list["children"].as_array().unwrap().iter().map(|row| row["id"].as_str().unwrap().to_owned()).collect();
    (json, rows)
}

#[test]
fn a_scroll_while_the_game_is_not_republishing_shows_the_scrolled_rows() {
    let mut runtime = package_runtime();
    let view: Table = runtime.script.lua().load(PACKAGE_VIEW).call(runtime.script.api().clone()).unwrap();
    let update: Function = view.get("update").unwrap();
    let root: Table = update.call(()).unwrap();
    for _ in 0..5 {
        let again: Table = update.call(()).unwrap();
        assert_eq!(again.to_pointer(), root.to_pointer(), "an identical view holding the same live list is the same root");
    }
    assert_eq!(view.get::<u32>("published").unwrap(), 1);
    let (json, rows) = committed_rows(&runtime, &root);
    assert_eq!(rows.first().map(String::as_str), Some("bag::k1"));
    let revision = json["children"][1]["children"][1]["scroll"]["virtual_items"]["revision"].clone();

    // The host asks for rows further down: the helper renders them into the
    // live list and publishes the last root itself.
    runtime.ui_request(serde_json::json!({"id":"bag","revision":revision,"first":50,"last":57})).unwrap();
    let (_, rows) = committed_rows(&runtime, &root);
    assert_eq!((rows.first().map(String::as_str), rows.len()), (Some("bag::k50"), 8));
    for _ in 0..5 {
        let again: Table = update.call(()).unwrap();
        assert_eq!(again.to_pointer(), root.to_pointer(), "the scrolled list is still the same live list");
    }
    assert_eq!(view.get::<u32>("published").unwrap(), 1);
    assert_eq!(committed_rows(&runtime, &root).1, rows);

    // Published again, the tree shows the rows the list holds now: no cache
    // serves the rows it held when it was first published.
    let before = runtime.cells.ui_churn.borrow().report().unwrap().ui;
    runtime.script.api().get::<Table>("ui").unwrap().get::<Function>("setRoot").unwrap().call::<bool>(root.clone()).unwrap();
    assert_eq!(committed_rows(&runtime, &root).1, rows);
    let after = runtime.cells.ui_churn.borrow().report().unwrap().ui;
    assert_eq!(after.skipped_republishes, before.skipped_republishes, "a root holding a live list is never trusted unchanged");
    assert_eq!(after.nodes_reused - before.nodes_reused, 2, "the hud and the title are reused; the path to the list is not");

    // Scrolled again, then the title changes: the new root holds the same
    // list, still showing where it was scrolled to.
    runtime.ui_request(serde_json::json!({"id":"bag","revision":revision,"first":90,"last":97})).unwrap();
    assert_eq!(committed_rows(&runtime, &root).1.first().map(String::as_str), Some("bag::k90"));
    view.set("title", "Chest").unwrap();
    let renamed: Table = update.call(()).unwrap();
    assert_ne!(renamed.to_pointer(), root.to_pointer());
    assert_eq!(view.get::<u32>("published").unwrap(), 2);
    let (json, rows) = committed_rows(&runtime, &renamed);
    assert_eq!(json["children"][1]["children"][0]["text"], "Chest");
    assert_eq!(rows.first().map(String::as_str), Some("bag::k90"));
}
