//! Current-only immutable encoded UI lease. The canonical snapshot remains full;
//! candidates are private until the complete presentation envelope succeeds.
use serde::Serialize;
use std::{cell::RefCell, collections::HashMap, sync::Arc};

pub(super) const MAX_ENCODED_BYTES: usize = 64 * 1024 * 1024;

#[derive(Clone)]
struct Lease {
    revision: u64,
    bytes: Arc<Vec<u8>>,
    children: Option<Arc<Children>>,
}
/// Where a screen's direct children sit in its compact serde JSON. The bytes
/// before the first child and after the last one hold every other root field.
struct Children {
    open: usize,
    close: usize,
    spans: Vec<(usize, usize)>,
}
/// Fewer children parse about as fast as they compare.
const MIN_DELTA_CHILDREN: usize = 8;
const MAX_DELTA_CHILDREN: usize = 4096;

/// Spans of `{"kind":"screen",...,"children":[{..},{..}],...}`'s children, found
/// by depth over trusted compact serde output. Anything else has no spans.
fn children_of(bytes: &[u8]) -> Option<Children> {
    if !bytes.starts_with(br#"{"kind":"screen","#) {
        return None;
    }
    let open = root_children_start(bytes)?;
    let mut spans = Vec::new();
    let mut at = open;
    loop {
        match *bytes.get(at)? {
            b']' => return Some(Children { open, close: at, spans }),
            b',' => at += 1,
            b'{' => {
                if spans.len() >= MAX_DELTA_CHILDREN {
                    return None;
                }
                let start = at;
                at = object_end(bytes, start)?;
                spans.push((start, at));
            }
            _ => return None,
        }
    }
}
/// Offset just past the root's own `"children":[` key, at depth 1 outside any string.
fn root_children_start(bytes: &[u8]) -> Option<usize> {
    const KEY: &[u8] = b"\"children\":[";
    let (mut depth, mut quoted, mut escaped) = (0usize, false, false);
    let mut at = 0;
    loop {
        let byte = *bytes.get(at)?;
        if quoted {
            if escaped {
                escaped = false
            } else if byte == b'\\' {
                escaped = true
            } else if byte == b'"' {
                quoted = false
            }
        } else if byte == b'"' {
            if depth == 1 && bytes[at..].starts_with(KEY) {
                return Some(at + KEY.len());
            }
            quoted = true
        } else if byte == b'{' || byte == b'[' {
            depth += 1
        } else if byte == b'}' || byte == b']' {
            depth = depth.checked_sub(1)?
        }
        at += 1;
    }
}
/// Offset just past the object that opens at `start`; quoted braces and
/// brackets do not count.
fn object_end(bytes: &[u8], start: usize) -> Option<usize> {
    let (mut depth, mut quoted, mut escaped) = (0usize, false, false);
    let mut at = start;
    loop {
        let byte = *bytes.get(at)?;
        at += 1;
        if quoted {
            if escaped {
                escaped = false
            } else if byte == b'\\' {
                escaped = true
            } else if byte == b'"' {
                quoted = false
            }
        } else if byte == b'"' {
            quoted = true
        } else if byte == b'{' || byte == b'[' {
            depth += 1
        } else if byte == b'}' || byte == b']' {
            depth -= 1;
            if depth == 0 {
                return Some(at);
            }
        }
    }
}
/// How the children of a new generation come from those of generation `base`.
#[derive(Serialize)]
struct Delta {
    base: String,
    count: usize,
    /// Runs `(place, place before, length)` of the children that did not change.
    kept: Vec<(usize, usize, usize)>,
    /// The bytes of each gap between those runs: its children, comma separated.
    changed: Vec<(usize, usize)>,
}
#[derive(Default)]
struct State {
    epoch: u64,
    revision: u64,
    current: Option<Lease>,
}
thread_local! { static CURRENT:RefCell<State>=RefCell::new(State::default()); }

#[derive(Serialize)]
struct Memory {
    offset: usize,
    byte_length: usize,
}
/// Children of `next` that are byte for byte children of `previous` (the same
/// screen root), wherever they stood: one more in the middle moves the rest and
/// changes none of them. None when nothing is left of the previous ones.
fn delta(previous: &Lease, next: &[u8], children: &Children, base_offset: usize) -> Option<Delta> {
    let old = previous.children.as_ref()?;
    let old_bytes = previous.bytes.as_slice();
    if children.spans.len() < MIN_DELTA_CHILDREN
        || old_bytes[..old.open] != next[..children.open]
        || old_bytes[old.close..] != next[children.close..]
    {
        return None;
    }
    let mut before: HashMap<&[u8], usize> =
        old.spans.iter().enumerate().map(|(index, &(start, end))| (&old_bytes[start..end], index)).collect();
    let (mut kept, mut changed) = (Vec::<(usize, usize, usize)>::new(), Vec::<(usize, usize)>::new());
    let mut in_gap = false;
    for (index, &(start, end)) in children.spans.iter().enumerate() {
        // Taken out: a child of the previous screen stands in one place of the next.
        let from = before.remove(&next[start..end]);
        match (from, kept.last_mut(), changed.last_mut()) {
            (Some(from), Some(run), _) if !in_gap && run.1 + run.2 == from => run.2 += 1,
            (Some(from), ..) => kept.push((index, from, 1)),
            (None, _, Some(gap)) if in_gap => gap.1 = base_offset + end,
            (None, ..) => changed.push((base_offset + start, base_offset + end)),
        }
        in_gap = from.is_none();
    }
    (!kept.is_empty()).then(|| Delta { base: previous.revision.to_string(), count: children.spans.len(), kept, changed })
}
#[derive(Serialize)]
struct Descriptor {
    format: &'static str,
    epoch: String,
    revision: String,
    memory: Memory,
    #[serde(skip_serializing_if = "Option::is_none")]
    delta: Option<Delta>,
}
#[derive(Serialize)]
pub(super) struct Prepared {
    #[serde(skip_serializing_if = "Option::is_none")]
    ui_tree_transport: Option<Descriptor>,
    #[serde(skip)]
    epoch: u64,
    #[serde(skip)]
    revision: u64,
    #[serde(skip)]
    lease: Option<Lease>,
    #[serde(skip)]
    releases_large_bytes: bool,
}

/// `encoded` is the exact UI value span captured from trusted canonical serde
/// output, not a second serialization, caller identity or cached Rust UiTree.
pub(super) fn prepare(encoded: Option<&[u8]>, epoch: u64) -> Result<Prepared, String> {
    if epoch == 0 {
        return Err("UI_TREE_TRANSPORT_EPOCH_INVALID".into());
    }
    CURRENT.with(|cell| {
        let current = cell.borrow();
        let previous_revision = if current.epoch == epoch { current.revision } else { 0 };
        let eligible = encoded.filter(|bytes| !bytes.is_empty() && bytes.len() <= MAX_ENCODED_BYTES);
        let lease = match eligible {
            Some(bytes) => {
                if let Some(old) = current.current.as_ref().filter(|_| current.epoch == epoch)
                    && old.bytes.as_slice() == bytes
                {
                    Some(old.clone())
                } else {
                    Some(Lease {
                        revision: previous_revision.checked_add(1).ok_or("UI_TREE_TRANSPORT_REVISION_LIMIT")?,
                        // Arc<Vec> transfers one owned allocation, without the
                        // transient second byte buffer of Vec -> Arc<[u8]>.
                        bytes: Arc::new(bytes.to_vec()),
                        children: children_of(bytes).map(Arc::new),
                    })
                }
            }
            None => None,
        };
        let revision = lease.as_ref().map_or(previous_revision, |lease| lease.revision);
        let releases_large_bytes = current.current.as_ref().is_some_and(|old| {
            old.bytes.capacity() > 1024 * 1024 && lease.as_ref().is_none_or(|new| new.bytes.len() < old.bytes.capacity() / 4)
        });
        // A new generation of the same screen also names its changed children,
        // so the reader keeps the decoded rest of the previous generation.
        let previous = current.current.as_ref().filter(|old| current.epoch == epoch && old.revision == previous_revision);
        let descriptor = lease.as_ref().map(|lease| {
            let offset = lease.bytes.as_ptr() as usize;
            let delta = match (previous, lease.children.as_ref()) {
                (Some(old), Some(children)) if old.revision != lease.revision => delta(old, &lease.bytes, children, offset),
                _ => None,
            };
            Descriptor {
                format: "ui-tree-memory-v1",
                epoch: epoch.to_string(),
                revision: lease.revision.to_string(),
                memory: Memory { offset, byte_length: lease.bytes.len() },
                delta,
            }
        });
        Ok(Prepared { ui_tree_transport: descriptor, epoch, revision, lease, releases_large_bytes })
    })
}
impl Prepared {
    pub(super) fn has_lease(&self) -> bool {
        self.lease.is_some()
    }
    pub(super) fn releases_large_bytes(&self) -> bool {
        self.releases_large_bytes
    }
    pub(super) fn commit(self) {
        CURRENT.with(|cell| *cell.borrow_mut() = State { epoch: self.epoch, revision: self.revision, current: self.lease });
    }
}
/// Retire bytes, but never roll a revision back within the same runtime epoch.
pub(super) fn clear() -> bool {
    super::ui_node_encoding::clear();
    CURRENT.with(|cell| cell.borrow_mut().current.take().is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn descriptor(value: &Prepared) -> serde_json::Value {
        serde_json::to_value(value).unwrap()
    }
    fn revision(value: &Prepared) -> u64 {
        value.revision
    }
    #[test]
    fn unchanged_bytes_reuse_one_lease_and_failed_candidates_preserve_revision_and_old_bytes() {
        let first = prepare(Some(br#"{"kind":"screen","id":"one"}"#), 101).unwrap();
        let address = descriptor(&first)["ui_tree_transport"]["memory"]["offset"].clone();
        first.commit();
        let old = CURRENT.with(|v| Arc::downgrade(&v.borrow().current.as_ref().unwrap().bytes));
        for _ in 0..120 {
            let same = prepare(Some(br#"{"kind":"screen","id":"one"}"#), 101).unwrap();
            assert_eq!(descriptor(&same)["ui_tree_transport"]["memory"]["offset"], address);
            assert_eq!(revision(&same), 1);
            same.commit();
        }
        let failed = prepare(Some(br#"{"kind":"screen","id":"two"}"#), 101).unwrap();
        assert_eq!(revision(&failed), 2);
        drop(failed);
        let failed_clear = prepare(None, 101).unwrap();
        drop(failed_clear);
        CURRENT.with(|v| {
            let state = v.borrow();
            assert_eq!(state.revision, 1);
            assert_eq!(state.current.as_ref().unwrap().bytes.as_slice(), br#"{"kind":"screen","id":"one"}"#);
        });
        assert!(old.upgrade().is_some());
        prepare(Some(br#"{"kind":"screen","id":"two"}"#), 101).unwrap().commit();
        assert!(old.upgrade().is_none());
    }
    fn screen(id: &str, children: &[String]) -> Vec<u8> {
        format!(r#"{{"kind":"screen","id":"{id}","node":"n","children":[{}],"budget":{{"max_nodes":4096}}}}"#, children.join(","))
            .into_bytes()
    }
    fn child(i: usize, x: f64) -> String {
        format!(r#"{{"kind":"text","id":"c{i}","text":"名{i} \"}}]","rect":{{"x":{x},"y":0,"width":1,"height":1}}}}"#)
    }
    #[test]
    fn a_new_generation_of_the_same_screen_names_only_its_changed_children() {
        let base: Vec<String> = (0..10).map(|i| child(i, i as f64)).collect();
        let first = prepare(Some(&screen("s", &base)), 401).unwrap();
        assert!(descriptor(&first)["ui_tree_transport"].get("delta").is_none(), "nothing to compare with yet");
        first.commit();
        let mut moved = base.clone();
        moved[3] = child(3, 30.5);
        let bytes = screen("s", &moved);
        let next = prepare(Some(&bytes), 401).unwrap();
        let wire = descriptor(&next)["ui_tree_transport"].clone();
        assert_eq!(wire["delta"]["base"], "1");
        assert_eq!(wire["delta"]["count"], 10);
        let gaps = |wire: &serde_json::Value, bytes: &[u8]| -> Vec<String> {
            let offset = wire["memory"]["offset"].as_u64().unwrap() as usize;
            let at = |value: &serde_json::Value| value.as_u64().unwrap() as usize - offset;
            let changed = wire["delta"]["changed"].as_array().unwrap();
            changed.iter().map(|gap| String::from_utf8(bytes[at(&gap[0])..at(&gap[1])].to_vec()).unwrap()).collect()
        };
        assert_eq!(wire["delta"]["kept"], serde_json::json!([[0, 0, 3], [4, 4, 6]]));
        assert_eq!(gaps(&wire, &bytes), [moved[3].clone()], "spans skip quoted braces and brackets");
        next.commit();
        // An unchanged generation keeps its lease and needs no delta.
        let same = prepare(Some(&bytes), 401).unwrap();
        assert_eq!(revision(&same), 2);
        assert!(descriptor(&same)["ui_tree_transport"].get("delta").is_none());
        same.commit();
        // Another root field, or no child left, publishes the whole tree.
        let renamed = prepare(Some(&screen("other", &moved)), 401).unwrap();
        assert!(descriptor(&renamed)["ui_tree_transport"].get("delta").is_none());
        drop(renamed);
        let mostly: Vec<String> = (0..10).map(|i| child(i, 100.0)).collect();
        let churn = prepare(Some(&screen("s", &mostly)), 401).unwrap();
        assert!(descriptor(&churn)["ui_tree_transport"].get("delta").is_none());
        drop(churn);
        // A grown screen lists its new children as changed.
        let mut grown = moved.clone();
        grown.push(child(10, 10.0));
        let longer = prepare(Some(&screen("s", &grown)), 401).unwrap();
        let wire = descriptor(&longer)["ui_tree_transport"].clone();
        assert_eq!(wire["delta"]["count"], 11);
        assert_eq!(wire["delta"]["kept"], serde_json::json!([[0, 0, 10]]));
        // Two new ones in the middle, one gone, two that changed places: the others stay what they were.
        let mut shifted = moved.clone();
        shifted.splice(2..3, [child(20, 1.0), child(21, 2.0)]);
        shifted.swap(9, 10);
        let bytes = screen("s", &shifted);
        let other = prepare(Some(&bytes), 401).unwrap();
        let wire = descriptor(&other)["ui_tree_transport"].clone();
        assert_eq!(wire["delta"]["kept"], serde_json::json!([[0, 0, 2], [4, 3, 5], [9, 9, 1], [10, 8, 1]]));
        assert_eq!(gaps(&wire, &bytes), [format!("{},{}", shifted[2], shifted[3])]);
        drop(other);
        // The same child twice comes from one place once.
        let mut twice = moved.clone();
        twice.push(moved[0].clone());
        let doubled = prepare(Some(&screen("s", &twice)), 401).unwrap();
        assert_eq!(descriptor(&doubled)["ui_tree_transport"]["delta"]["kept"], serde_json::json!([[0, 0, 10]]));
        drop(doubled);
        // Small screens are parsed whole.
        let small: Vec<String> = (0..4).map(|i| child(i, 0.0)).collect();
        prepare(Some(&screen("s", &small)), 402).unwrap().commit();
        let mut small2 = small.clone();
        small2[0] = child(0, 1.0);
        assert!(descriptor(&prepare(Some(&screen("s", &small2)), 402).unwrap())["ui_tree_transport"].get("delta").is_none());
        assert!(children_of(br#"{"kind":"image"}"#).is_none());
        assert!(children_of(br#"{"kind":"screen","id":"s","children":[{"a":[1}]}"#).is_none());
    }
    #[test]
    fn clear_disable_and_new_epoch_do_not_alias_generations() {
        prepare(Some(b"{}"), 201).unwrap().commit();
        assert_eq!(revision(&prepare(Some(b"{}"), 201).unwrap()), 1);
        prepare(None, 201).unwrap().commit();
        let next = prepare(Some(b"{}"), 201).unwrap();
        assert_eq!(revision(&next), 2);
        next.commit();
        clear();
        let next = prepare(Some(b"{}"), 201).unwrap();
        assert_eq!(revision(&next), 3);
        next.commit();
        let next = prepare(Some(b"{}"), 202).unwrap();
        assert_eq!(revision(&next), 1);
        next.commit();
        clear();
        CURRENT.with(|v| {
            let state = v.borrow();
            assert!(state.current.is_none());
            assert_eq!(state.revision, 1);
        });
    }
    #[test]
    fn escaped_output_over_64_mib_falls_back_and_retires_only_on_commit() {
        prepare(Some(b"{}"), 301).unwrap().commit();
        let old = CURRENT.with(|v| Arc::downgrade(&v.borrow().current.as_ref().unwrap().bytes));
        let text = "\u{1}".repeat(MAX_ENCODED_BYTES / 6 + 1);
        assert!(text.len() < MAX_ENCODED_BYTES);
        let encoded = serde_json::to_vec(&text).unwrap();
        assert!(encoded.len() > MAX_ENCODED_BYTES);
        let fallback = prepare(Some(&encoded), 301).unwrap();
        assert!(!fallback.has_lease());
        assert!(descriptor(&fallback).get("ui_tree_transport").is_none());
        assert!(old.upgrade().is_some());
        fallback.commit();
        assert!(old.upgrade().is_none());
        let restored = prepare(Some(b"{}"), 301).unwrap();
        assert_eq!(revision(&restored), 2);
        restored.commit();
    }
}
