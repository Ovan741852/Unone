use serde::{Serialize, Serializer, ser::SerializeMap};
use serde_json::{Value, value::RawValue};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Index,
    sync::{Arc, OnceLock},
};

#[derive(Debug)]
struct Field {
    value: Value,
    compact: OnceLock<Box<RawValue>>,
}

impl Field {
    /// The compact JSON of a container or long string, encoded once and kept
    /// until a `set` replaces the field, so an unchanged value is not encoded
    /// again every frame. Smaller values encode about as fast as they copy.
    fn kept_json(&self) -> Option<&RawValue> {
        let keeps = match &self.value {
            Value::Array(values) => values.len() >= 8,
            Value::Object(values) => values.len() >= 8,
            Value::String(text) => text.len() >= 1024,
            _ => false,
        };
        keeps.then(|| &**self.compact.get_or_init(|| serde_json::value::to_raw_value(&self.value).expect("JSON value is serializable")))
    }
}

/// Writes the kept compact JSON, as [`crate::Shared`] does; inside
/// [`crate::pretty_json`] the value is encoded afresh.
impl Serialize for Field {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if crate::shared::expanding() {
            return self.value.serialize(serializer);
        }
        match self.kept_json() {
            Some(json) => json.serialize(serializer),
            None => self.value.serialize(serializer),
        }
    }
}

/// A snapshot shares both its sorted index and the immutable values it refers
/// to. A write with older snapshots alive copies the index on first write.
/// Replacing one value never copies another field's arrays or objects.
#[derive(Debug, Default, Clone)]
pub struct ObservationFields(Arc<BTreeMap<Arc<str>, Arc<Field>>>);

impl ObservationFields {
    fn replace(&mut self, key: String, value: Value) -> Option<Arc<Field>> {
        let fields = Arc::make_mut(&mut self.0);
        let next = Arc::new(Field { value, compact: OnceLock::new() });
        if let Some(old) = fields.get_mut(key.as_str()) { Some(std::mem::replace(old, next)) } else { fields.insert(key.into(), next) }
    }

    pub(crate) fn set(&mut self, key: String, value: Value) {
        self.replace(key, value);
    }

    pub fn insert(&mut self, key: String, value: Value) -> Option<Value> {
        self.replace(key, value).map(|old| match Arc::try_unwrap(old) {
            Ok(field) => field.value,
            Err(shared) => shared.value.clone(),
        })
    }
    pub fn clear(&mut self) {
        *self = Self::default();
    }
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.0.get(key).map(|field| &field.value)
    }
    pub fn contains_key(&self, key: &str) -> bool {
        self.0.contains_key(key)
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn iter(&self) -> impl ExactSizeIterator<Item = (&str, &Value)> {
        self.0.iter().map(|(key, field)| (key.as_ref(), &field.value))
    }
    pub(crate) fn to_owned_map(&self) -> BTreeMap<String, Value> {
        self.iter().map(|(key, value)| (key.to_owned(), value.clone())).collect()
    }

    /// Exact compact JSON for the official player's canonical byte stream:
    /// kept JSON even inside [`crate::pretty_json`], which the plain
    /// serialization expands.
    pub fn compact_json(&self) -> impl Serialize + '_ {
        self.compact_json_for(None)
    }

    /// `compact_json` limited to the keys a host reads (`None`: every key).
    pub fn compact_json_for<'a>(&'a self, keys: Option<&'a BTreeSet<Arc<str>>>) -> impl Serialize + 'a {
        struct Compact<'a>(&'a ObservationFields, Option<&'a BTreeSet<Arc<str>>>);
        impl Serialize for Compact<'_> {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                let read = |key: &Arc<str>| self.1.is_none_or(|keys| keys.contains(key));
                let count = match self.1 {
                    None => self.0.len(),
                    Some(_) => self.0.0.keys().filter(|key| read(key)).count(),
                };
                let mut map = serializer.serialize_map(Some(count))?;
                for (key, field) in self.0.0.iter() {
                    if !read(key) {
                        continue;
                    }
                    match field.kept_json() {
                        Some(json) => map.serialize_entry(key, json)?,
                        None => map.serialize_entry(key, &field.value)?,
                    }
                }
                map.end()
            }
        }
        Compact(self, keys)
    }
}

impl Index<&str> for ObservationFields {
    type Output = Value;
    fn index(&self, key: &str) -> &Value {
        &self.0[key].value
    }
}
impl PartialEq for ObservationFields {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || self.iter().eq(other.iter())
    }
}
impl Serialize for ObservationFields {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map(self.0.iter().map(|(key, field)| (key.as_ref(), field.as_ref())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn retained_snapshots_share_untouched_fields_and_preserve_exact_bytes() {
        let mut fields = ObservationFields::default();
        fields.set("people".into(), json!([{"名":"字\\\""}, [], {}, null, false, 1.0e-220, -0.0, 2]));
        fields.set("x".into(), json!(1));
        let before = fields.clone();
        let expected = serde_json::to_vec(&fields.to_owned_map()).unwrap();
        assert_eq!(serde_json::to_vec(&before).unwrap(), expected);
        assert_eq!(serde_json::to_vec(&before.compact_json()).unwrap(), expected);
        fields.set("x".into(), json!(2));
        assert!(std::ptr::eq(&before["people"], &fields["people"]));
        assert_eq!(before["x"], 1);
        assert_eq!(fields["x"], 2);
        assert_eq!(serde_json::to_vec(&fields.compact_json()).unwrap(), serde_json::to_vec(&fields).unwrap());
        fields.clear();
        assert_eq!(serde_json::to_vec(&before.compact_json()).unwrap(), expected);
    }

    #[test]
    fn kept_json_writes_the_plain_bytes_and_pretty_json_expands_it() {
        let mut fields = ObservationFields::default();
        fields.set("long".into(), json!("長".repeat(400)));
        fields.set("object".into(), json!({"a":1,"b":[1.5,-0.0],"c":{},"d":null,"e":"字\n\"\\","f":1.0e-220,"g":true,"h":2}));
        fields.set("small".into(), json!([1, 2]));
        let plain = fields.to_owned_map();
        for _ in 0..2 {
            assert_eq!(serde_json::to_vec(&fields).unwrap(), serde_json::to_vec(&plain).unwrap());
            assert_eq!(crate::pretty_json(&fields).unwrap(), serde_json::to_string_pretty(&plain).unwrap());
            assert_eq!(serde_json::to_value(&fields).unwrap(), serde_json::to_value(&plain).unwrap());
        }
        assert!(fields.0["object"].compact.get().is_some() && fields.0["long"].compact.get().is_some());
        assert!(fields.0["small"].compact.get().is_none(), "small values are not kept");
        let kept = fields.clone();
        fields.set("object".into(), json!({"replaced": true}));
        assert_eq!(serde_json::to_vec(&fields).unwrap(), serde_json::to_vec(&fields.to_owned_map()).unwrap());
        assert_eq!(serde_json::to_vec(&kept).unwrap(), serde_json::to_vec(&plain).unwrap());
    }
}
