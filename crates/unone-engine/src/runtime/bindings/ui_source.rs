//! The Lua side of `ui.setRoot` subtree reuse (`crate::ui::UiReuse`). Walks a
//! published root node by node: a frozen node table the last tree built checked
//! at the same place is handed over as it is, and every other node is converted
//! as `ui_value_to_json` converts it, its children walked the same way.
//!
//! The conversion budget and nesting depth count exactly what the full
//! conversion counts (a reused subtree charges the Lua values it held). The
//! walk gives up (None) on anything the full conversion would refuse or read
//! differently, such as a non-string key, a `children` that is not a non-empty
//! list of tables, or a conversion error: the full path then reports it.
use mlua::{Table, Value};
use serde_json::Map;

use crate::lua::value::{ConversionBudget, MAX_OBSERVATION_DEPTH, UiConversionCache, UiConversionFrame, array_index, lua_value_to_json_at};
use crate::ui::{FreshNode, Resources, SourceNode, UiReuse, UiSource};

/// The source of `root` for `UiReuse::build`, or None for the full path.
pub(super) fn ui_source(
    root: &Table,
    reuse: &UiReuse,
    cache: &mut UiConversionCache,
    aspect: f64,
    resources: &Resources,
) -> Option<UiSource> {
    cache
        .convert(|frame| {
            let mut walk = Walk { reuse, aspect, resources, budget: ConversionBudget::new(), frame };
            walk.root(root).ok_or(())
        })
        .ok()
}

struct Walk<'a, 'f, 'c> {
    reuse: &'a UiReuse,
    aspect: f64,
    resources: &'a Resources,
    budget: ConversionBudget,
    frame: &'f mut UiConversionFrame<'c>,
}

fn identity(table: &Table) -> usize {
    table.to_pointer() as usize
}

impl Walk<'_, '_, '_> {
    fn root(&mut self, root: &Table) -> Option<UiSource> {
        self.budget.consume().ok()?;
        self.budget.ancestors.push(identity(root));
        let (fields, children) = self.fields(root, 0)?;
        let children = self.children(children?, 1, 1, false)?.0;
        self.budget.ancestors.pop();
        Some(UiSource { fields, children })
    }

    /// A table's string-keyed fields converted at `depth + 1`, and its
    /// `children` table unconverted.
    fn fields(&mut self, table: &Table, depth: usize) -> Option<(Map<String, serde_json::Value>, Option<Table>)> {
        let mut fields = Map::new();
        let mut children = None;
        for pair in table.pairs::<Value, Value>() {
            let (key, value) = pair.ok()?;
            let Value::String(key) = key else { return None };
            let key = key.to_str().ok()?.to_string();
            if key == "children" {
                let Value::Table(list) = value else { return None };
                children = Some(list);
            } else {
                let value = lua_value_to_json_at(value, depth + 1, false, None, &mut self.budget, Some(&mut *self.frame)).ok()?;
                fields.insert(key, value);
            }
        }
        Some((fields, children))
    }

    /// A `children` list at JSON `depth`, holding nodes at nesting `level` in
    /// stage or scroll content (`local`) coordinates; and whether it and every
    /// node in it are frozen all the way down.
    fn children(&mut self, list: Table, depth: usize, level: usize, local: bool) -> Option<(Vec<SourceNode>, bool)> {
        if depth > MAX_OBSERVATION_DEPTH || self.budget.ancestors.contains(&identity(&list)) {
            return None;
        }
        self.budget.consume().ok()?;
        let len = list.raw_len();
        if len == 0 {
            return None;
        }
        let mut tables = vec![None; len];
        let mut count = 0;
        for pair in list.pairs::<Value, Value>() {
            let (key, value) = pair.ok()?;
            let index = array_index(&key)?.ok()?;
            let (Value::Table(node), Some(slot)) = (value, tables.get_mut(index.wrapping_sub(1))) else { return None };
            *slot = Some(node);
            count += 1;
        }
        if count != len {
            return None;
        }
        self.budget.ancestors.push(identity(&list));
        let mut frozen = list.is_readonly();
        let mut nodes = Vec::with_capacity(len);
        for table in tables {
            let node = self.node(table?, depth + 1, level, local)?;
            frozen &= match &node {
                SourceNode::Reused(_) => true,
                SourceNode::Fresh(fresh) => fresh.table.is_some(),
            };
            nodes.push(node);
        }
        self.budget.ancestors.pop();
        Some((nodes, frozen))
    }

    fn node(&mut self, table: Table, depth: usize, level: usize, local: bool) -> Option<SourceNode> {
        let address = identity(&table);
        if depth > MAX_OBSERVATION_DEPTH || self.budget.ancestors.contains(&address) {
            return None;
        }
        let frozen = table.is_readonly();
        if frozen && let Some(checked) = self.reuse.lookup(address, self.aspect, level, local, self.resources) {
            self.budget.consume_reused(checked.values()).ok()?;
            return Some(SourceNode::Reused(checked));
        }
        let before = self.budget.remaining;
        self.budget.consume().ok()?;
        self.budget.ancestors.push(address);
        self.frame.thawed = false;
        let (fields, children) = self.fields(&table, depth)?;
        let fields_frozen = !self.frame.thawed;
        // Scroll content is local; component children stay in their space.
        let local = local || fields.get("kind").and_then(serde_json::Value::as_str) == Some("scroll_view");
        let (children, children_frozen) = match children {
            Some(list) => {
                let (nodes, frozen) = self.children(list, depth + 1, level + 1, local)?;
                (Some(nodes), frozen)
            }
            None => (None, true),
        };
        self.budget.ancestors.pop();
        let values = before - self.budget.remaining;
        let table = (frozen && fields_frozen && children_frozen).then(|| (address, Box::new(table) as Box<dyn std::any::Any>));
        Some(SourceNode::Fresh(FreshNode { fields, children, values, table }))
    }
}
