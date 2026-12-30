//! Subtree reuse for `ui.setRoot`: a republish costs the nodes that changed,
//! not the whole tree.
//!
//! A publication usually repeats most of the one before, and the UI package
//! hands back the very same frozen table for a node built the same way. Every
//! frozen node of an accepted publication whose descendants are all frozen too
//! is kept as a [`Checked`] subtree: its parsed node, where it was checked, and
//! the counts the tree-wide checks need. The next publication that holds the
//! same table at the same place takes it as it is (the runtime's walk finds it
//! with [`UiReuse::lookup`]), converting and parsing only the rest.
//!
//! The result is the tree the full check
//! (`UiTree::try_from_json_for_viewport_with_resources`) builds from the same
//! input, because what that check looks at across nodes is kept exact:
//! - placement: a subtree is reused only at the viewport aspect, nesting depth
//!   and coordinate space (stage or scroll content) it was checked in;
//! - retained image batches: only while every content it draws keeps the
//!   revision it was checked against;
//! - capacity: each subtree keeps its node, string byte, retained quad and
//!   Lua value counts, so the totals count it;
//! - ids: a reused subtree comes from the last tree built here, whose ids were
//!   unique; [`UiReuse::build`] proves the new tree's are with the ledger below,
//!   visiting only the changed nodes and the reused subtrees' ancestors;
//! - `background_for` scopes that name a component above a subtree are checked
//!   again against the new ancestors;
//! - a following component checks every node below it, reused ones included.
//!
//! A frozen table never changes, so its subtree needs no other check. A live
//! virtual list handle is mutable, so no subtree that holds one is kept.
//! Whatever this build cannot prove, and every error, returns None: the caller
//! then runs the full check, which reports the error as it always has. Only an
//! accepted publication changes what is kept.
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::rc::{Rc, Weak};

use serde_json::{Map, Value};

use super::background::{check_background, fits};
use super::capacity::{node_capacity, requested_node_limit};
use super::image_batch::Resources;
use super::parse::{Parser, Scope, ensure_non_empty};
use super::raw::{RawUiNode, RawUiTree, refuse_null_fields};
use super::tree::checked_aspect;
use super::{UiBackgroundScope, UiNode, UiRect, UiTree, ui_contract};

/// A node and everything below it as an accepted publication checked it.
pub(crate) struct Checked {
    node: UiNode,
    aspect: f64,
    depth: usize,
    local: bool,
    /// Retained image batch contents drawn below, with the revisions checked.
    contents: Box<[(String, u64)]>,
    counts: Counts,
    /// Lua values the conversion counted for the subtree.
    values: usize,
    /// `background_for` scopes below that name a component above this node,
    /// with the rect of the node that declares each.
    backgrounds: Box<[(String, UiRect)]>,
    children: Box<[Rc<Checked>]>,
    /// The checked node above this one in the last tree built, if any.
    parent: RefCell<Weak<Checked>>,
    /// The build attempt that last took this subtree as it is.
    used: Cell<u64>,
    alive: Rc<Cell<usize>>,
    /// The frozen table this subtree was built from, kept so its address
    /// names nothing else while this is cached.
    _table: Box<dyn Any>,
}

impl Checked {
    /// The node, when this subtree was checked for this aspect and place.
    pub(super) fn node_at(&self, aspect: f64, scope: Scope) -> Option<&UiNode> {
        (self.aspect == aspect && self.depth == scope.depth && self.local == scope.local).then_some(&self.node)
    }

    /// Lua values the conversion budget counts for the subtree.
    pub(crate) fn values(&self) -> usize {
        self.values
    }
}

impl Drop for Checked {
    fn drop(&mut self) {
        self.alive.set(self.alive.get() - 1);
    }
}

impl fmt::Debug for Checked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Checked").field("id", &self.node.id()).field("nodes", &self.counts.nodes).finish_non_exhaustive()
    }
}

/// What a subtree adds to the tree-wide counts. Adds saturate like the full
/// check's.
#[derive(Debug, Clone, Copy, Default)]
struct Counts {
    /// UI nodes.
    nodes: usize,
    /// What the capacity guard counts: nodes with inline image quads, and
    /// string bytes.
    capacity: usize,
    bytes: usize,
    /// Quads and asset bytes of retained image batch contents, for every
    /// instance.
    retained: usize,
    retained_bytes: usize,
}

impl Counts {
    fn add(&mut self, other: &Self) {
        self.nodes = self.nodes.saturating_add(other.nodes);
        self.capacity = self.capacity.saturating_add(other.capacity);
        self.bytes = self.bytes.saturating_add(other.bytes);
        self.retained = self.retained.saturating_add(other.retained);
        self.retained_bytes = self.retained_bytes.saturating_add(other.retained_bytes);
    }

    /// Whether a tree of these counts is within its node limit and the string limit.
    fn fits(&self, limit: usize) -> bool {
        let max_bytes = ui_contract().max_string_bytes;
        self.capacity.saturating_add(self.retained) <= limit && self.bytes.saturating_add(self.retained_bytes) <= max_bytes
    }
}

/// A published screen as the runtime's walk hands it over: the root's own
/// fields and its children.
pub(crate) struct UiSource {
    pub(crate) fields: Map<String, Value>,
    pub(crate) children: Vec<SourceNode>,
}

pub(crate) enum SourceNode {
    /// Converted this time.
    Fresh(FreshNode),
    /// The same frozen table at the same place as in the last tree built.
    Reused(Rc<Checked>),
}

pub(crate) struct FreshNode {
    /// The node's own fields, as `ui_value_to_json` converts them, without
    /// `children`.
    pub(crate) fields: Map<String, Value>,
    pub(crate) children: Option<Vec<SourceNode>>,
    /// Lua values converted for the node and everything below it.
    pub(crate) values: usize,
    /// The node's table and its address, when it and everything below it is
    /// frozen: it is kept once the publication is accepted.
    pub(crate) table: Option<(usize, Box<dyn Any>)>,
}

/// How a publication was built: nodes converted and parsed, and nodes taken
/// from reused subtrees.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ReuseCounts {
    pub(crate) parsed: usize,
    pub(crate) reused: usize,
}

/// The checked subtrees of the last tree built here, by table and by id.
#[derive(Default)]
pub(crate) struct UiReuse {
    by_table: HashMap<usize, Weak<Checked>>,
    by_id: HashMap<String, Weak<Checked>>,
    /// The outermost checked subtrees of the last tree built; they hold the
    /// ones below them.
    live: Vec<Rc<Checked>>,
    attempts: u64,
    alive: Rc<Cell<usize>>,
}

impl UiReuse {
    /// The subtree checked from the frozen table at `table`, when it holds at
    /// this aspect and place with the current image batch resources.
    pub(crate) fn lookup(&self, table: usize, aspect: f64, depth: usize, local: bool, resources: &Resources) -> Option<Rc<Checked>> {
        let checked = self.by_table.get(&table)?.upgrade()?;
        let current = checked.contents.iter().all(|(id, revision)| resources.get(id).is_some_and(|r| r.revision() == *revision));
        (checked.aspect == aspect && checked.depth == depth && checked.local == local && current).then_some(checked)
    }

    /// The tree the full check builds from the same input, or None when it
    /// cannot be proven here; nothing kept changes unless it is built.
    pub(crate) fn build(&mut self, source: UiSource, aspect: f64, resources: &Resources) -> Option<(UiTree, ReuseCounts)> {
        self.attempts += 1;
        let aspect = checked_aspect(aspect).ok()?;
        let UiSource { fields, children } = source;
        if children.is_empty() {
            return None;
        }
        let (mut raw, root_bytes, limit) = read_root(fields)?;
        let mut raws = Vec::with_capacity(children.len());
        let mut shapes = Vec::with_capacity(children.len());
        for child in children {
            let (raw, shape) = prepare(child, 1)?;
            raws.push(raw);
            shapes.push(shape);
        }
        raw.children = raws;
        let children = Parser::reusing(aspect, resources).nodes(raw.children, Scope::TOP).ok()?;

        let mut build = Build {
            aspect,
            resources,
            alive: Rc::clone(&self.alive),
            ids: HashSet::new(),
            units: Vec::new(),
            made: Vec::new(),
            live: Vec::new(),
            counts: ReuseCounts::default(),
        };
        let mut total = Counts { bytes: root_bytes, ..Counts::default() };
        let mut ancestors = Vec::new();
        for (node, shape) in children.iter().zip(shapes) {
            let settled = build.settle(node, shape, Scope::TOP, &mut ancestors)?;
            total.add(&settled.counts);
            build.live.extend(settled.checked);
        }
        if !total.fits(limit) || !self.ids_unique(&build) {
            return None;
        }
        let Build { units, made, live, counts, ids, .. } = build;
        drop((ids, ancestors));
        self.keep(units, made, live);
        let tree = UiTree {
            viewport_aspect: aspect,
            string_bytes: total.bytes,
            publication: 0,
            kind: raw.kind,
            id: raw.id,
            node: raw.node,
            children,
            budget: raw.budget,
        };
        Some((tree, counts))
    }

    /// Whether the ids of the tree just settled are unique. Each reused
    /// subtree comes from the last tree built, whose ids were unique, so the
    /// new tree's are when no subtree is taken twice or inside another one
    /// taken too, no new id repeats another, and no new id is one a taken
    /// subtree holds. Every checked node of the last tree is indexed by its
    /// id, so that last test walks up from the one node that had the id.
    fn ids_unique(&self, build: &Build<'_, '_>) -> bool {
        let stamp = self.attempts;
        for unit in &build.units {
            if unit.used.get() == stamp {
                return false;
            }
            unit.used.set(stamp);
        }
        let taken = |checked: Rc<Checked>| {
            let mut at = Some(checked);
            while let Some(checked) = at {
                if checked.used.get() == stamp {
                    return true;
                }
                at = checked.parent.borrow().upgrade();
            }
            false
        };
        let nested = build.units.iter().any(|unit| unit.parent.borrow().upgrade().is_some_and(taken));
        !nested && !build.ids.iter().any(|id| self.by_id.get(*id).and_then(Weak::upgrade).is_some_and(taken))
    }

    /// Keeps the checked subtrees of the tree just built, in place of the
    /// last one's.
    fn keep(&mut self, units: Vec<Rc<Checked>>, made: Vec<(usize, Rc<Checked>)>, live: Vec<Rc<Checked>>) {
        for unit in &units {
            *unit.parent.borrow_mut() = Weak::new();
        }
        for (table, checked) in &made {
            for child in checked.children.iter() {
                *child.parent.borrow_mut() = Rc::downgrade(checked);
            }
            self.by_table.insert(*table, Rc::downgrade(checked));
            self.by_id.insert(checked.node.id().to_owned(), Rc::downgrade(checked));
        }
        drop(made);
        self.live = live;
        // Subtrees the new tree left out are gone; forget them once they
        // outnumber the ones kept.
        if self.by_table.len() > 2 * self.alive.get() + 64 {
            self.by_table.retain(|_, checked| checked.strong_count() > 0);
            self.by_id.retain(|_, checked| checked.strong_count() > 0);
        }
    }
}

/// A node of the tree being built, beside the `RawUiNode` the parser takes.
enum Shape {
    Fresh { counts: Counts, values: usize, table: Option<(usize, Box<dyn Any>)>, children: Vec<Shape> },
    Reused(Rc<Checked>),
}

/// Reads and checks a tree's root without its children: with its own string bytes and the tree's node limit.
fn read_root(fields: serde_json::Map<String, Value>) -> Option<(RawUiTree, usize, usize)> {
    let mut root = Value::Object(fields);
    refuse_null_fields(&root).ok()?;
    let limit = requested_node_limit(&root).ok()?;
    let (_, bytes) = node_capacity(&root, 0).ok()?;
    root["children"] = Value::Array(Vec::new());
    let raw: RawUiTree = serde_json::from_value(root).ok()?;
    if raw.kind != "screen" {
        return None;
    }
    ensure_non_empty("root id", &raw.id).ok()?;
    ensure_non_empty("root node", &raw.node).ok()?;
    Some((raw, bytes, limit))
}

/// One source node as a raw node for the parser, with the checks the full
/// path runs on its JSON before typed parsing: no null field, and its share of
/// the capacity counts.
fn prepare(source: SourceNode, depth: usize) -> Option<(RawUiNode, Shape)> {
    let FreshNode { fields, children, values, table } = match source {
        SourceNode::Reused(checked) => return Some((RawUiNode::reused(Rc::clone(&checked)), Shape::Reused(checked))),
        SourceNode::Fresh(fresh) => fresh,
    };
    let fields = Value::Object(fields);
    refuse_null_fields(&fields).ok()?;
    let (capacity, bytes) = node_capacity(&fields, depth).ok()?;
    let mut raw: RawUiNode = serde_json::from_value(fields).ok()?;
    let mut shapes = Vec::new();
    if let Some(children) = children {
        let mut raws = Vec::with_capacity(children.len());
        shapes.reserve(children.len());
        for child in children {
            let (child, shape) = prepare(child, depth + 1)?;
            raws.push(child);
            shapes.push(shape);
        }
        raw.children = Some(raws);
    }
    let counts = Counts { nodes: 1, capacity, bytes, ..Counts::default() };
    Some((raw, Shape::Fresh { counts, values, table, children: shapes }))
}

/// The tree-wide checks of one build over the parsed nodes.
struct Build<'n, 'r> {
    aspect: f64,
    resources: &'r Resources,
    /// How many checked subtrees exist, for `UiReuse::keep`.
    alive: Rc<Cell<usize>>,
    /// Ids of the nodes parsed this time.
    ids: HashSet<&'n str>,
    /// Subtrees taken as they are.
    units: Vec<Rc<Checked>>,
    /// Subtrees checked this time, with their tables' addresses.
    made: Vec<(usize, Rc<Checked>)>,
    /// The outermost checked subtrees of the new tree.
    live: Vec<Rc<Checked>>,
    counts: ReuseCounts,
}

/// What a settled node hands the node above it.
struct Settled {
    checked: Option<Rc<Checked>>,
    counts: Counts,
    contents: Vec<(String, u64)>,
    backgrounds: Vec<(String, UiRect)>,
}

/// A node and what is below it, while it is being settled.
struct Below {
    counts: Counts,
    contents: Vec<(String, u64)>,
    backgrounds: Vec<(String, UiRect)>,
    /// The checked subtrees right below the node.
    kept: Vec<Rc<Checked>>,
    /// Whether those are all of its children.
    whole: bool,
}

impl Below {
    /// The node alone.
    fn of(node: &UiNode, mut counts: Counts, resources: &Resources) -> Option<Self> {
        let mut contents = Vec::new();
        let mut backgrounds = Vec::new();
        if let Some(UiBackgroundScope::Component { component }) = node.background_for() {
            backgrounds.push((component.clone(), *node.rect()));
        }
        if let UiNode::ImageBatch { content: Some(id), .. } = node {
            let resource = resources.get(id)?;
            counts.retained = resource.quads().len();
            counts.retained_bytes = resource.asset_string_bytes();
            contents.push((id.clone(), resource.revision()));
        }
        Some(Self { counts, contents, backgrounds, kept: Vec::with_capacity(node.children().len()), whole: true })
    }

    /// Settles the node's children and adds what they hand up.
    fn settle<'n>(
        &mut self,
        build: &mut Build<'n, '_>,
        node: &'n UiNode,
        shapes: Vec<Shape>,
        scope: Scope,
        ancestors: &mut Vec<(&'n str, UiRect)>,
    ) -> Option<()> {
        let nodes = node.children();
        if nodes.len() != shapes.len() {
            return None;
        }
        for (child, shape) in nodes.iter().zip(shapes) {
            let settled = build.settle(child, shape, scope, ancestors)?;
            self.counts.add(&settled.counts);
            self.contents.extend(settled.contents);
            self.backgrounds.extend(settled.backgrounds);
            match settled.checked {
                Some(checked) => self.kept.push(checked),
                None => self.whole = false,
            }
        }
        Some(())
    }

    /// The node as a subtree a later build can take as it is.
    fn check(&mut self, node: &UiNode, scope: Scope, values: usize, table: Box<dyn Any>, build: &Build<'_, '_>) -> Rc<Checked> {
        self.contents.sort_unstable();
        self.contents.dedup();
        build.alive.set(build.alive.get() + 1);
        Rc::new(Checked {
            node: node.clone(),
            aspect: build.aspect,
            depth: scope.depth,
            local: scope.local,
            contents: self.contents.clone().into(),
            counts: self.counts,
            values,
            backgrounds: self.backgrounds.clone().into(),
            children: std::mem::take(&mut self.kept).into(),
            parent: RefCell::new(Weak::new()),
            used: Cell::new(0),
            alive: Rc::clone(&build.alive),
            _table: table,
        })
    }
}

impl<'n> Build<'n, '_> {
    /// Checks what the full path checks after parsing, for one node and what
    /// is below it, and keeps it when its table is frozen all the way down.
    fn settle(&mut self, node: &'n UiNode, shape: Shape, scope: Scope, ancestors: &mut Vec<(&'n str, UiRect)>) -> Option<Settled> {
        let (counts, values, table, shapes) = match shape {
            Shape::Reused(checked) => return self.take(checked, ancestors),
            Shape::Fresh { counts, values, table, children } => (counts, values, table, children),
        };
        if !self.ids.insert(node.id()) {
            return None;
        }
        self.counts.parsed += 1;
        check_background(node, ancestors, scope.local).ok()?;
        let mut below = Below::of(node, counts, self.resources)?;
        match node {
            UiNode::Component { id, rect, .. } => {
                ancestors.push((id, *rect));
                let settled = below.settle(self, node, shapes, scope.child(), ancestors);
                ancestors.pop();
                settled?;
                // Scopes naming this component are resolved here.
                below.backgrounds.retain(|(component, _)| component != id);
            }
            // Scroll content starts a coordinate space of its own, where every
            // scope below was resolved or refused.
            UiNode::ScrollView { .. } => below.settle(self, node, shapes, scope.scroll_content(), &mut Vec::new())?,
            _ => below.settle(self, node, shapes, scope.child(), ancestors)?,
        }
        let checked = match table {
            Some((address, table)) if below.whole => {
                let checked = below.check(node, scope, values, table, self);
                self.made.push((address, Rc::clone(&checked)));
                Some(checked)
            }
            _ => {
                self.live.append(&mut below.kept);
                None
            }
        };
        let Below { counts, contents, backgrounds, .. } = below;
        Some(Settled { checked, counts, contents, backgrounds })
    }

    /// A reused subtree: only the scopes it names above itself are checked
    /// again, against the new ancestors.
    fn take(&mut self, checked: Rc<Checked>, ancestors: &[(&'n str, UiRect)]) -> Option<Settled> {
        for (component, rect) in checked.backgrounds.iter() {
            let (_, bounds) = ancestors.iter().rev().find(|(id, _)| *id == component.as_str())?;
            if !fits(rect, bounds) {
                return None;
            }
        }
        self.counts.reused += checked.counts.nodes;
        self.units.push(Rc::clone(&checked));
        Some(Settled {
            counts: checked.counts,
            contents: checked.contents.to_vec(),
            backgrounds: checked.backgrounds.to_vec(),
            checked: Some(checked),
        })
    }
}
