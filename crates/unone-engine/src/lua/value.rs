use mlua::{Lua, Table, Value};

// UI component trees are serialized through the same portable Lua-value
// boundary as observations. Keep this guard above the Core UI component limit
// (16 wrappers plus the tree/children/rect fields) so a valid reusable UI tree
// is not rejected before UiTree validation can produce its specific diagnostic.
pub(crate) const MAX_OBSERVATION_DEPTH: usize = 64;
// Count expanded occurrences, not just distinct tables: a tiny acyclic graph
// such as t={t,t} can otherwise expand exponentially into JSON. This admits
// a full documented spatial result while bounding work at this shared boundary.
const MAX_SERIALIZED_NODES: usize = 1_048_576;

/// How much more one conversion may produce, and the tables it is inside of.
pub(crate) struct ConversionBudget {
    remaining: usize,
    ancestors: Vec<usize>,
}

impl ConversionBudget {
    pub(crate) fn new() -> Self {
        Self { remaining: MAX_SERIALIZED_NODES, ancestors: Vec::new() }
    }

    /// Goes into a table; `leave` comes back out.
    pub(crate) fn enter(&mut self, table: usize) {
        self.ancestors.push(table);
    }

    pub(crate) fn leave(&mut self) {
        self.ancestors.pop();
    }

    /// Whether the conversion is inside this table: meeting it again is a cycle.
    pub(crate) fn is_inside(&self, table: usize) -> bool {
        self.ancestors.contains(&table)
    }

    pub(crate) fn remaining(&self) -> usize {
        self.remaining
    }

    pub(crate) fn consume_reused(&mut self, nodes: usize) -> Result<(), String> {
        self.remaining = self
            .remaining
            .checked_sub(nodes)
            .ok_or_else(|| format!("observation value exceeds maximum serialized node count of {MAX_SERIALIZED_NODES}"))?;
        Ok(())
    }

    pub(crate) fn consume(&mut self) -> Result<(), String> {
        self.remaining = self
            .remaining
            .checked_sub(1)
            .ok_or_else(|| format!("observation value exceeds maximum serialized node count of {MAX_SERIALIZED_NODES}"))?;
        Ok(())
    }
}
const PORTABLE_INTEGER_MIN: i64 = i32::MIN as i64;
const PORTABLE_INTEGER_MAX: i64 = i32::MAX as i64;
// A weak-key registry preserves the identity of engine-produced JSON arrays,
// including empty arrays. It does not add a public field or require a table
// metatable, and does not keep discarded authoring tables alive.
const ARRAY_REGISTRY_KEY: &str = "unone.json.arrays";

fn array_registry(lua: &Lua) -> mlua::Result<Table> {
    if let Some(registry) = lua.named_registry_value::<Option<Table>>(ARRAY_REGISTRY_KEY)? {
        return Ok(registry);
    }
    let registry = lua.create_table()?;
    let metatable = lua.create_table()?;
    metatable.raw_set("__mode", "k")?;
    registry.set_metatable(Some(metatable))?;
    lua.set_named_registry_value(ARRAY_REGISTRY_KEY, registry.clone())?;
    Ok(registry)
}

fn mark_array(lua: &Lua, table: &Table) -> mlua::Result<()> {
    array_registry(lua)?.raw_set(table.clone(), true)
}

/// Mark a caller's contiguous serializable table without copying or changing it.
/// Later mutations are validated again when the value crosses the JSON boundary.
pub(crate) fn observation_array(lua: &Lua, table: Option<Table>) -> mlua::Result<Table> {
    let table = match table {
        Some(table) => table,
        None => lua.create_table()?,
    };
    let mut key_count = 0;
    let mut largest_key = 0;
    for pair in table.clone().pairs::<Value, Value>() {
        let (key, _) = pair?;
        let key = match key {
            Value::Integer(key) if key > 0 => luau_integer_to_i64(key),
            Value::Number(key) if key.is_finite() && key > 0.0 && key.fract() == 0.0 && key <= PORTABLE_INTEGER_MAX as f64 => key as i64,
            _ => {
                return Err(mlua::Error::RuntimeError(
                    "observation array keys must be contiguous positive integers starting at 1; string keys are not allowed".into(),
                ));
            }
        };
        ensure_portable_integer(key).map_err(mlua::Error::RuntimeError)?;
        key_count += 1;
        largest_key = largest_key.max(key);
        if key_count > MAX_SERIALIZED_NODES {
            return Err(mlua::Error::RuntimeError(format!(
                "observation value exceeds maximum serialized node count of {MAX_SERIALIZED_NODES}"
            )));
        }
    }
    // Positive table keys are unique, so count == maximum proves contiguity
    // without allocating and sorting a second copy of every array index.
    if largest_key != key_count as i64 {
        return Err(mlua::Error::RuntimeError("observation array keys must be contiguous starting at 1".into()));
    }
    observation_value_to_json(lua, Value::Table(table.clone())).map_err(mlua::Error::RuntimeError)?;
    mark_array(lua, &table)?;
    Ok(table)
}

pub(crate) fn lua_value_to_json(value: Value) -> Result<serde_json::Value, String> {
    lua_value_to_json_at(value, 0, false, None, &mut ConversionBudget::new(), None)
}

/// Converted JSON of deeply frozen UI subtrees from the previous publication,
/// keyed by table identity. A frozen table whose descendants are all frozen
/// cannot change, so it converts to the same JSON again. Each entry holds its
/// table, so the address cannot be reused while cached; entries the next
/// publication does not reach are dropped with it.
#[derive(Default)]
pub(crate) struct UiConversionCache {
    entries: std::collections::HashMap<usize, CachedSubtree>,
}
struct CachedSubtree {
    _table: Table,
    value: serde_json::Value,
    nodes: usize,
}
/// Small tables (a rectangle, a colour) convert about as fast as they clone.
const MIN_CACHED_NODES: usize = 8;
pub(crate) struct UiConversionFrame<'a> {
    previous: &'a mut std::collections::HashMap<usize, CachedSubtree>,
    next: std::collections::HashMap<usize, CachedSubtree>,
    // Set when a mutable table is met, so no ancestor of it is cached.
    pub(crate) thawed: bool,
}

impl UiConversionFrame<'_> {
    /// What a frozen table converted to before, in this publication or the last.
    fn known(&mut self, table: usize) -> Option<&CachedSubtree> {
        if let Some(entry) = self.previous.remove(&table) {
            self.next.insert(table, entry);
        }
        self.next.get(&table)
    }
}

impl UiConversionCache {
    /// Runs `convert` over this cache; what it converted is kept only when it
    /// succeeds.
    pub(crate) fn convert<T, E>(&mut self, convert: impl FnOnce(&mut UiConversionFrame<'_>) -> Result<T, E>) -> Result<T, E> {
        let mut frame = UiConversionFrame { previous: &mut self.entries, next: std::collections::HashMap::new(), thawed: false };
        let result = convert(&mut frame);
        if result.is_ok() {
            self.entries = frame.next;
        }
        result
    }
}

/// `lua_value_to_json` for `api.ui.setRoot`, reusing unchanged frozen subtrees.
/// The result is the same JSON the uncached conversion produces.
pub(crate) fn ui_value_to_json(value: Value, cache: &mut UiConversionCache) -> Result<serde_json::Value, String> {
    cache.convert(|frame| lua_value_to_json_at(value, 0, false, None, &mut ConversionBudget::new(), Some(frame)))
}

pub(crate) fn portable_value_to_json(lua: &Lua, value: Value) -> Result<serde_json::Value, String> {
    let arrays = arrays_for(lua, &value)?;
    lua_value_to_json_at(value, 0, false, arrays.as_ref(), &mut ConversionBudget::new(), None)
}

/// The array registry when `value` is a table: only a table consults it, so
/// a scalar costs no registry lookup.
fn arrays_for(lua: &Lua, value: &Value) -> Result<Option<Table>, String> {
    match value {
        Value::Table(_) => array_registry(lua).map(Some).map_err(|error| error.to_string()),
        _ => Ok(None),
    }
}

// Luau numbers are binary64 on both hosts, but mlua extracts integral numbers
// as target-sized Integers. Preserve the existing portable i32 save/input
// boundary while allowing observations to expose all finite Luau numbers.
// Canonicalize wide integral values to JSON floats, matching WASM's Number path.
pub(crate) fn observation_value_to_json(lua: &Lua, value: Value) -> Result<serde_json::Value, String> {
    let arrays = arrays_for(lua, &value)?;
    lua_value_to_json_at(value, 0, true, arrays.as_ref(), &mut ConversionBudget::new(), None)
}

pub(crate) fn lua_value_to_json_at(
    value: Value,
    depth: usize,
    observation: bool,
    arrays: Option<&Table>,
    budget: &mut ConversionBudget,
    ui: Option<&mut UiConversionFrame>,
) -> Result<serde_json::Value, String> {
    if depth > MAX_OBSERVATION_DEPTH {
        return Err(format!("observation value exceeds maximum nesting depth of {MAX_OBSERVATION_DEPTH}"));
    }
    budget.consume()?;
    match value {
        Value::Nil => Ok(serde_json::Value::Null),
        Value::Boolean(value) => Ok(serde_json::Value::Bool(value)),
        Value::Integer(value) => {
            let value = luau_integer_to_i64(value);
            if observation && !(PORTABLE_INTEGER_MIN..=PORTABLE_INTEGER_MAX).contains(&value) {
                return Ok(serde_json::json!(value as f64));
            }
            ensure_portable_integer(value)?;
            Ok(serde_json::json!(value))
        }
        Value::Number(value) if value.is_finite() => {
            if !observation {
                ensure_portable_number(value)?;
            }
            Ok(serde_json::json!(value))
        }
        Value::Number(_) => Err("observation numbers must be finite".to_string()),
        Value::String(value) => value
            .to_str()
            .map(|value| serde_json::Value::String(value.to_string()))
            .map_err(|error| format!("observation string is not valid UTF-8: {error}")),
        Value::Table(table) => cached_table_to_json(table, depth, observation, arrays, budget, ui),
        other => Err(format!("observation value kind '{}' is not serializable", other.type_name())),
    }
}

/// A table whose own node `lua_value_to_json_at` has counted: refuse a cycle
/// back to an ancestor, and for `ui_value_to_json` reuse a frozen subtree
/// converted before, or keep this one when it and all its descendants are
/// frozen.
fn cached_table_to_json(
    table: Table,
    depth: usize,
    observation: bool,
    arrays: Option<&Table>,
    budget: &mut ConversionBudget,
    mut ui: Option<&mut UiConversionFrame>,
) -> Result<serde_json::Value, String> {
    let identity = table.to_pointer() as usize;
    if budget.is_inside(identity) {
        return Err("observation value contains a table cycle".into());
    }
    let frozen = table.is_readonly();
    if let Some(frame) = ui.as_deref_mut() {
        if !frozen {
            frame.thawed = true;
        } else if let Some(entry) = frame.known(identity) {
            budget.consume_reused(entry.nodes - 1)?;
            return Ok(entry.value.clone());
        }
    }
    // This table's own node was consumed above; count its descendants.
    let before = budget.remaining;
    let outer_thawed = ui.as_deref_mut().map(|frame| std::mem::replace(&mut frame.thawed, false));
    budget.enter(identity);
    let result = table_to_json(table.clone(), depth, observation, arrays, budget, ui.as_deref_mut());
    budget.leave();
    if let (Some(frame), Some(outer)) = (ui, outer_thawed) {
        let subtree_thawed = frame.thawed;
        frame.thawed = outer || subtree_thawed;
        if let Ok(value) = &result {
            let nodes = before - budget.remaining + 1;
            if frozen && !subtree_thawed && nodes >= MIN_CACHED_NODES {
                frame.next.insert(identity, CachedSubtree { _table: table, value: value.clone(), nodes });
            }
        }
    }
    result
}

fn table_to_json(
    table: Table,
    depth: usize,
    observation: bool,
    arrays: Option<&Table>,
    budget: &mut ConversionBudget,
    mut ui: Option<&mut UiConversionFrame>,
) -> Result<serde_json::Value, String> {
    let explicit_array =
        arrays.map(|registry| registry.raw_get::<bool>(table.clone())).transpose().map_err(|error| error.to_string())?.unwrap_or(false);
    // Build the final object directly instead of allocating a second sorted
    // map when returning it. Dense arrays similarly need no per-index tree
    // nodes: raw_len plus exact key/count checks establish the same contract.
    let mut object = serde_json::Map::new();
    let array_len = table.raw_len();
    let mut array = Vec::new();
    let mut array_count = 0;
    for pair in table.pairs::<Value, Value>() {
        let (key, value) = pair.map_err(|error| error.to_string())?;
        let value = lua_value_to_json_at(value, depth + 1, observation, arrays, budget, ui.as_deref_mut())?;
        match key {
            Value::String(key) => {
                if explicit_array {
                    return Err("observation array keys must be contiguous positive integers starting at 1; string keys are not allowed"
                        .to_string());
                }
                if array_count != 0 {
                    return Err("observation table cannot mix string and integer keys".to_string());
                }
                let key = key.to_str().map_err(|error| format!("observation key is not valid UTF-8: {error}"))?.to_string();
                object.insert(key, value);
            }
            key => {
                let Some(index) = array_index(&key) else {
                    return Err("observation table keys must be UTF-8 strings or positive integers".to_string());
                };
                if !object.is_empty() {
                    return Err("observation table cannot mix string and integer keys".to_string());
                }
                insert_array_value(&mut array, &mut array_count, array_len, index?, value, budget.remaining)?;
            }
        }
    }
    if explicit_array || array_count != 0 {
        if array_count != array_len {
            return Err("observation array keys must be contiguous starting at 1".to_string());
        }
        return Ok(serde_json::Value::Array(array));
    }
    Ok(serde_json::Value::Object(object))
}

/// The array index a positive integral key names, or an error when it is past
/// the portable integer range; None when the key is not a positive integer.
pub(crate) fn array_index(key: &Value) -> Option<Result<usize, String>> {
    match *key {
        Value::Integer(key) if key > 0 => Some(ensure_portable_integer(luau_integer_to_i64(key)).map(|key| key as usize)),
        Value::Number(key) if key.is_finite() && key.fract() == 0.0 && key > 0.0 => Some(if key > PORTABLE_INTEGER_MAX as f64 {
            Err("observation array key is outside the portable integer range".to_string())
        } else {
            Ok(key as usize)
        }),
        _ => None,
    }
}

fn insert_array_value(
    array: &mut Vec<serde_json::Value>,
    count: &mut usize,
    len: usize,
    key: usize,
    value: serde_json::Value,
    remaining: usize,
) -> Result<(), String> {
    if key > len {
        return Err("observation array keys must be contiguous starting at 1".into());
    }
    if *count == 0 {
        if len > remaining + 1 {
            return Err(format!("observation value exceeds maximum serialized node count of {MAX_SERIALIZED_NODES}"));
        }
        array.resize(len, serde_json::Value::Null);
    }
    array[key - 1] = value;
    *count += 1;
    Ok(())
}

#[cfg(target_pointer_width = "64")]
fn luau_integer_to_i64(value: mlua::Integer) -> i64 {
    value
}

#[cfg(not(target_pointer_width = "64"))]
fn luau_integer_to_i64(value: mlua::Integer) -> i64 {
    value as i64
}

fn ensure_portable_integer(value: i64) -> Result<i64, String> {
    if !(PORTABLE_INTEGER_MIN..=PORTABLE_INTEGER_MAX).contains(&value) {
        return Err("observation integer is outside the portable Luau integer range".to_string());
    }
    Ok(value)
}

fn ensure_portable_number(value: f64) -> Result<(), String> {
    if value.fract() == 0.0 && !(PORTABLE_INTEGER_MIN as f64..=PORTABLE_INTEGER_MAX as f64).contains(&value) {
        return Err("observation integer is outside the portable Luau integer range".into());
    }
    Ok(())
}

pub(crate) fn json_to_lua(lua: &Lua, value: serde_json::Value) -> mlua::Result<Value> {
    json_to_lua_at(lua, value, false)
}

// Result/observation records use the finite binary64 number boundary, while
// saves and inputs retain their established portable signed-i32 restriction.
pub(crate) fn observation_json_to_lua(lua: &Lua, value: serde_json::Value) -> mlua::Result<Value> {
    json_to_lua_at(lua, value, true)
}

/// JSON a binding returns, converted by `json_to_lua` after its borrows end.
pub(crate) struct Json(pub(crate) serde_json::Value);

impl mlua::IntoLua for Json {
    fn into_lua(self, lua: &Lua) -> mlua::Result<Value> {
        json_to_lua(lua, self.0)
    }
}

/// As [`Json`], by `observation_json_to_lua`.
pub(crate) struct ObservationJson(pub(crate) serde_json::Value);

impl mlua::IntoLua for ObservationJson {
    fn into_lua(self, lua: &Lua) -> mlua::Result<Value> {
        observation_json_to_lua(lua, self.0)
    }
}

fn json_to_lua_at(lua: &Lua, value: serde_json::Value, observation: bool) -> mlua::Result<Value> {
    match value {
        serde_json::Value::Null => Ok(Value::Nil),
        serde_json::Value::Bool(value) => Ok(Value::Boolean(value)),
        serde_json::Value::Number(value) => {
            if observation {
                return value
                    .as_f64()
                    .filter(|value| value.is_finite())
                    .map(Value::Number)
                    .ok_or_else(|| mlua::Error::RuntimeError("observation result number is not portable".into()));
            }
            if let Some(value) = value.as_i64() {
                if ensure_portable_integer(value).is_err() {
                    return Err(mlua::Error::RuntimeError("save payload integer is outside the portable Luau integer range".to_string()));
                }
                Ok(Value::Integer(value as mlua::Integer))
            } else if let Some(value) = value.as_f64().filter(|value| value.is_finite()) {
                ensure_portable_number(value)
                    .map_err(|_| mlua::Error::RuntimeError("save payload integer is outside the portable Luau integer range".into()))?;
                Ok(Value::Number(value))
            } else {
                Err(mlua::Error::RuntimeError("save payload number is not representable in Luau".to_string()))
            }
        }
        serde_json::Value::String(value) => Ok(Value::String(lua.create_string(value)?)),
        serde_json::Value::Array(values) => {
            let table = lua.create_table()?;
            for (index, value) in values.into_iter().enumerate() {
                table.raw_set(index + 1, json_to_lua_at(lua, value, observation)?)?;
            }
            mark_array(lua, &table)?;
            Ok(Value::Table(table))
        }
        serde_json::Value::Object(values) => {
            let table = lua.create_table()?;
            for (key, value) in values {
                table.raw_set(key, json_to_lua_at(lua, value, observation)?)?;
            }
            Ok(Value::Table(table))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portable_integer_range_is_identical_for_number_and_integer_variants() {
        let lua = Lua::new();
        for value in [2_147_483_648.0, -2_147_483_649.0, 1e30, -1e30] {
            assert!(lua_value_to_json(Value::Number(value)).unwrap_err().contains("portable"));
            assert!(portable_value_to_json(&lua, Value::Number(value)).is_err());
            assert!(json_to_lua(&lua, serde_json::json!(value)).is_err());
            assert!(observation_value_to_json(&lua, Value::Number(value)).is_ok());
            assert!(observation_json_to_lua(&lua, serde_json::json!(value)).is_ok());
        }
        for value in [-2_147_483_648.0, 2_147_483_647.0, 2_147_483_648.5, -0.0] {
            assert!(lua_value_to_json(Value::Number(value)).is_ok());
            assert!(json_to_lua(&lua, serde_json::json!(value)).is_ok());
        }
        assert!(json_to_lua(&lua, serde_json::json!(u64::MAX)).is_err());
    }

    #[test]
    fn ui_conversion_reuses_only_deeply_frozen_subtrees_and_drops_unreached_ones() {
        let lua = Lua::new();
        // A frozen node with frozen descendants, a frozen node holding a mutable
        // table, and a root that is rebuilt (unfrozen) every publication.
        let tables = lua
            .load(
                r#"
            local function node(id) return table.freeze({kind="image", id=id, asset="a",
                rect=table.freeze({x=1,y=2,width=3,height=4}), style=table.freeze({opacity=1,border_width=0})}) end
            local still = node("still")
            local live = {x=1,y=2,width=3,height=4}
            local thawed = table.freeze({kind="image", id="thawed", asset="a", rect=live, style=table.freeze({opacity=1,border_width=0})})
            return still, thawed, live, node
        "#,
            )
            .eval::<(Table, Table, Table, mlua::Function)>()
            .unwrap();
        let (still, thawed, live, node) = tables;
        let root = |extra: Option<Table>| {
            let children = lua.create_table().unwrap();
            children.raw_push(still.clone()).unwrap();
            children.raw_push(thawed.clone()).unwrap();
            if let Some(extra) = extra {
                children.raw_push(extra).unwrap();
            }
            let root = lua.create_table().unwrap();
            root.raw_set("kind", "screen").unwrap();
            root.raw_set("children", children).unwrap();
            Value::Table(root)
        };
        let mut cache = UiConversionCache::default();
        let first = ui_value_to_json(root(None), &mut cache).unwrap();
        assert_eq!(first, lua_value_to_json(root(None)).unwrap());
        assert_eq!(cache.entries.len(), 1, "only the deeply frozen node is cached");
        live.raw_set("x", 9).unwrap();
        // Another value in the cache would show in the next conversion, so the frozen node is taken from it.
        cache.entries.values_mut().for_each(|entry| entry.value["cached"] = true.into());
        let mut second = ui_value_to_json(root(None), &mut cache).unwrap();
        assert_eq!(second["children"][0].as_object_mut().unwrap().remove("cached"), Some(true.into()), "the frozen node is reused");
        cache.entries.values_mut().for_each(|entry| drop(entry.value.as_object_mut().unwrap().remove("cached")));
        assert_eq!(second["children"][0], first["children"][0]);
        assert_eq!(second["children"][1]["rect"]["x"], serde_json::json!(9), "a mutable descendant is converted again");
        // A publication that no longer reaches a cached subtree drops it.
        let fresh: Table = node.call("fresh").unwrap();
        let only_fresh = lua.create_table().unwrap();
        only_fresh.raw_set("kind", "screen").unwrap();
        let children = lua.create_table().unwrap();
        children.raw_push(fresh.clone()).unwrap();
        only_fresh.raw_set("children", children).unwrap();
        ui_value_to_json(Value::Table(only_fresh), &mut cache).unwrap();
        assert_eq!(cache.entries.len(), 1);
        assert!(cache.entries.contains_key(&(fresh.to_pointer() as usize)));
        assert!(!cache.entries.contains_key(&(still.to_pointer() as usize)));
        // A cached subtree still counts against the node budget, and errors keep the cache.
        assert_eq!(
            ui_value_to_json(root(Some(fresh)), &mut cache).unwrap(),
            lua_value_to_json(root(Some(node.call("fresh").unwrap()))).unwrap()
        );
        let cycle = lua.load("local t={};t.self=t;return {kind='screen',children={t}}").eval::<Value>().unwrap();
        assert!(ui_value_to_json(cycle, &mut cache).unwrap_err().contains("table cycle"));
        assert!(!cache.entries.is_empty());
    }

    #[test]
    fn conversion_bounds_expanded_aliases_and_rejects_cycles_without_rejecting_sharing() {
        let lua = Lua::new();
        let graph = lua.load("local t={1}; for _=1,40 do t={t,t} end; return t").eval::<Value>().unwrap();
        let mut budget = ConversionBudget { remaining: 128, ancestors: Vec::new() };
        let error = lua_value_to_json_at(graph, 0, false, None, &mut budget, None).unwrap_err();
        assert!(error.contains("maximum serialized node count"));
        assert!(budget.remaining <= 1);
        assert!(budget.ancestors.is_empty());
        let shared = lua.load("local t={1}; return {t,t}").eval::<Value>().unwrap();
        assert_eq!(lua_value_to_json(shared).unwrap(), serde_json::json!([[1], [1]]));
        let cycle = lua.load("local t={};t.self=t;return t").eval::<Value>().unwrap();
        assert!(lua_value_to_json(cycle).unwrap_err().contains("table cycle"));
    }

    #[test]
    fn observation_numbers_match_wasm_classification_and_keep_other_boundaries_strict() {
        let lua = Lua::new();
        for number in [2_147_483_648.0, 4_294_967_295.0, 9_007_199_254_740_991.0, -9_007_199_254_740_991.0, 1e16] {
            let observed = lua.load(format!("return {{value={number:.0}}}")).eval::<Value>().unwrap();
            let native = observation_value_to_json(&lua, observed).unwrap();
            let wasm = observation_value_to_json(&lua, Value::Number(number)).unwrap();
            assert_eq!(serde_json::to_string(&native["value"]).unwrap(), serde_json::to_string(&wasm).unwrap());
        }
        let wide = lua.load("return {value=2147483648}").eval::<Value>().unwrap();
        assert!(lua_value_to_json(wide).unwrap_err().contains("portable"));
        for source in ["return {[2147483648]=1}", "return {callback=function() end}", "return {value=0/0}", "return {value=math.huge}"] {
            assert!(observation_value_to_json(&lua, lua.load(source).eval::<Value>().unwrap()).is_err(), "accepted {source}");
        }
    }

    #[test]
    fn json_arrays_roundtrip_with_empty_nested_arrays_and_objects_distinct() {
        let lua = Lua::new();
        let original = serde_json::json!({
            "empty": [], "object": {}, "nested": [[], {}, [1, true, "a"]],
        });
        let decoded = json_to_lua(&lua, original.clone()).unwrap();
        assert_eq!(observation_value_to_json(&lua, decoded.clone()).unwrap(), original);
        assert_eq!(portable_value_to_json(&lua, decoded).unwrap(), original);
        let wide = serde_json::json!({"array": [[], 9_007_199_254_740_991u64]});
        let decoded = observation_json_to_lua(&lua, wide.clone()).unwrap();
        let observed = observation_value_to_json(&lua, decoded.clone()).unwrap();
        assert_eq!(observed["array"][0], serde_json::json!([]));
        assert_eq!(observed["array"][1].as_f64(), Some(9_007_199_254_740_991.0));
        assert!(portable_value_to_json(&lua, decoded).unwrap_err().contains("portable"));
        assert!(json_to_lua(&lua, wide).is_err());
    }

    #[test]
    fn array_identity_survives_clear_refill_and_does_not_change_plain_tables() {
        let lua = Lua::new();
        let table = lua.load("return {1,2}").eval::<Table>().unwrap();
        let marked = observation_array(&lua, Some(table.clone())).unwrap();
        assert_eq!(marked.to_pointer(), table.to_pointer());
        assert!(table.metatable().is_none());
        table.clear().unwrap();
        assert_eq!(observation_value_to_json(&lua, Value::Table(table.clone())).unwrap(), serde_json::json!([]));
        table.raw_set(1, "refilled").unwrap();
        assert_eq!(observation_value_to_json(&lua, Value::Table(table.clone())).unwrap(), serde_json::json!(["refilled"]));
        table.raw_set("extra", 1).unwrap();
        assert!(observation_value_to_json(&lua, Value::Table(table.clone())).unwrap_err().contains("string keys"));
        table.raw_remove("extra").unwrap();
        table.raw_set(3, true).unwrap();
        assert!(observation_value_to_json(&lua, Value::Table(table)).unwrap_err().contains("contiguous"));
        let plain = lua.create_table().unwrap();
        assert_eq!(observation_value_to_json(&lua, Value::Table(plain)).unwrap(), serde_json::json!({}));
        let fake = lua.load("return setmetatable({}, {__unone_json_array=true})").eval::<Value>().unwrap();
        assert_eq!(observation_value_to_json(&lua, fake).unwrap(), serde_json::json!({}));
    }

    #[test]
    fn explicit_arrays_validate_all_contents_and_allow_protected_or_frozen_tables() {
        let lua = Lua::new();
        for source in [
            "return {[2]=1}",
            "return {[1]=1, extra=2}",
            "return {extra=2}",
            "return {[0]=1}",
            "return {[-1]=1}",
            "return {[1.5]=1}",
            "return {[2147483648]=1}",
            "return {function() end}",
            "return {buffer.create(1)}",
            "return {0/0}",
            "return {math.huge}",
            "local t={}; t[1]=t; return t",
            "return {{[2]=1}}",
        ] {
            let table = lua.load(source).eval::<Table>().unwrap();
            assert!(observation_array(&lua, Some(table)).is_err(), "accepted {source}");
        }
        for source in ["return setmetatable({}, {__metatable='protected'})", "return table.freeze({})"] {
            let table = lua.load(source).eval::<Table>().unwrap();
            let table = observation_array(&lua, Some(table)).unwrap();
            assert_eq!(observation_value_to_json(&lua, Value::Table(table)).unwrap(), serde_json::json!([]));
        }
        let a = observation_array(&lua, None).unwrap();
        let b = observation_array(&lua, None).unwrap();
        assert_ne!(a.to_pointer(), b.to_pointer());
    }

    #[test]
    fn array_registry_does_not_keep_marked_tables_alive() {
        let lua = Lua::new();
        let registry = array_registry(&lua).unwrap();
        let retained = observation_array(&lua, None).unwrap();
        for _ in 0..200 {
            observation_array(&lua, None).unwrap();
        }
        lua.gc_collect().unwrap();
        lua.gc_collect().unwrap();
        assert_eq!(registry.clone().pairs::<Table, bool>().count(), 1);
        drop(retained);
        lua.gc_collect().unwrap();
        lua.gc_collect().unwrap();
        assert_eq!(registry.pairs::<Table, bool>().count(), 0);
    }
}
