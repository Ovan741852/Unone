//! Values that every frame's observation shows but that rarely change.
use std::{
    cell::Cell,
    fmt,
    ops::Deref,
    sync::{Arc, OnceLock},
};

use serde::{Serialize, Serializer};
use serde_json::value::RawValue;

/// A value many observations share, like the scene's particle definitions or
/// shader materials (most of a large observation's bytes, changed only by a
/// scene load or an explicit edit).
///
/// Cloning shares it, so observing it costs a pointer copy. It keeps its
/// canonical JSON once written, so serializing it again copies those bytes
/// instead of encoding every entry. `Shared::make_mut` gives a private copy
/// to change and forgets the kept JSON; there is no other way to change it.
/// The bytes written are exactly the compact JSON of the value; write pretty
/// JSON with [`pretty_json`], which encodes it afresh.
pub struct Shared<T>(Arc<Inner<T>>);

#[derive(Clone)]
struct Inner<T> {
    value: T,
    json: OnceLock<Box<RawValue>>,
}

impl<T> Shared<T> {
    pub fn new(value: T) -> Self {
        Self(Arc::new(Inner { value, json: OnceLock::new() }))
    }

    /// Whether both share one value (no copy was made since one was cloned).
    pub fn ptr_eq(left: &Self, right: &Self) -> bool {
        Arc::ptr_eq(&left.0, &right.0)
    }
}

impl<T: Clone> Shared<T> {
    /// The value to change: copied first if anything else shares it.
    pub fn make_mut(this: &mut Self) -> &mut T {
        let inner = Arc::make_mut(&mut this.0);
        inner.json = OnceLock::new();
        &mut inner.value
    }
}

impl<T> Deref for Shared<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0.value
    }
}

impl<T> Clone for Shared<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T: Default> Default for Shared<T> {
    fn default() -> Self {
        Self::new(T::default())
    }
}

impl<T> From<T> for Shared<T> {
    fn from(value: T) -> Self {
        Self::new(value)
    }
}

impl<T: fmt::Debug> fmt::Debug for Shared<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.value.fmt(f)
    }
}

impl<T: PartialEq> PartialEq for Shared<T> {
    fn eq(&self, other: &Self) -> bool {
        Self::ptr_eq(self, other) || self.0.value == other.0.value
    }
}

thread_local! {
    static EXPAND: Cell<bool> = const { Cell::new(false) };
}

/// Pretty JSON of `value`. Kept JSON is compact, and a pretty printer would
/// copy it as one line, so every [`Shared`] and every kept observation value
/// ([`crate::ObservationFields`]) inside is encoded afresh here.
pub fn pretty_json<T: Serialize + ?Sized>(value: &T) -> serde_json::Result<String> {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            EXPAND.with(|expand| expand.set(self.0));
        }
    }
    let _restore = Restore(EXPAND.with(|expand| expand.replace(true)));
    serde_json::to_string_pretty(value)
}

/// Whether [`pretty_json`] is writing: kept JSON is then encoded afresh.
pub(crate) fn expanding() -> bool {
    EXPAND.with(Cell::get)
}

impl<T: Serialize> Serialize for Shared<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if expanding() {
            return self.0.value.serialize(serializer);
        }
        if let Some(json) = self.0.json.get() {
            return json.serialize(serializer);
        }
        match serde_json::value::to_raw_value(&self.0.value) {
            Ok(json) => self.0.json.get_or_init(|| json).serialize(serializer),
            // Let the caller's serializer report the same failure it would have.
            Err(_) => self.0.value.serialize(serializer),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Shared, pretty_json};
    use std::collections::BTreeMap;

    #[test]
    fn writes_the_bytes_the_value_would_and_forgets_them_when_changed() {
        let mut shared = Shared::new(BTreeMap::from([("b".to_string(), 0.1 + 0.2), ("a".to_string(), -0.0)]));
        let plain = serde_json::to_string(&*shared).unwrap();
        assert_eq!(serde_json::to_string(&shared).unwrap(), plain);
        assert_eq!(serde_json::to_string(&shared).unwrap(), plain, "kept bytes");
        let observed = shared.clone();
        Shared::make_mut(&mut shared).insert("c".into(), 1.5);
        assert!(!Shared::ptr_eq(&shared, &observed));
        assert_eq!(serde_json::to_string(&observed).unwrap(), plain, "an earlier observation keeps its value");
        assert_eq!(serde_json::to_string(&shared).unwrap(), serde_json::to_string(&*shared).unwrap());
        assert_eq!(serde_json::to_value(&shared).unwrap(), serde_json::to_value(&*shared).unwrap());
    }

    #[test]
    fn pretty_json_prints_what_the_plain_value_would() {
        let shared = Shared::new(BTreeMap::from([("a".to_string(), vec![1.5, -0.0])]));
        let wrapped = BTreeMap::from([("registry", shared.clone())]);
        let plain = BTreeMap::from([("registry", (*shared).clone())]);
        assert_eq!(serde_json::to_string(&wrapped).unwrap(), serde_json::to_string(&plain).unwrap());
        assert_eq!(pretty_json(&wrapped).unwrap(), serde_json::to_string_pretty(&plain).unwrap());
        assert_eq!(serde_json::to_string(&wrapped).unwrap(), serde_json::to_string(&plain).unwrap(), "kept JSON again after");
    }
}
