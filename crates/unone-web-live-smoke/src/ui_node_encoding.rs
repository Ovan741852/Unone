//! The published screen's direct children, encoded once each: a child that equals the one at its place in the
//! generation before writes the same JSON again. A game draws a whole screen when one thing on it moves.
use serde_json::value::{RawValue, to_raw_value};
use std::{cell::RefCell, sync::Arc};
use unone_engine::UiTree;

pub(super) struct Encoded {
    tree: Arc<UiTree>,
    pub(super) children: Vec<Arc<RawValue>>,
}
impl Encoded {
    pub(super) fn tree(&self) -> &UiTree {
        &self.tree
    }
}
thread_local! { static KEPT: RefCell<Option<Arc<Encoded>>> = const { RefCell::new(None) }; }

/// Equality takes -0.0 for 0.0, so a caller that publishes a digest of the exact bytes encodes the tree whole instead.
pub(super) fn encode(tree: &Arc<UiTree>) -> Result<Arc<Encoded>, String> {
    let before = KEPT.with(|kept| kept.borrow().clone());
    if let Some(before) = before.as_ref().filter(|before| Arc::ptr_eq(&before.tree, tree)) {
        return Ok(before.clone());
    }
    let mut children = Vec::with_capacity(tree.children.len());
    for (index, node) in tree.children.iter().enumerate() {
        let same = before.as_ref().filter(|before| before.tree.children.get(index) == Some(node));
        children.push(match same {
            Some(before) => before.children[index].clone(),
            None => Arc::from(to_raw_value(node).map_err(|error| error.to_string())?),
        });
    }
    let encoded = Arc::new(Encoded { tree: tree.clone(), children });
    KEPT.with(|kept| *kept.borrow_mut() = Some(encoded.clone()));
    Ok(encoded)
}
pub(super) fn clear() {
    KEPT.with(|kept| *kept.borrow_mut() = None);
}
