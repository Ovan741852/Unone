//! How much of each UI tree `api.ui.setRoot` publishes repeats the tree
//! published before it. Counted only while someone measures: inside a
//! developer profile window, or through a headless run (`run`, `perf`, the
//! verify performance gate). Otherwise a publication pays one flag check.
//!
//! A game that rebuilds its whole screen every frame republishes mostly
//! unchanged nodes. The function profiler shows that work as slow functions,
//! which invites making the rebuild faster; these counts show it as work that
//! need not happen, and which part of the screen does it.

use std::collections::HashMap;

use crate::{
    performance::{MeshRewrite, PresentationChurn, UiChurnGroup, UiChurnReport},
    ui::{UiNode, UiTree},
};

/// Distinct groups kept; past it, unchanged nodes are counted but unlisted.
const MAX_GROUPS: usize = 1024;
/// Groups the report lists.
const TOP_GROUPS: usize = 5;

#[derive(Default)]
pub(super) struct UiChurn {
    counting: bool,
    /// Something counted at some point, so reports carry the counts.
    measured: bool,
    /// A profile window was opened: from then on only windows count, as only
    /// their frames are recorded (`record_frame`).
    windowed: bool,
    ticks: u64,
    publications: u64,
    skipped: u64,
    nodes: Tally,
    parsed: u64,
    reused: u64,
    groups: HashMap<String, Group>,
    unlisted_unchanged: u64,
    /// Each world mesh's revision and index bytes when last counted.
    meshes: HashMap<String, (u64, usize)>,
    /// Per mesh: frames rewritten with the same index bytes, and the bytes written.
    rewrites: HashMap<String, (u64, u64)>,
}

/// Meshes the report lists.
const TOP_MESHES: usize = 8;

#[derive(Default, Clone, Copy)]
struct Tally {
    published: u64,
    unchanged: u64,
    changed: u64,
    new: u64,
}

struct Group {
    example: String,
    nodes: Tally,
    instances: u64,
    /// Top-level nodes of this group in the publication `seen_in`.
    current: u64,
    seen_in: u64,
}

impl UiChurn {
    /// A profile window opens: counting starts over.
    pub fn start_window(&mut self) {
        *self = Self { counting: true, measured: true, windowed: true, ..Self::default() };
    }

    /// A profile window closes, or the update failing ended it: the counts
    /// stay as they are. A headless run keeps counting, as it keeps recording.
    pub fn stop_window(&mut self) {
        if self.windowed {
            self.counting = false;
        }
    }

    /// A headless run measures what it runs, unless a profile window owns
    /// the measurement.
    #[cfg(feature = "dev-tools")]
    pub fn measure_run(&mut self) {
        if !self.windowed {
            self.counting = true;
            self.measured = true;
        }
    }

    /// A frame completed with these world meshes.
    pub fn tick(&mut self, meshes: &std::collections::BTreeMap<String, crate::Geometry3D>) {
        if !self.counting {
            return;
        }
        self.ticks += 1;
        for (id, mesh) in meshes {
            let now = (mesh.revision, mesh.indices.len());
            let Some(seen) = self.meshes.get_mut(id) else {
                self.meshes.insert(id.clone(), now);
                continue;
            };
            if seen.0 != now.0 && seen.1 == now.1 {
                let rewrite = self.rewrites.entry(id.clone()).or_default();
                rewrite.0 += 1;
                rewrite.1 += (mesh.vertices.len() + mesh.indices.len()) as u64;
            }
            *seen = now;
        }
        if self.meshes.len() > meshes.len() {
            self.meshes.retain(|id, _| meshes.contains_key(id));
        }
    }

    #[cfg_attr(not(feature = "ui"), allow(dead_code))]
    pub fn counting(&self) -> bool {
        self.counting
    }

    /// `setRoot` was given the frozen root already published.
    #[cfg_attr(not(feature = "ui"), allow(dead_code))]
    pub fn skipped(&mut self) {
        if self.counting {
            self.skipped += 1;
        }
    }

    /// `next` replaces `previous` (none before the first publication).
    /// `built` is how many nodes were parsed and how many reused, when
    /// subtrees were reused; otherwise every node was parsed.
    #[cfg_attr(not(feature = "ui"), allow(dead_code))]
    pub fn publish(&mut self, previous: Option<&UiTree>, next: &UiTree, built: Option<(usize, usize)>) {
        if !self.counting {
            return;
        }
        self.publications += 1;
        let mut before = Previous { tree: previous, by_id: None };
        let siblings = previous.map_or(&[][..], |tree| &tree.children[..]);
        let published = self.nodes.published;
        for (at, child) in next.children.iter().enumerate() {
            let mut tally = Tally::default();
            tally.walk(child, siblings.get(at), &mut before);
            self.nodes.add(tally);
            self.group(child.id(), tally);
        }
        let (parsed, reused) = built.map_or((self.nodes.published - published, 0), |(parsed, reused)| (parsed as u64, reused as u64));
        self.parsed += parsed;
        self.reused += reused;
    }

    fn group(&mut self, id: &str, tally: Tally) {
        let key = group_of(id);
        if !self.groups.contains_key(key) {
            if self.groups.len() >= MAX_GROUPS {
                self.unlisted_unchanged += tally.unchanged;
                return;
            }
            let group = Group { example: id.to_string(), nodes: Tally::default(), instances: 0, current: 0, seen_in: 0 };
            self.groups.insert(key.to_string(), group);
        }
        let Some(group) = self.groups.get_mut(key) else { return };
        group.nodes.add(tally);
        if group.seen_in != self.publications {
            group.seen_in = self.publications;
            group.current = 0;
        }
        group.current += 1;
        group.instances = group.instances.max(group.current);
    }

    /// The counts, once anything has been measured.
    pub fn report(&self) -> Option<PresentationChurn> {
        if !self.measured {
            return None;
        }
        let per_tick = |count: u64| (self.ticks > 0).then(|| (count as f64 / self.ticks as f64 * 1000.0).round() / 1000.0);
        let mut groups: Vec<(&String, &Group)> = self.groups.iter().filter(|(_, group)| group.nodes.unchanged > 0).collect();
        groups.sort_by(|a, b| b.1.nodes.unchanged.cmp(&a.1.nodes.unchanged).then_with(|| a.0.cmp(b.0)));
        let top_unchanged = groups
            .into_iter()
            .take(TOP_GROUPS)
            .map(|(name, group)| UiChurnGroup {
                group: name.clone(),
                example: group.example.clone(),
                instances: group.instances,
                nodes_published: group.nodes.published,
                nodes_unchanged: group.nodes.unchanged,
                nodes_unchanged_per_tick: per_tick(group.nodes.unchanged),
            })
            .collect();
        let nodes = self.nodes;
        let mut meshes: Vec<(&String, &(u64, u64))> = self.rewrites.iter().collect();
        meshes.sort_by(|a, b| b.1.1.cmp(&a.1.1).then_with(|| a.0.cmp(b.0)));
        let meshes_rewritten = meshes
            .into_iter()
            .take(TOP_MESHES)
            .map(|(id, (frames, bytes))| MeshRewrite {
                id: id.clone(),
                frames: *frames,
                bytes_per_tick: if self.ticks > 0 { (*bytes as f64 / self.ticks as f64).round() } else { 0.0 },
            })
            .collect();
        Some(PresentationChurn {
            meshes_rewritten,
            ui: UiChurnReport {
                ticks: self.ticks,
                publications: self.publications,
                skipped_republishes: self.skipped,
                nodes_published: nodes.published,
                nodes_unchanged: nodes.unchanged,
                nodes_changed: nodes.changed,
                nodes_new: nodes.new,
                nodes_parsed: self.parsed,
                nodes_reused: self.reused,
                publications_per_tick: per_tick(self.publications),
                nodes_published_per_tick: per_tick(nodes.published),
                nodes_unchanged_per_tick: per_tick(nodes.unchanged),
                nodes_changed_per_tick: per_tick(nodes.changed),
                nodes_new_per_tick: per_tick(nodes.new),
                nodes_parsed_per_tick: per_tick(self.parsed),
                nodes_reused_per_tick: per_tick(self.reused),
                unchanged_share: (nodes.published > 0).then(|| (nodes.unchanged as f64 / nodes.published as f64 * 1000.0).round() / 1000.0),
                top_unchanged,
                unlisted_unchanged: self.unlisted_unchanged,
            },
        })
    }
}

/// The tree published before, looked up by id only when a node is not where
/// it was: a screen rebuilt in the same shape never builds the index.
struct Previous<'a> {
    tree: Option<&'a UiTree>,
    by_id: Option<HashMap<&'a str, &'a UiNode>>,
}

impl<'a> Previous<'a> {
    fn find(&mut self, id: &str) -> Option<&'a UiNode> {
        let tree = self.tree?;
        let by_id = self.by_id.get_or_insert_with(|| {
            fn add<'a>(node: &'a UiNode, by_id: &mut HashMap<&'a str, &'a UiNode>) {
                by_id.insert(node.id(), node);
                for child in node.children() {
                    add(child, by_id);
                }
            }
            let mut by_id = HashMap::new();
            for child in &tree.children {
                add(child, &mut by_id);
            }
            by_id
        });
        by_id.get(id).copied()
    }
}

impl Tally {
    fn add(&mut self, other: Tally) {
        self.published += other.published;
        self.unchanged += other.unchanged;
        self.changed += other.changed;
        self.new += other.new;
    }

    /// `node` and everything under it. Ids are unique in a tree, so the node
    /// at the same place with the same id is the one with that id.
    fn walk<'a>(&mut self, node: &UiNode, same_place: Option<&'a UiNode>, previous: &mut Previous<'a>) {
        self.published += 1;
        let before = match same_place {
            Some(candidate) if candidate.id() == node.id() => Some(candidate),
            _ => previous.find(node.id()),
        };
        match before {
            None => self.new += 1,
            Some(before) if node.same_own_content(before) => self.unchanged += 1,
            Some(_) => self.changed += 1,
        }
        let siblings = before.map_or(&[][..], UiNode::children);
        for (at, child) in node.children().iter().enumerate() {
            self.walk(child, siblings.get(at), previous);
        }
    }
}

/// The group of a top-level id: the id without its trailing number segments,
/// so copies made per entity or per slot (`tag-12`, `tag-13`) add up as `tag`.
fn group_of(id: &str) -> &str {
    let mut end = id.len();
    loop {
        let head = &id[..end];
        let digits = head.trim_end_matches(|c: char| c.is_ascii_digit());
        if digits.len() == head.len() {
            return head;
        }
        match digits.strip_suffix(['-', '_', '.', ':', '/', '#']) {
            Some(rest) if !rest.is_empty() => end = rest.len(),
            _ => return head,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(children: serde_json::Value) -> UiTree {
        UiTree::from_json(serde_json::json!({"kind":"screen","id":"root","node":"root","children":children})).unwrap()
    }

    fn text(id: &str, text: &str) -> serde_json::Value {
        serde_json::json!({"kind":"text","id":id,"text":text,"rect":{"x":0,"y":0,"width":10,"height":5}})
    }

    fn card(id: &str, children: serde_json::Value) -> serde_json::Value {
        serde_json::json!({"kind":"component","id":id,"component":"card","rect":{"x":0,"y":0,"width":50,"height":50},"children":children})
    }

    #[test]
    fn nodes_are_unchanged_changed_or_new_against_the_tree_before() {
        let mut churn = UiChurn::default();
        churn.start_window();
        let first = tree(serde_json::json!([card("tag-1", serde_json::json!([text("tag-1-name", "Ann")])), text("title", "Town")]));
        churn.publish(None, &first, None);
        churn.tick(&std::collections::BTreeMap::new());
        // Same shape: the card, its name and the title are unchanged.
        let same = tree(serde_json::json!([card("tag-1", serde_json::json!([text("tag-1-name", "Ann")])), text("title", "Town")]));
        churn.publish(Some(&first), &same, None);
        churn.tick(&std::collections::BTreeMap::new());
        // The title changes text and moves first; the card gains a child and a sibling tag.
        let next = tree(serde_json::json!([
            text("title", "Market"),
            card("tag-1", serde_json::json!([text("tag-1-name", "Ann"), text("tag-1-job", "smith")])),
            card("tag-2", serde_json::json!([text("tag-2-name", "Bo")]))
        ]));
        churn.publish(Some(&same), &next, None);
        churn.tick(&std::collections::BTreeMap::new());
        let report = churn.report().unwrap().ui;
        assert_eq!((report.ticks, report.publications, report.skipped_republishes), (3, 3, 0));
        // 3 new, then 3 unchanged, then title changed, tag-1 and its name unchanged, 3 new.
        assert_eq!(report.nodes_published, 3 + 3 + 6);
        assert_eq!(report.nodes_unchanged, 3 + 2);
        assert_eq!(report.nodes_changed, 1);
        assert_eq!(report.nodes_new, 3 + 3);
        assert_eq!(report.nodes_unchanged_per_tick, Some(1.667));
        assert_eq!(report.unchanged_share, Some(0.417));
        let top = &report.top_unchanged;
        assert_eq!(top.len(), 2, "{top:?}");
        assert_eq!((top[0].group.as_str(), top[0].nodes_unchanged, top[0].instances), ("tag", 4, 2));
        assert_eq!((top[1].group.as_str(), top[1].nodes_unchanged), ("title", 1));
        assert_eq!(top[0].example, "tag-1");
    }

    #[test]
    fn a_container_is_unchanged_when_only_its_children_change() {
        let mut churn = UiChurn::default();
        churn.start_window();
        let before = tree(serde_json::json!([card("panel", serde_json::json!([text("hp", "10")]))]));
        let after = tree(serde_json::json!([card("panel", serde_json::json!([text("hp", "9")]))]));
        churn.publish(Some(&before), &after, None);
        let report = churn.report().unwrap().ui;
        assert_eq!((report.nodes_unchanged, report.nodes_changed, report.nodes_new), (1, 1, 0));
        // A node that moved under another parent is still found by its id.
        let moved = tree(serde_json::json!([text("hp", "9"), card("panel", serde_json::json!([text("mp", "3")]))]));
        churn.publish(Some(&after), &moved, None);
        let report = churn.report().unwrap().ui;
        assert_eq!((report.nodes_unchanged, report.nodes_changed, report.nodes_new), (1 + 2, 1, 1));
        // No ticks counted: averages are unknown, not zero.
        assert_eq!(report.nodes_unchanged_per_tick, None);
    }

    #[test]
    fn nothing_is_counted_without_a_measurement() {
        let mut churn = UiChurn::default();
        let screen = tree(serde_json::json!([text("title", "Town")]));
        churn.publish(None, &screen, None);
        churn.publish(Some(&screen), &screen, None);
        churn.skipped();
        churn.tick(&std::collections::BTreeMap::new());
        assert!(!churn.counting());
        assert_eq!(churn.report(), None);
        // A window counts from its start, and a stopped one stays as it was.
        churn.start_window();
        churn.skipped();
        churn.publish(Some(&screen), &screen, None);
        churn.tick(&std::collections::BTreeMap::new());
        churn.stop_window();
        churn.publish(Some(&screen), &screen, None);
        churn.skipped();
        churn.tick(&std::collections::BTreeMap::new());
        let report = churn.report().unwrap().ui;
        assert_eq!((report.ticks, report.publications, report.skipped_republishes, report.nodes_unchanged), (1, 1, 1, 1));
        // Once a window has been opened, a headless run leaves the counting to windows.
        #[cfg(feature = "dev-tools")]
        {
            churn.measure_run();
            assert!(!churn.counting());
            let mut run = UiChurn::default();
            run.measure_run();
            run.stop_window();
            assert!(run.counting(), "a headless run is not a window");
        }
    }

    #[test]
    fn groups_join_ids_that_differ_in_trailing_numbers() {
        for (id, group) in [
            ("settlement-tag-557", "settlement-tag"),
            ("settlement-tag-job-4", "settlement-tag-job"),
            ("map-scene-art-3-occlusion-2", "map-scene-art-3-occlusion"),
            ("slot_2.3", "slot"),
            ("main-nav-dock", "main-nav-dock"),
            ("enemy12", "enemy12"),
            ("42", "42"),
            ("-7", "-7"),
            ("tag-", "tag-"),
        ] {
            assert_eq!(group_of(id), group, "{id}");
        }
    }

    #[cfg(feature = "ui")]
    fn game(update: &str) -> crate::runtime::EngineRuntime {
        let manifest: serde_json::Value = serde_json::from_str(include_str!("../../../../packages/unone-ui/package.unone.json")).unwrap();
        let config = serde_json::json!({"name":"churn","entry_script":"main.luau","systems":{"ui":true},
            "runtime_packages":{"@unone/ui":manifest["version"]}});
        let source = format!(
            "local Game={{}}\nlocal ui,root\nlocal frame=0\nfunction Game.start(api)\n ui=api.ui.components.create()\n root=ui.screen({{id='s',node='s',children={{ui.text({{id='title',text='Town',rect={{x=0,y=0,width=10,height=5}}}})}}}})\nend\nfunction Game.update(api)\n frame+=1\n{update}\nend\nreturn Game"
        );
        crate::runtime::EngineRuntime::load_source_project(crate::runtime::SourceProject {
            config: serde_json::from_value(config).unwrap(),
            source,
            ..Default::default()
        })
        .unwrap()
    }

    #[cfg(feature = "ui")]
    #[test]
    fn a_headless_run_counts_a_screen_rebuilt_every_frame() {
        // A plain tree rebuilt every frame: the title stays, the clock changes.
        let mut runtime = game(
            " api.ui.setRoot({kind='screen',id='s',node='s',children={
  {kind='text',id='title',text='Town',rect={x=0,y=0,width=10,height=5}},
  {kind='text',id='clock-1',text=tostring(frame),rect={x=0,y=10,width=10,height=5}}}})",
        );
        let report = runtime.run(10, 1).value.unwrap();
        let ui = report.performance.presentation.unwrap().ui;
        assert_eq!((ui.ticks, ui.publications, ui.skipped_republishes), (10, 10, 0));
        assert_eq!((ui.nodes_published, ui.nodes_unchanged, ui.nodes_changed, ui.nodes_new), (20, 9, 9, 2));
        assert_eq!(ui.nodes_unchanged_per_tick, Some(0.9));
        assert_eq!(ui.top_unchanged.len(), 1);
        assert_eq!((ui.top_unchanged[0].group.as_str(), ui.top_unchanged[0].nodes_unchanged), ("title", 9));
    }

    #[cfg(feature = "ui")]
    #[test]
    fn a_profile_window_counts_only_its_own_frames_and_skipped_republishes() {
        use crate::runtime::PreviewRequest;
        // The same frozen root every frame: published once, then skipped.
        let mut runtime = game(" api.ui.setRoot(root)");
        for _ in 0..2 {
            runtime.tick().unwrap();
        }
        let idle = runtime.preview_request(PreviewRequest::Profile {}).unwrap();
        assert!(idle["performance"].get("presentation").is_none(), "nothing is counted before a window: {idle}");
        runtime.preview_request(PreviewRequest::ProfileStart { sampling: false }).unwrap();
        for _ in 0..3 {
            runtime.tick().unwrap();
        }
        let stopped = runtime.preview_request(PreviewRequest::ProfileStop {}).unwrap();
        let ui = &stopped["performance"]["presentation"]["ui"];
        assert_eq!((ui["ticks"].as_u64(), ui["publications"].as_u64(), ui["skipped_republishes"].as_u64()), (Some(3), Some(0), Some(3)));
        assert_eq!(ui["nodes_published"], 0);
        // A stopped window stays as it was while the game keeps running, and a run does not restart it.
        runtime.tick().unwrap();
        runtime.run(2, 1);
        assert_eq!(
            runtime.preview_request(PreviewRequest::Profile {}).unwrap()["performance"]["presentation"],
            stopped["performance"]["presentation"]
        );
    }

    #[test]
    fn groups_past_the_limit_are_counted_but_unlisted() {
        let mut churn = UiChurn::default();
        churn.start_window();
        let children: Vec<_> = (0..=MAX_GROUPS).map(|n| text(&format!("label{n}"), "x")).collect();
        let screen = UiTree::from_json(
            serde_json::json!({"kind":"screen","id":"root","node":"root","children":children,"budget":{"max_nodes":2048}}),
        )
        .unwrap();
        churn.publish(Some(&screen), &screen, None);
        let report = churn.report().unwrap().ui;
        assert_eq!(report.nodes_unchanged, MAX_GROUPS as u64 + 1);
        assert_eq!(report.unlisted_unchanged, 1);
        assert_eq!(report.top_unchanged.len(), TOP_GROUPS);
    }
}
