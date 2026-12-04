//! Render a UI tree as text, and report what is structurally wrong with it.
//!
//! An AI author cannot see the screen. Every other gate in this engine checks
//! semantic state, so a game can pass all of them while its controls sit on top
//! of each other. A character grid is the cheapest artefact that both a person
//! and a model can read, it is deterministic enough to assert, and it needs no
//! GPU, font or window.
//!
//! A finding here is a verdict, so it must be objectively decidable from the
//! tree alone. Anything that needs a guessed constant — a font metric, a
//! viewport shape — is reported as a measurement instead, and the reader
//! decides. Rules that guess turn a gate into noise: see decision 0029.
//!
//! This reports structure only. It says nothing about whether a screen looks
//! good.

use serde::Serialize;

use crate::ui::{UiBackgroundScope, UiNode, UiRect, UiTree};

/// Default grid. Character cells are about twice as tall as they are wide, so
/// twice as many columns as rows keeps the square design space square.
pub const DEFAULT_LAYOUT_COLS: usize = 96;
pub const DEFAULT_LAYOUT_ROWS: usize = 48;

/// Character advance as a fraction of font height, for a typical UI face.
const CHARACTER_ADVANCE: f64 = 0.5;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct LayoutFinding {
    pub code: String,
    pub detail: String,
    pub nodes: Vec<String>,
    /// The smallest change that clears the finding. Reporting that two boxes
    /// intersect without naming an axis leaves the author to work out the
    /// direction, which is exactly the judgement a gate should remove.
    pub resolution: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct LayoutNode {
    pub id: String,
    pub kind: String,
    pub rect: UiRect,
    /// Visible paint envelope; input_region has no paint. Authored rect remains
    /// the capture/placement authority. Shadow offsets use the parsed viewport.
    pub paint_rect: Option<UiRect>,
    pub text: String,
    pub action: Option<String>,
    pub asset: Option<String>,
    /// Roughly how much of the declared content width the label needs. Styled
    /// nodes use their explicit or fixed default font size; legacy nodes use
    /// box height. Above 1.0 suggests overflow under the assumed font metrics;
    /// the host obeys the declared wrapping/clipping and never resizes a styled
    /// font automatically. This is a measurement for the reader, not a verdict.
    pub text_fit: f64,
    /// The entity-following component (a world label such as a name plate)
    /// this leaf is drawn in, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub world_label: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LayoutBackgroundEvidence {
    pub background: String,
    /// Zero-based position in LayoutReport.nodes identifies this actual leaf,
    /// including trees constructed internally with duplicate authored IDs.
    pub background_node_index: usize,
    pub scope: UiBackgroundScope,
    /// Every counted pair passed the full ordered scope/containment checks.
    pub pair_count: usize,
    /// At most two later leaf IDs, in inspection order; not the full pair list.
    pub examples: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LayoutOverlayEvidence {
    pub overlay: String,
    pub overlay_node_index: usize,
    pub pair_count: usize,
    pub examples: Vec<String>,
}

/// Two different entity-following components (world labels) drawn over each
/// other. Where each one sits is decided by where its entity stands in the world
/// and the camera, not by the screen layout, so labels of things that stand close
/// together cross like separate layers. This is evidence, never a finding.
#[derive(Debug, Clone, Serialize)]
pub struct LayoutWorldLabelEvidence {
    /// Always `UI_WORLD_LABEL_OVERLAP`.
    pub code: String,
    /// The two following components, earlier in paint order first.
    pub components: [String; 2],
    /// The entities they follow, in the same order.
    pub entities: [String; 2],
    /// Every overlapping leaf pair between the two components.
    pub pair_count: usize,
    /// At most two overlapping leaf ID pairs, in inspection order.
    pub examples: Vec<[String; 2]>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LayoutReport {
    pub usage: crate::ui::UiUsage,
    pub screen: String,
    pub cols: usize,
    pub rows: usize,
    /// The character grid, newline separated, without a trailing newline.
    pub ascii: String,
    pub nodes: Vec<LayoutNode>,
    pub findings: Vec<LayoutFinding>,
    /// One bounded summary per actual authored background and scope owner.
    pub declared_backgrounds: Vec<LayoutBackgroundEvidence>,
    /// Explicit image-only transient overlays. Does not change paint or input order.
    pub declared_overlays: Vec<LayoutOverlayEvidence>,
    /// Overlaps between two different world labels, one group per ordered pair
    /// of actual component instances. A world label against any other node,
    /// and leaves within one world label, are still checked as usual.
    pub world_label_overlaps: Vec<LayoutWorldLabelEvidence>,
    /// Explicit external exact-pair policy evidence only.
    pub allowed_overlaps: Vec<LayoutFinding>,
    pub readable: bool,
    pub assumptions: Vec<String>,
}

/// Explicit per-screen art layering. Never permits a button to hide another
/// interactive node: the earlier/background node must be an image or panel.
/// Repeated ordered pairs share one evidence entry, retaining the first reason.
/// Declared-background groups and external pairs share the same output limit;
/// errors leave the entire report unchanged.
pub fn apply_overlap_policy(
    report: &mut LayoutReport,
    policy: &serde_json::Value,
) -> Result<(), String> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Pair {
        behind: String,
        front: String,
        reason: String,
    }
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Policy {
        version: u32,
        screens: std::collections::BTreeMap<String, Vec<Pair>>,
    }
    let policy: Policy = serde_json::from_value(policy.clone()).map_err(|e| e.to_string())?;
    if policy.version != 1 {
        return Err("UI_OVERLAP_POLICY_VERSION: expected 1".into());
    }
    let Some(pairs) = policy.screens.get(&report.screen) else {
        return Ok(());
    };
    let evidence_limit = crate::ui::ui_contract().max_layout_findings;
    let existing_evidence = report.evidence_len();
    if existing_evidence > evidence_limit {
        return Err(format!(
            "UI_LAYOUT_WORK_LIMIT: background groups, world-label groups and allowed-overlap evidence already exceed max_layout_findings={evidence_limit}; the report was not changed"
        ));
    }
    let mut approved = Vec::new();
    let mut seen_pairs = std::collections::BTreeSet::new();
    for pair in pairs {
        if pair.reason.trim().is_empty() {
            return Err("UI_OVERLAP_REASON_REQUIRED".into());
        }
        // Every occurrence must have a reason. The remaining validation is the
        // same for repeated IDs because report mutation happens only at commit.
        if !seen_pairs.insert((&pair.behind, &pair.front)) {
            continue;
        }
        let behind = report
            .nodes
            .iter()
            .position(|n| n.id == pair.behind)
            .ok_or_else(|| format!("UI_OVERLAP_UNKNOWN_NODE: {}", pair.behind))?;
        let front = report
            .nodes
            .iter()
            .position(|n| n.id == pair.front)
            .ok_or_else(|| format!("UI_OVERLAP_UNKNOWN_NODE: {}", pair.front))?;
        if behind >= front || !matches!(report.nodes[behind].kind.as_str(), "image" | "image_batch" | "panel") {
            return Err("UI_OVERLAP_POLICY_UNSAFE: behind must be an earlier image, image_batch or panel; interactive/text pairs and later occluding backgrounds cannot be exempted".into());
        }
        let ids = vec![pair.behind.clone(), pair.front.clone()];
        let Some(finding) = report
            .findings
            .iter()
            .find(|f| f.code == "UI_NODES_OVERLAP" && f.nodes == ids)
        else {
            if let (Some(a), Some(b)) = (&report.nodes[behind].world_label, &report.nodes[front].world_label)
                && a != b
            {
                return Err(format!(
                    "UI_OVERLAP_POLICY_STALE: '{}' and '{}' are in different world labels ('{a}', '{b}'); their overlap is reported under world_label_overlaps, not as a finding, so remove the pair",
                    pair.behind, pair.front
                ));
            }
            return Err("UI_OVERLAP_POLICY_STALE: pair does not currently overlap".into());
        };
        if existing_evidence + approved.len() >= evidence_limit {
            return Err(format!(
                "UI_LAYOUT_WORK_LIMIT: declared background groups, world-label groups and external policy overlap evidence would exceed max_layout_findings={evidence_limit}; the report was not changed"
            ));
        }
        let mut finding = finding.clone();
        finding.code = "UI_INTENTIONAL_ART_OVERLAP".into();
        finding.resolution = pair.reason.clone();
        approved.push(finding);
    }
    report.findings.retain(|f| {
        !approved
            .iter()
            .any(|a| a.nodes == f.nodes && f.code == "UI_NODES_OVERLAP")
    });
    report.allowed_overlaps.extend(approved);
    report.readable = report.findings.is_empty();
    Ok(())
}

impl LayoutReport {
    /// Output records that share the bounded evidence budget
    /// (`max_layout_findings`); findings have their own limit.
    pub fn evidence_len(&self) -> usize {
        self.declared_backgrounds.len()
            + self.declared_overlays.len()
            + self.world_label_overlaps.len()
            + self.allowed_overlaps.len()
    }
}

fn node_parts(node: &UiNode) -> (&str, &str, &UiRect, &str, Option<&str>, Option<&str>) {
    match node {
        UiNode::InputRegion { id, rect, action } => ("input_region",id,rect,"",Some(action),None),
        UiNode::TextInput { id, rect, text, .. } => ("text_input", id, rect, text, None, None),
        UiNode::Text { id, rect, text, .. } => ("text", id, rect, text, None, None),
        UiNode::Button {
            id,
            rect,
            text,
            action,
            ..
        } => ("button", id, rect, text, Some(action), None),
        UiNode::Slider {
            id,
            rect,
            text,
            action,
            ..
        } => ("slider", id, rect, text, Some(action), None),
        UiNode::ComboBox { id, rect, text, action, .. } => ("combobox", id, rect, text, Some(action), None),
        UiNode::Image {
            id, rect, asset, ..
        } => ("image", id, rect, "", None, Some(asset)),
        UiNode::ImageBatch { id, rect, .. } => ("image_batch", id, rect, "", None, None),
        UiNode::Panel { id, rect, .. } => ("panel", id, rect, "", None, None),
        UiNode::Component { .. } => {
            unreachable!("component nodes are expanded before layout inspection")
        }
        UiNode::ScrollView { id, rect, .. } => ("scroll_view", id, rect, "", None, None),
    }
}

fn overlap(left: &UiRect, right: &UiRect) -> Option<(f64, f64)> {
    let x = (left.x + left.width).min(right.x + right.width) - left.x.max(right.x);
    let y = (left.y + left.height).min(right.y + right.height) - left.y.max(right.y);
    (x > 0.01 && y > 0.01).then_some((x, y))
}

/// Visual collisions use paint bounds; capture conflicts use authored bounds.
/// A nonvisual region cannot occlude art, but two interactive owners conflict.
fn collision_bounds(left:&UiNode,right:&UiNode,aspect:f64)->Option<(UiRect,UiRect)> {
    let region=|n:&UiNode|matches!(n,UiNode::InputRegion{..});
    let interactive=|n:&UiNode|matches!(n,UiNode::InputRegion{..}|UiNode::Button{..}
        |UiNode::Slider{..}|UiNode::ComboBox{..}|UiNode::TextInput{..});
    if region(left)||region(right) {
        return (interactive(left)&&interactive(right)).then_some((*left.rect(),*right.rect()));
    }
    let paint=|n:&UiNode|n.style().and_then(|s|s.text_shadow)
        .map_or(*n.rect(),|s|s.paint_rect(*n.rect(),aspect));
    Some((paint(left),paint(right)))
}

/// Inspection needs the actual component instances, not merely matching names:
/// component wrappers share stage coordinates but define explicit ownership.
struct InspectionLeaf<'a> {
    node: &'a UiNode,
    components: Vec<&'a UiNode>,
}

fn inspection_leaves<'a>(
    children: &'a [UiNode],
    components: &mut Vec<&'a UiNode>,
    output: &mut Vec<InspectionLeaf<'a>>,
) {
    for node in children {
        if let UiNode::Component { children, .. } = node {
            components.push(node);
            inspection_leaves(children, components, output);
            components.pop();
        } else {
            // A scroll viewport is a stage leaf. Its local content belongs to
            // the clipped host projection, just as in UiNode::leaf_nodes.
            output.push(InspectionLeaf {
                node,
                components: components.clone(),
            });
        }
    }
}

/// The entity-following component (world label) a leaf is drawn in. Following
/// components cannot nest, so a leaf has at most one.
fn following_component<'a>(leaf: &InspectionLeaf<'a>) -> Option<&'a UiNode> {
    leaf.components.iter().copied().find(|node| matches!(node, UiNode::Component { follow: Some(_), .. }))
}

fn followed_entity(node: &UiNode) -> &str {
    match node {
        UiNode::Component { follow: Some(follow), .. } => &follow.entity,
        _ => "",
    }
}

fn contains_rect(outer: &UiRect, inner: &UiRect) -> bool {
    const EPSILON: f64 = 1e-8;
    [outer, inner].iter().all(|rect| {
        [rect.x, rect.y, rect.width, rect.height]
            .iter()
            .all(|value| value.is_finite())
            && rect.width > 0.0
            && rect.height > 0.0
    }) && inner.x >= outer.x - EPSILON
        && inner.y >= outer.y - EPSILON
        && inner.x + inner.width <= outer.x + outer.width + EPSILON
        && inner.y + inner.height <= outer.y + outer.height + EPSILON
}

/// The caller supplies only earlier/later pairs. Neither this declaration nor
/// the geometry changes paint order, layout, clipping, or input ownership.
fn declared_background_scope<'a>(
    behind: &InspectionLeaf<'a>,
    front: &InspectionLeaf<'_>,
) -> Option<(&'a UiBackgroundScope, Option<&'a UiNode>)> {
    let background = behind.node.background_for()?;
    if !matches!(behind.node, UiNode::Image { .. } | UiNode::ImageBatch { .. } | UiNode::Panel { .. })
        || !contains_rect(behind.node.rect(), front.node.rect())
    {
        return None;
    }
    let owner = match background {
        UiBackgroundScope::Screen { screen: true } => {
            let stage = UiRect { x: 0.0, y: 0.0, width: 100.0, height: 100.0 };
            if !contains_rect(&stage, behind.node.rect()) {
                return None;
            }
            None
        }
        UiBackgroundScope::Component { component } => {
            let owner = behind.components.iter().rev().find(|node| node.id() == component.as_str())?;
            if !contains_rect(owner.rect(), behind.node.rect())
                || !front.components.iter().any(|node| std::ptr::eq(*node, *owner))
            {
                return None;
            }
            Some(*owner)
        }
        UiBackgroundScope::Screen { screen: false } => return None,
    };
    Some((background, owner))
}

fn work_limit_finding(comparisons: usize, findings: usize, background_groups: usize, overlay_groups: usize, world_label_groups: usize, allowed_overlaps: usize) -> LayoutFinding {
    LayoutFinding {
        code: "UI_LAYOUT_WORK_LIMIT".into(),
        detail: format!("Inspection incomplete: comparisons={comparisons}, findings={findings}, declared_backgrounds={background_groups}, declared_overlays={overlay_groups}, world_label_overlaps={world_label_groups}, allowed_overlaps={allowed_overlaps}; the full UI tree is retained"),
        nodes: Vec::new(),
        resolution: "Inspect one component/subtree at a time. Findings and combined background-group/overlay/world-label/exact-pair evidence are each bounded by max_layout_findings. This is a diagnostic work limit, not a rendering node limit or a passing layout result.".into(),
    }
}

/// Approximate width; styled font sizing is independent of the node height.
///
/// Measured at the shape the tree was laid out for (the project's declared
/// display, else 16:9); a device of another shape is still unknown here, which
/// is why text fullness is a number in the report and never a finding.
fn needed_width(text: &str, rect: &UiRect, style: Option<&crate::UiStyle>, aspect: f64) -> f64 {
    let characters = text.lines().map(|line| line.chars().count()).max().unwrap_or(0) as f64;
    let font_size = style.map_or(rect.height, |style| style.font_size.unwrap_or(2.0));
    let spacing = style.and_then(|style| style.letter_spacing).unwrap_or(0.0);
    (characters * CHARACTER_ADVANCE * font_size + (characters - 1.0).max(0.0) * spacing).max(0.0) / aspect
}

/// Inspect one UI tree: draw it, and report what is structurally wrong.
pub fn inspect(tree: &UiTree, cols: usize, rows: usize) -> LayoutReport {
    let cols = cols.clamp(16, 400);
    let rows = rows.clamp(8, 200);
    let mut findings = Vec::new();
    let allowed_overlaps = Vec::new();
    let mut declared_backgrounds: Vec<LayoutBackgroundEvidence> = Vec::new();
    let mut declared_overlays: Vec<LayoutOverlayEvidence> = Vec::new();
    let mut world_label_overlaps: Vec<LayoutWorldLabelEvidence> = Vec::new();
    let mut world_label_groups = std::collections::BTreeMap::new();
    let mut overlay_groups = std::collections::BTreeMap::new();
    let mut background_groups = std::collections::BTreeMap::new();
    let mut leaves = Vec::new();
    inspection_leaves(&tree.children, &mut Vec::new(), &mut leaves);
    let mut nodes = Vec::with_capacity(leaves.len());

    for leaf in &leaves {
        let node = leaf.node;
        let (kind, id, rect, text, action, asset) = node_parts(node);
        // Out-of-bounds rects cannot reach here: UiTree::from_json already
        // rejects anything outside the 0..100 design space.
        let text_fit = if text.is_empty() || rect.width <= 0.0 {
            0.0
        } else {
            let padding = node.style().and_then(|style| style.padding).unwrap_or_default();
            let content_width = (rect.width - (padding.left + padding.right) / tree.viewport_aspect).max(f64::EPSILON);
            (needed_width(text, rect, node.style(), tree.viewport_aspect) / content_width * 100.0).round() / 100.0
        };
        nodes.push(LayoutNode {
            id: id.to_string(),
            kind: kind.to_string(),
            rect: *rect,
            paint_rect: if kind=="input_region" {None} else {Some(node.style()
                .and_then(|s|s.text_shadow).map_or(*rect,|s|s.paint_rect(*rect,tree.viewport_aspect)))},
            text: text.to_string(),
            action: action.map(str::to_string),
            asset: asset.map(str::to_string),
            text_fit,
            world_label: following_component(leaf).map(|component| component.id().to_string()),
        });
    }

    let mut comparisons = 0usize;
    let evidence_limit = crate::ui::ui_contract().max_layout_findings;
    // Every evidence group shares one output budget; findings have their own.
    macro_rules! evidence_len {
        () => { declared_backgrounds.len() + declared_overlays.len() + world_label_overlaps.len() + allowed_overlaps.len() };
    }
    macro_rules! work_limit {
        () => { work_limit_finding(comparisons, findings.len(), declared_backgrounds.len(), declared_overlays.len(), world_label_overlaps.len(), allowed_overlaps.len()) };
    }
    'pairs: for (index, left) in leaves.iter().enumerate() {
        let (_, left_id, left_rect, _, _, _) = node_parts(left.node);
        for (right_index, right) in leaves.iter().enumerate().skip(index + 1) {
            comparisons += 1;
            if comparisons > crate::ui::ui_contract().max_layout_comparisons
                || findings.len() >= crate::ui::ui_contract().max_layout_findings
            {
                findings.push(work_limit!());
                break 'pairs;
            }
            let (_, right_id, right_rect, _, _, _) = node_parts(right.node);
            let Some((left_bounds,right_bounds))=collision_bounds(left.node,right.node,tree.viewport_aspect) else {continue;};
            if let Some((x, y)) = overlap(&left_bounds, &right_bounds) {
                // The author explicitly permits transient image-only artwork to
                // cross ordinary UI and a later transition curtain. It never
                // exempts interactive/text pairs, reorders paint or captures input.
                let overlay = if right.node.decorative_overlay() {Some((right_index,right.node,left_id))}
                    else if left.node.decorative_overlay() {Some((index,left.node,right_id))} else {None};
                if let Some((ordinal,node,other)) = overlay {
                    let group = if let Some(group) = overlay_groups.get(&ordinal) {*group} else {
                        if evidence_len!() >= evidence_limit {
                            findings.push(work_limit!());break 'pairs;
                        }
                        let group=declared_overlays.len();overlay_groups.insert(ordinal,group);
                        declared_overlays.push(LayoutOverlayEvidence {overlay:node.id().to_string(),overlay_node_index:ordinal,pair_count:0,examples:Vec::new()});group
                    };
                    let evidence=&mut declared_overlays[group];evidence.pair_count+=1;
                    if evidence.examples.len()<2 {evidence.examples.push(other.to_string());}
                    continue;
                }
                // Classify explicit ownership before accumulating collision
                // findings. Art beneath a whole component is declared once.
                if let Some((scope, owner)) = declared_background_scope(left, right) {
                    // Ordinal + actual owner identity, never an authored ID,
                    // component type or retained resource ID. Pointer identity
                    // is lookup-only; output order follows the pair traversal.
                    let key = (index, owner.map(|node| node as *const UiNode as usize));
                    let group_index = if let Some(&group_index) = background_groups.get(&key) {
                        group_index
                    } else {
                        if evidence_len!() >= evidence_limit {
                            findings.push(work_limit!());
                            break 'pairs;
                        }
                        let group_index = declared_backgrounds.len();
                        declared_backgrounds.push(LayoutBackgroundEvidence {
                            background: left_id.to_string(), background_node_index: index,
                            scope: scope.clone(), pair_count: 0, examples: Vec::new(),
                        });
                        background_groups.insert(key, group_index);
                        group_index
                    };
                    let group = &mut declared_backgrounds[group_index];
                    group.pair_count += 1;
                    if group.examples.len() < 2 { group.examples.push(right_id.to_string()); }
                    continue;
                }
                // Two different world labels (entity-following components):
                // each sits where its entity projects through the camera, not
                // where the screen layout puts it, so labels of things standing
                // close together cross like separate layers. Leaves inside one
                // label, and a label against any other node, keep the normal
                // rule. Keyed like backgrounds: actual instances, lookup only.
                if let (Some(earlier), Some(later)) = (following_component(left), following_component(right))
                    && !std::ptr::eq(earlier, later)
                {
                    let key = (earlier as *const UiNode as usize, later as *const UiNode as usize);
                    let group_index = if let Some(&group_index) = world_label_groups.get(&key) {
                        group_index
                    } else {
                        if evidence_len!() >= evidence_limit {
                            findings.push(work_limit!());
                            break 'pairs;
                        }
                        let group_index = world_label_overlaps.len();
                        world_label_overlaps.push(LayoutWorldLabelEvidence {
                            code: "UI_WORLD_LABEL_OVERLAP".into(),
                            components: [earlier.id().to_string(), later.id().to_string()],
                            entities: [followed_entity(earlier).to_string(), followed_entity(later).to_string()],
                            pair_count: 0,
                            examples: Vec::new(),
                        });
                        world_label_groups.insert(key, group_index);
                        group_index
                    };
                    let group = &mut world_label_overlaps[group_index];
                    group.pair_count += 1;
                    if group.examples.len() < 2 { group.examples.push([left_id.to_string(), right_id.to_string()]); }
                    continue;
                }
                // Move along whichever axis needs the smaller change, and say
                // which way: y grows upward in this design space.
                let resolution = if x <= y {
                    let (mover, direction) = if left_rect.x <= right_rect.x {
                        (right_id, "right")
                    } else {
                        (left_id, "right")
                    };
                    format!(
                        "Increase '{mover}' x by {x:.1} (to the {}), or reduce one of the widths.",
                        if direction == "right" {
                            "right"
                        } else {
                            "left"
                        }
                    )
                } else {
                    let mover = if left_rect.y <= right_rect.y {
                        right_id
                    } else {
                        left_id
                    };
                    format!(
                        "Increase '{mover}' y by {y:.1} (upward; the design-space y axis points upward), or reduce one of the heights."
                    )
                };
                findings.push(LayoutFinding {
                    code: "UI_NODES_OVERLAP".to_string(),
                    detail: format!(
                        "'{left_id}' and '{right_id}' overlap by {x:.1} x {y:.1} (design-space units)."
                    ),
                    nodes: vec![left_id.to_string(), right_id.to_string()],
                    resolution,
                });
            }
        }
    }

    LayoutReport {
        usage:tree.usage(),
        declared_backgrounds,
        declared_overlays,
        world_label_overlaps,
        allowed_overlaps,
        screen: tree.id.clone(),
        cols,
        rows,
        ascii: draw(tree, cols, rows),
        nodes,
        readable: findings.is_empty(),
        findings,
        assumptions: vec![
            "text_fit assumes a 16:9 viewport and a 0.5 character advance; it uses explicit font_size/letter_spacing/padding when declared, otherwise legacy box height; it does not measure host fonts or wrapping and is never a pass/fail"
                .to_string(),
            "structure only: this says nothing about whether the screen looks good".to_string(),
            "scroll_view is inspected as a viewport only; local/virtual content requires the Web clipped projection and scroll diagnostics".to_string(),
        ],
    }
}

/// Draw the tree onto a character grid.
///
/// The design space has y pointing up, so row 0 is the top of the screen. A
/// cell covered by more than one node is drawn as `#`, which is the whole point
/// of the picture.
pub fn draw(tree: &UiTree, cols: usize, rows: usize) -> String {
    let cols = cols.clamp(16, 400);
    let rows = rows.clamp(8, 200);
    let mut cells = vec![vec![' '; cols]; rows];
    let mut owners: Vec<Vec<usize>> = vec![vec![0; cols]; rows];

    let mut leaves = Vec::new();
    for node in &tree.children {
        node.leaf_nodes(&mut leaves);
    }
    for node in &leaves {
        let (kind, _, rect, text, _, _) = node_parts(node);
        let left = ((rect.x / 100.0) * cols as f64).round().max(0.0) as usize;
        let right = (((rect.x + rect.width) / 100.0) * cols as f64).round() as usize;
        // y is measured up from the bottom; rows are counted down from the top.
        let top = (((100.0 - rect.y - rect.height) / 100.0) * rows as f64).round() as usize;
        let bottom = (((100.0 - rect.y) / 100.0) * rows as f64).round() as usize;
        let right = right.min(cols).max(left + 1).min(cols);
        let bottom = bottom.min(rows).max(top + 1).min(rows);
        if top >= rows || left >= cols {
            continue;
        }
        let fill = match kind {
            "button" => '=',
            "image" | "image_batch" => '@',
            _ => '-',
        };
        for row in top..bottom {
            for col in left..right {
                owners[row][col] += 1;
                cells[row][col] = if owners[row][col] > 1 { '#' } else { fill };
            }
        }
        // Label the first row of the box, leaving overlap marks visible.
        let label: Vec<char> = text.chars().collect();
        let width = right.saturating_sub(left);
        for (offset, character) in label.iter().take(width).enumerate() {
            let col = left + offset;
            if owners[top][col] > 1 {
                continue;
            }
            cells[top][col] = if character.is_whitespace() {
                fill
            } else {
                *character
            };
        }
    }

    let mut out = String::with_capacity((cols + 3) * (rows + 2));
    out.push('+');
    out.push_str(&"-".repeat(cols));
    out.push_str("+\n");
    for row in cells {
        out.push('|');
        out.extend(row);
        out.push_str("|\n");
    }
    out.push('+');
    out.push_str(&"-".repeat(cols));
    out.push('+');
    out
}

/// Render the report the way an AI or a reviewer reads it.
pub fn to_markdown(report: &LayoutReport) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "## UI layout: {} ({} nodes, {}x{} cells)\n\n```\n{}\n```\n\n",
        report.screen,
        report.nodes.len(),
        report.cols,
        report.rows,
        report.ascii
    ));
    out.push_str(
        "| id | kind | x | y | w | h | text | asset |\n|---|---|---|---|---|---|---|---|\n",
    );
    for node in &report.nodes {
        out.push_str(&format!(
            "| {} | {} | {:.1} | {:.1} | {:.1} | {:.1} | {} | {} |\n",
            node.id,
            node.kind,
            node.rect.x,
            node.rect.y,
            node.rect.width,
            node.rect.height,
            node.text.replace('|', "\\|"),
            node.asset.as_deref().unwrap_or("")
        ));
    }
    if report.findings.is_empty() {
        out.push_str("\nNo structural layout problems found.\n");
    } else {
        out.push_str(&format!("\n### {} findings\n\n", report.findings.len()));
        for finding in &report.findings {
            out.push_str(&format!(
                "- **{}** {} → {}\n",
                finding.code, finding.detail, finding.resolution
            ));
        }
    }
    if !report.declared_backgrounds.is_empty() {
        let pairs: usize = report.declared_backgrounds.iter().map(|group| group.pair_count).sum();
        out.push_str(&format!("\n### {} declared background groups ({pairs} proven overlaps)\n\n", report.declared_backgrounds.len()));
        for group in &report.declared_backgrounds {
            let scope = match &group.scope {
                UiBackgroundScope::Screen { .. } => "screen".to_string(),
                UiBackgroundScope::Component { component } => format!("component '{component}'"),
            };
            out.push_str(&format!("- **UI_DECLARED_BACKGROUND** '{}' (node {}) uses background_for {scope}: {} later contained overlaps; example leaf IDs: {}.\n", group.background, group.background_node_index, group.pair_count, group.examples.join(", ")));
        }
    }
    if !report.declared_overlays.is_empty() {
        out.push_str(&format!("\n### {} declared decorative overlays\n\n", report.declared_overlays.len()));
        for group in &report.declared_overlays {
            out.push_str(&format!("- **UI_DECLARED_OVERLAY** '{}' (node {}): {} explicit transient image overlaps; paint/input order unchanged.\n",group.overlay,group.overlay_node_index,group.pair_count));
        }
    }
    if !report.world_label_overlaps.is_empty() {
        let pairs: usize = report.world_label_overlaps.iter().map(|group| group.pair_count).sum();
        out.push_str(&format!("\n### {} world-label overlaps ({pairs} leaf pairs, not findings)\n\n", report.world_label_overlaps.len()));
        for group in &report.world_label_overlaps {
            let examples = group.examples.iter().map(|[a, b]| format!("{a} / {b}")).collect::<Vec<_>>().join(", ");
            out.push_str(&format!(
                "- **{}** '{}' (follows '{}') and '{}' (follows '{}'): {} overlapping leaf pairs; examples: {examples}.\n",
                group.code, group.components[0], group.entities[0], group.components[1], group.entities[1], group.pair_count
            ));
        }
    }
    if !report.allowed_overlaps.is_empty() {
        out.push_str(&format!("\n### {} exact-policy intentional art overlaps\n\n", report.allowed_overlaps.len()));
        for finding in &report.allowed_overlaps {
            out.push_str(&format!("- **{}** {} → {}\n", finding.code, finding.detail, finding.resolution));
        }
    }
    for assumption in &report.assumptions {
        out.push_str(&format!("\n> {assumption}\n"));
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn background_pair_allowance_preserves_interactive_overlap_gate() {
        let tree=UiTree::from_json(serde_json::json!({"kind":"screen","id":"menu","node":"menu","children":[
            {"kind":"image","id":"plate","asset":"asset://plate","rect":{"x":0,"y":0,"width":50,"height":50}},
            {"kind":"button","id":"start","action":"Start","text":"","rect":{"x":0,"y":0,"width":50,"height":50}},
            {"kind":"button","id":"other","action":"Other","text":"","rect":{"x":0,"y":0,"width":50,"height":50}}]})).unwrap();
        let mut report = inspect(&tree, 16, 8);
        super::apply_overlap_policy(&mut report,&serde_json::json!({"version":1,"screens":{"menu":[{"behind":"plate","front":"start","reason":"art beneath hit target"},{"behind":"plate","front":"other","reason":"background"}]}})).unwrap();
        assert_eq!(report.allowed_overlaps.len(), 2);
        assert_eq!(report.findings.len(), 1);
        assert!(!report.readable);
        assert!(super::apply_overlap_policy(&mut report,&serde_json::json!({"version":1,"screens":{"menu":[{"behind":"start","front":"other","reason":"cannot waive button overlap"}]}})).is_err());
    }

    #[test]
    fn panel_layers_require_explicit_policy_and_cannot_hide_text_or_controls() {
        let tree = UiTree::from_json(serde_json::json!({"kind":"screen","id":"menu","node":"menu","children":[
            {"kind":"panel","id":"surface","rect":{"x":0,"y":0,"width":50,"height":50},"style":{"background":[0,0,0,0.8]}},
            {"kind":"text","id":"title","text":"Title","rect":{"x":5,"y":30,"width":30,"height":10}},
            {"kind":"button","id":"button","action":"Start","text":"Start","rect":{"x":5,"y":5,"width":30,"height":10}},
            {"kind":"panel","id":"late","rect":{"x":5,"y":30,"width":30,"height":10}}
        ]})).unwrap();
        let mut report = inspect(&tree, 16, 8);
        assert!(!report.readable);
        super::apply_overlap_policy(&mut report, &serde_json::json!({"version":1,"screens":{"menu":[
            {"behind":"surface","front":"title","reason":"decorative panel behind heading"},
            {"behind":"surface","front":"button","reason":"decorative panel behind action"}
        ]}})).unwrap();
        assert_eq!(report.allowed_overlaps.len(), 2);
        assert!(!report.readable, "later panel still obscures title");
        for pair in [serde_json::json!({"behind":"late","front":"title","reason":"unsafe order"}), serde_json::json!({"behind":"title","front":"late","reason":"text cannot be waived"})] {
            assert!(super::apply_overlap_policy(&mut report, &serde_json::json!({"version":1,"screens":{"menu":[pair]}})).unwrap_err().contains("UI_OVERLAP_POLICY_UNSAFE"));
        }
    }
    use super::{DEFAULT_LAYOUT_COLS, DEFAULT_LAYOUT_ROWS, inspect};
    use crate::ui::UiTree;

    fn tree(children: serde_json::Value) -> UiTree {
        UiTree::from_json(serde_json::json!({
            "kind": "screen",
            "id": "test",
            "node": "test",
            "children": children,
        }))
        .unwrap()
    }

    fn mixed_background_policy(
        typed_count: usize,
        external_count: usize,
    ) -> (super::LayoutReport, serde_json::Value) {
        // Each typed surface owns a distinct group. They share one contained
        // label; the disjoint external art has one exact pair per label.
        // This reaches the output boundary below the pair-comparison budget.
        let mut children = (0..typed_count).map(|index| serde_json::json!({
            "kind":"panel","id":format!("typed{index}"),"background_for":{"screen":true},
            "rect":{"x":0,"y":0,"width":45,"height":100}
        })).collect::<Vec<_>>();
        children.push(serde_json::json!({"kind":"image","id":"art","asset":"asset://art","rect":{"x":50,"y":0,"width":45,"height":100}}));
        children.push(serde_json::json!({"kind":"text","id":"typed-label","text":"Label","rect":{"x":1,"y":1,"width":1,"height":1}}));
        children.extend((0..external_count).map(|index| serde_json::json!({
            "kind":"text", "id":format!("external{index}"), "text":"Label",
            "rect":{"x":51.0+(index%20) as f64*2.0,"y":1.0+(index/20) as f64*2.0,"width":1,"height":1}
        })));
        let tree = tree(serde_json::Value::Array(children));
        let policy = serde_json::json!({"version":1,"screens":{"test":(0..external_count).map(|index| serde_json::json!({
            "behind":"art", "front":format!("external{index}"), "reason":"Reviewed artwork beneath the label"
        })).collect::<Vec<_>>()}});
        (inspect(&tree, 16, 8), policy)
    }

    #[test]
    fn typed_and_external_overlap_evidence_share_the_exact_output_cap() {
        let limit = crate::ui::ui_contract().max_layout_findings;
        let (mut report, policy) = mixed_background_policy(limit / 2, limit - limit / 2);
        assert_eq!(report.declared_backgrounds.len(), limit / 2);
        assert!(report.allowed_overlaps.is_empty());
        assert_eq!(report.findings.len(), limit - limit / 2);
        super::apply_overlap_policy(&mut report, &policy).unwrap();
        assert_eq!(report.allowed_overlaps.len() + report.declared_backgrounds.len(), limit);
        assert!(report.findings.is_empty());
        assert!(report.readable);
    }

    #[test]
    fn combined_overlap_evidence_overflow_leaves_the_entire_report_unchanged() {
        let limit = crate::ui::ui_contract().max_layout_findings;
        let (mut report, policy) = mixed_background_policy(limit / 2, limit - limit / 2 + 1);
        let before = serde_json::to_value(&report).unwrap();
        let error = super::apply_overlap_policy(&mut report, &policy).unwrap_err();
        assert!(error.starts_with("UI_LAYOUT_WORK_LIMIT:"), "{error}");
        assert_eq!(serde_json::to_value(&report).unwrap(), before);
        assert!(!report.readable);
    }

    #[test]
    fn duplicate_external_pairs_cannot_amplify_evidence_at_the_combined_cap() {
        let limit = crate::ui::ui_contract().max_layout_findings;
        let (mut report, mut policy) = mixed_background_policy(limit / 2, limit - limit / 2);
        let pairs = policy["screens"]["test"].as_array_mut().unwrap();
        let originals = pairs.clone();
        pairs.extend(originals.clone());
        pairs.extend(originals);
        // The same ordered pair still records the first authored reason.
        pairs[limit - limit / 2]["reason"] = serde_json::json!("Repeated explanation");
        super::apply_overlap_policy(&mut report, &policy).unwrap();
        assert_eq!(report.allowed_overlaps.len() + report.declared_backgrounds.len(), limit);
        assert!(report.allowed_overlaps.iter().filter(|finding| finding.nodes[0] == "art").all(|finding| {
            finding.resolution == "Reviewed artwork beneath the label"
        }));
        assert!(report.readable);
    }

    #[test]
    fn invalid_duplicate_reason_is_rejected_without_partial_policy_mutation() {
        let (mut report, mut policy) = mixed_background_policy(1, 1);
        let pairs = policy["screens"]["test"].as_array_mut().unwrap();
        let mut duplicate = pairs[0].clone();
        duplicate["reason"] = serde_json::json!("  ");
        pairs.push(duplicate);
        let before = serde_json::to_value(&report).unwrap();
        assert_eq!(super::apply_overlap_policy(&mut report, &policy).unwrap_err(), "UI_OVERLAP_REASON_REQUIRED");
        assert_eq!(serde_json::to_value(&report).unwrap(), before);
    }

    #[test]
    fn declared_screen_background_covers_later_leaves_with_auditable_evidence() {
        let tree = tree(serde_json::json!([
            {"kind":"panel","id":"backdrop","background_for":{"screen":true},"rect":{"x":0,"y":0,"width":100,"height":100}},
            {"kind":"text","id":"title","text":"Title","rect":{"x":5,"y":70,"width":30,"height":10}},
            {"kind":"component","id":"actions","component":"ui.actions","rect":{"x":5,"y":5,"width":40,"height":20},"children":[
                {"kind":"button","id":"go","action":"Go","text":"Go","rect":{"x":5,"y":5,"width":30,"height":10}}
            ]}
        ]));
        let report = inspect(&tree, 16, 8);
        assert!(report.readable, "{:?}", report.findings);
        assert!(report.allowed_overlaps.is_empty());
        assert_eq!(report.declared_backgrounds.len(), 1);
        let group=&report.declared_backgrounds[0];
        assert_eq!(group.background,"backdrop");assert_eq!(group.background_node_index,0);
        assert_eq!(group.scope,crate::ui::UiBackgroundScope::Screen{screen:true});
        assert_eq!(group.pair_count,2);assert_eq!(group.examples,["title","go"]);
        assert!(super::to_markdown(&report).contains("1 declared background groups (2 proven overlaps)"));
    }

    #[test]
    fn declared_component_background_reaches_nested_descendants_only() {
        let tree = tree(serde_json::json!([
            {"kind":"component","id":"card","component":"ui.card","rect":{"x":0,"y":0,"width":60,"height":60},"children":[
                {"kind":"component","id":"art","component":"ui.art","rect":{"x":0,"y":0,"width":60,"height":60},"children":[
                    {"kind":"image","id":"surface","asset":"asset://card","background_for":{"component":"card"},"rect":{"x":0,"y":0,"width":60,"height":60}}
                ]},
                {"kind":"component","id":"contents","component":"ui.contents","rect":{"x":5,"y":5,"width":50,"height":50},"children":[
                    {"kind":"text","id":"title","text":"Title","rect":{"x":5,"y":40,"width":30,"height":10}},
                    {"kind":"button","id":"go","action":"Go","text":"Go","rect":{"x":5,"y":5,"width":30,"height":10}}
                ]}
            ]},
            {"kind":"component","id":"sibling","component":"ui.sibling","rect":{"x":40,"y":20,"width":10,"height":10},"children":[
                {"kind":"text","id":"outside","text":"Outside","rect":{"x":40,"y":20,"width":10,"height":10}}
            ]}
        ]));
        let report = inspect(&tree, 16, 8);
        assert!(report.allowed_overlaps.is_empty());
        assert_eq!(report.declared_backgrounds.len(),1);
        assert_eq!(report.declared_backgrounds[0].pair_count,2);
        assert_eq!(report.declared_backgrounds[0].scope,crate::ui::UiBackgroundScope::Component{component:"card".into()});
        assert_eq!(report.findings.len(), 1);
        assert_eq!(report.findings[0].nodes, ["surface", "outside"]);
        assert!(!report.readable, "a same-coordinate sibling is outside the declared scope");
    }

    #[test]
    fn background_declaration_preserves_partial_and_foreground_collisions() {
        let tree = tree(serde_json::json!([
            {"kind":"panel","id":"surface","background_for":{"screen":true},"rect":{"x":0,"y":0,"width":30,"height":30}},
            {"kind":"text","id":"partial","text":"Partial","rect":{"x":25,"y":20,"width":10,"height":5}},
            {"kind":"text","id":"label","text":"Label","rect":{"x":5,"y":5,"width":10,"height":5}},
            {"kind":"button","id":"button","action":"Go","text":"Go","rect":{"x":5,"y":5,"width":10,"height":5}}
        ]));
        let report = inspect(&tree, 16, 8);
        assert_eq!(report.declared_backgrounds.len(),1);
        assert_eq!(report.declared_backgrounds[0].pair_count,2);
        assert_eq!(report.findings.len(), 2);
        assert!(report.findings.iter().any(|finding| finding.nodes == ["surface", "partial"]));
        assert!(report.findings.iter().any(|finding| finding.nodes == ["label", "button"]));
        assert!(!report.readable);
    }

    #[test]
    fn exact_art_policy_still_supports_partial_pairs_alongside_declared_backgrounds() {
        let tree = tree(serde_json::json!([
            {"kind":"panel","id":"backdrop","background_for":{"screen":true},"rect":{"x":0,"y":0,"width":100,"height":100}},
            {"kind":"image","id":"art","asset":"asset://art","rect":{"x":0,"y":0,"width":30,"height":30}},
            {"kind":"button","id":"partial","action":"Go","text":"Go","rect":{"x":25,"y":20,"width":10,"height":5}}
        ]));
        let mut report = inspect(&tree, 16, 8);
        assert_eq!(report.declared_backgrounds.len(),1);
        assert_eq!(report.declared_backgrounds[0].pair_count,2);
        assert_eq!(report.findings.len(), 1);
        super::apply_overlap_policy(&mut report, &serde_json::json!({"version":1,"screens":{"test":[
            {"behind":"art","front":"partial","reason":"Explicitly reviewed partial artwork beneath the input"}
        ]}})).unwrap();
        assert!(report.readable);
        assert_eq!(report.allowed_overlaps.len(), 1);
        assert_eq!(report.allowed_overlaps[0].nodes, ["art", "partial"]);
        assert_eq!(report.allowed_overlaps[0].resolution, "Explicitly reviewed partial artwork beneath the input");
    }

    #[test]
    fn later_declared_background_cannot_waive_its_occlusion_of_earlier_content() {
        let tree = tree(serde_json::json!([
            {"kind":"text","id":"earlier","text":"Earlier","rect":{"x":5,"y":70,"width":30,"height":10}},
            {"kind":"panel","id":"late","background_for":{"screen":true},"style":{"background":[0,0,0,1]},"rect":{"x":0,"y":0,"width":100,"height":100}},
            {"kind":"button","id":"later","action":"Go","text":"Go","rect":{"x":5,"y":5,"width":30,"height":10}}
        ]));
        let report = inspect(&tree, 16, 8);
        assert_eq!(report.declared_backgrounds.len(),1);
        assert_eq!(report.declared_backgrounds[0].background,"late");
        assert_eq!(report.declared_backgrounds[0].examples,["later"]);
        assert_eq!(report.findings.len(), 1);
        assert_eq!(report.findings[0].nodes, ["earlier", "late"]);
        assert!(!report.readable);
    }

    #[test]
    fn background_inspection_stops_at_the_scroll_coordinate_boundary() {
        let tree = tree(serde_json::json!([
            {"kind":"panel","id":"backdrop","background_for":{"screen":true},"rect":{"x":0,"y":0,"width":100,"height":100}},
            {"kind":"scroll_view","id":"viewport","viewport":{"left":20,"top":20,"width":40,"height":40},"scroll":{"axis":"vertical"},"children":[
                {"kind":"component","id":"local_card","component":"ui.card","rect":{"x":0,"y":0,"width":30,"height":30},"children":[
                    {"kind":"panel","id":"local_surface","background_for":{"component":"local_card"},"rect":{"x":0,"y":0,"width":30,"height":30}},
                    {"kind":"text","id":"local_label","text":"Local","rect":{"x":5,"y":5,"width":20,"height":5}}
                ]}
            ]}
        ]));
        let report = inspect(&tree, 16, 8);
        assert_eq!(report.nodes.len(), 2);
        assert_eq!(report.nodes[1].id, "viewport");
        assert_eq!(report.declared_backgrounds.len(),1);
        assert_eq!(report.declared_backgrounds[0].background,"backdrop");
        assert_eq!(report.declared_backgrounds[0].examples,["viewport"]);
        assert!(report.assumptions.iter().any(|assumption| assumption.contains("local/virtual content")));
    }

    #[test]
    fn intentional_background_evidence_is_bounded_without_claiming_a_pass() {
        // Each surface is a distinct authored background. Grouping cannot
        // bypass the evidence cap, even when all its pairs are intentional.
        let count = crate::ui::ui_contract().max_layout_findings + 2;
        let tree = tree(serde_json::json!((0..count).map(|index| serde_json::json!({
            "kind":"panel", "id":format!("surface{index}"), "background_for":{"screen":true},
            "rect":{"x":0,"y":0,"width":100,"height":100}
        })).collect::<Vec<_>>()));
        let mut report = inspect(&tree, 16, 8);
        assert_eq!(report.nodes.len(), count);
        assert!(report.allowed_overlaps.is_empty());
        assert_eq!(report.declared_backgrounds.len(), crate::ui::ui_contract().max_layout_findings);
        assert_eq!(report.findings.len(), 1);
        assert_eq!(report.findings[0].code, "UI_LAYOUT_WORK_LIMIT");
        assert!(report.findings[0].detail.contains("allowed_overlaps="));
        super::apply_overlap_policy(&mut report, &serde_json::json!({"version":1,"screens":{"test":[]}})).unwrap();
        assert!(!report.readable, "an external art policy cannot clear an incomplete inspection");
    }

    #[test]
    fn one_background_summarizes_more_than_the_evidence_limit_without_skipping_pairs() {
        let count = crate::ui::ui_contract().max_layout_findings + 26;
        let mut children=vec![serde_json::json!({"kind":"panel","id":"surface","background_for":{"screen":true},
            "rect":{"x":0,"y":0,"width":100,"height":100}})];
        children.extend((0..count).map(|index|serde_json::json!({"kind":"text","id":format!("label{index}"),"text":"x",
            "rect":{"x":1.0+(index%40) as f64*2.0,"y":1.0+(index/40) as f64*2.0,"width":1,"height":1}})));
        let report=inspect(&tree(serde_json::Value::Array(children)),16,8);
        assert!(report.readable,"{:?}",report.findings);
        assert_eq!(report.nodes.len(),count+1);assert_eq!(report.declared_backgrounds.len(),1);
        assert_eq!(report.declared_backgrounds[0].pair_count,count);
        assert_eq!(report.declared_backgrounds[0].examples,["label0","label1"]);
        assert!(report.allowed_overlaps.is_empty());
    }

    #[test]
    fn grouped_backgrounds_never_waive_interactive_pairs() {
        let mut children=(0..3).map(|index|serde_json::json!({"kind":"panel","id":format!("surface{index}"),
            "background_for":{"screen":true},"rect":{"x":0,"y":0,"width":100,"height":100}})).collect::<Vec<_>>();
        children.extend(["one","two"].map(|id|serde_json::json!({"kind":"button","id":id,"action":id,"text":id,
            "rect":{"x":10,"y":10,"width":20,"height":10}})));
        let report=inspect(&tree(serde_json::Value::Array(children)),16,8);
        assert_eq!(report.declared_backgrounds.len(),3);
        assert_eq!(report.declared_backgrounds.iter().map(|g|g.pair_count).collect::<Vec<_>>(),[4,3,2]);
        assert!(report.declared_backgrounds.iter().all(|g|g.examples.len()<=2));
        assert_eq!(report.findings.len(),1);assert_eq!(report.findings[0].nodes,["one","two"]);
        assert!(!report.readable);
    }

    #[test]
    fn actual_background_and_scope_identity_never_merge_duplicate_internal_ids() {
        let component=|suffix:&str|serde_json::json!({"kind":"component","id":format!("owner{suffix}"),"component":"same.type",
            "rect":{"x":0,"y":0,"width":50,"height":50},"children":[
                {"kind":"panel","id":format!("surface{suffix}"),"background_for":{"component":format!("owner{suffix}")},"rect":{"x":0,"y":0,"width":50,"height":50}},
                {"kind":"text","id":format!("label{suffix}"),"text":"x","rect":{"x":5,"y":5,"width":10,"height":10}}]});
        let mut tree=tree(serde_json::json!([component("a"),component("b")]));
        // Exercise an internally constructed invalid duplicate-ID tree. Group
        // identity must not merge owners just because their strings coincide.
        for node in &mut tree.children {
            if let crate::ui::UiNode::Component{id,children,..}=node {
                *id="owner".into();
                if let crate::ui::UiNode::Panel{id,background_for,..}=&mut children[0] {
                    *id="surface".into();*background_for=Some(crate::ui::UiBackgroundScope::Component{component:"owner".into()});
                }
            }
        }
        let report=inspect(&tree,16,8);
        assert_eq!(report.declared_backgrounds.len(),2);
        assert_eq!(report.declared_backgrounds.iter().map(|g|g.background_node_index).collect::<Vec<_>>(),[0,2]);
        assert!(report.declared_backgrounds.iter().all(|g|g.background=="surface"&&g.pair_count==1));
        assert_eq!(report.findings.len(),4,"same-named unrelated owners must not gain scope coverage");
        assert_eq!(serde_json::to_value(&report).unwrap(),serde_json::to_value(inspect(&tree,16,8)).unwrap(),"lookup pointer values must not change output");
    }

    #[test]
    fn retained_and_inline_batch_backgrounds_have_identical_layout_evidence() {
        let bounds=crate::ui::UiRect{x:0.,y:0.,width:100.,height:100.};
        let definition=crate::ui::UiImageBatchDefinition{bounds,quads:vec![crate::ui::UiImageQuad{
            asset:"texture://art".into(),rect:bounds,source:None,opacity:None,tint:None};2]};
        let mut world=crate::world::World::default();
        world.define_ui_image_batch("shared-art".into(),definition.clone(),None).unwrap();
        let screen=|node|serde_json::json!({"kind":"screen","id":"same","node":"same","children":[node,
            {"kind":"button","id":"one","action":"One","text":"One","rect":{"x":10,"y":10,"width":20,"height":10}},
            {"kind":"button","id":"two","action":"Two","text":"Two","rect":{"x":10,"y":10,"width":20,"height":10}}]});
        let inline=UiTree::from_json(screen(serde_json::json!({"kind":"image_batch","id":"art","rect":bounds,
            "background_for":{"screen":true},"quads":definition.quads}))).unwrap();
        let retained=UiTree::from_json_for_viewport_with_resources(screen(serde_json::json!({"kind":"image_batch","id":"art","rect":bounds,
            "background_for":{"screen":true},"content":"shared-art"})),16./9.,&world.ui_image_batches).unwrap();
        let a=inspect(&inline,16,8);let b=inspect(&retained,16,8);
        assert_eq!(a.usage.logical_nodes,5);assert_eq!(a.declared_backgrounds[0].pair_count,2);
        assert_eq!(a.findings.len(),1);assert_eq!(serde_json::to_value(a).unwrap(),serde_json::to_value(b).unwrap());
    }

    #[test]
    fn background_declarations_do_not_bypass_the_pair_comparison_budget() {
        // Enough non-overlapping leaves exceed the pair budget without
        // exhausting either findings or intentional-overlap output.
        let mut children = vec![serde_json::json!({
            "kind":"panel","id":"surface","background_for":{"screen":true},
            "rect":{"x":0,"y":0,"width":1,"height":1}
        })];
        children.extend((0..1500).map(|index| serde_json::json!({
            "kind":"text", "id":format!("label{index}"), "text":"x",
            "rect":{"x":2.0+(index%95) as f64,"y":2.0+(index/95) as f64,"width":0.5,"height":0.5}
        })));
        let tree = tree(serde_json::Value::Array(children));
        let report = inspect(&tree, 16, 8);
        assert!(report.allowed_overlaps.is_empty());
        assert_eq!(report.findings.len(), 1);
        assert_eq!(report.findings[0].code, "UI_LAYOUT_WORK_LIMIT");
        assert!(!report.readable);
    }

    #[test]
    fn large_overlapping_screens_bound_diagnostics_without_claiming_a_pass() {
        let tree=tree(serde_json::json!((0..2000).map(|i|serde_json::json!({"kind":"text","id":format!("n{i}"),"text":"x","rect":{"x":0,"y":0,"width":10,"height":10}})).collect::<Vec<_>>()));
        let report = inspect(&tree, 16, 8);
        assert_eq!(report.nodes.len(), 2000);
        assert_eq!(report.usage.logical_nodes, 2000);
        assert!(!report.readable);
        assert_eq!(report.findings.last().unwrap().code, "UI_LAYOUT_WORK_LIMIT");
        assert_eq!(
            report.findings.len(),
            crate::ui::ui_contract().max_layout_findings + 1
        );
    }

    /// A name plate authored around the stage centre, as `follow` requires:
    /// its paper declares itself the plate's own background.
    fn plate(id: &str, entity: &str, text: &str) -> serde_json::Value {
        serde_json::json!({"kind":"component","id":id,"component":"town.name","follow":{"entity":entity},
            "rect":{"x":47.0,"y":49.0,"width":6.0,"height":2.0},"children":[
                {"kind":"panel","id":format!("{id}-paper"),"background_for":{"component":id},"rect":{"x":47.0,"y":49.0,"width":6.0,"height":2.0}},
                {"kind":"text","id":format!("{id}-text"),"text":text,"rect":{"x":47.5,"y":49.2,"width":5.0,"height":1.6}}]})
    }

    /// The tree as hosts draw it: each followed entity projected to a stage point.
    fn presented(children: serde_json::Value, points: &[(&str, (f64, f64))]) -> UiTree {
        tree(children).resolve_follow(|follow| points.iter().find(|(entity, _)| *entity == follow.entity).map(|(_, point)| *point))
    }

    #[test]
    fn two_world_labels_crossing_are_evidence_not_findings() {
        // A name under one person's feet and a trade over a neighbour's head.
        let tree = presented(serde_json::json!([plate("name-1", "npc-1", "Hu"), plate("job-2", "npc-2", "Smith")]),
            &[("npc-1", (50.0, 50.0)), ("npc-2", (52.0, 50.5))]);
        let report = inspect(&tree, 16, 8);
        assert!(report.readable, "{:?}", report.findings);
        assert_eq!(report.world_label_overlaps.len(), 1);
        let group = &report.world_label_overlaps[0];
        assert_eq!(group.code, "UI_WORLD_LABEL_OVERLAP");
        assert_eq!(group.components, ["name-1", "job-2"]);
        assert_eq!(group.entities, ["npc-1", "npc-2"]);
        assert_eq!(group.pair_count, 4, "paper/paper, paper/text, text/paper and text/text all cross");
        assert_eq!(group.examples, [["name-1-paper", "job-2-paper"], ["name-1-paper", "job-2-text"]]);
        // Each plate's own paper is still proven by its declaration, not by this rule.
        assert_eq!(report.declared_backgrounds.len(), 2);
        assert!(report.declared_backgrounds.iter().all(|group| group.pair_count == 1));
        assert_eq!(report.nodes.iter().map(|node| node.world_label.as_deref()).collect::<Vec<_>>(),
            [Some("name-1"), Some("name-1"), Some("job-2"), Some("job-2")]);
        assert!(super::to_markdown(&report).contains("1 world-label overlaps (4 leaf pairs, not findings)"));
        let json = serde_json::to_value(&report).unwrap();
        assert_eq!(json["world_label_overlaps"][0]["code"], "UI_WORLD_LABEL_OVERLAP");
        assert_eq!(json["nodes"][0]["world_label"], "name-1");
    }

    #[test]
    fn a_world_label_over_a_window_hud_or_button_is_still_a_finding() {
        let tree = presented(serde_json::json!([
            {"kind":"text","id":"hud-title","text":"Town","rect":{"x":40.0,"y":60.0,"width":20.0,"height":3.0}},
            plate("name-1", "npc-1", "Hu"),
            {"kind":"component","id":"window","component":"ui.window","rect":{"x":0.0,"y":0.0,"width":40.0,"height":40.0},"children":[
                {"kind":"text","id":"window-body","text":"Body","rect":{"x":2.0,"y":20.0,"width":30.0,"height":4.0}},
                {"kind":"button","id":"window-close","action":"Close","text":"Close","rect":{"x":2.0,"y":2.0,"width":10.0,"height":4.0}}]}
        ]), &[("npc-1", (50.0, 61.0))]);
        let report = inspect(&tree, 16, 8);
        assert!(!report.readable);
        assert!(report.world_label_overlaps.is_empty());
        assert!(report.findings.iter().any(|finding| finding.nodes == ["hud-title", "name-1-text"]));
        // The same plate projected onto the window's text and its button.
        for (point, other) in [((17.0, 21.0), "window-body"), ((7.0, 3.0), "window-close")] {
            let report = inspect(&presented(serde_json::json!([plate("name-1", "npc-1", "Hu"),
                {"kind":"component","id":"window","component":"ui.window","rect":{"x":0.0,"y":0.0,"width":40.0,"height":40.0},"children":[
                    {"kind":"text","id":"window-body","text":"Body","rect":{"x":2.0,"y":20.0,"width":30.0,"height":4.0}},
                    {"kind":"button","id":"window-close","action":"Close","text":"Close","rect":{"x":2.0,"y":2.0,"width":10.0,"height":4.0}}]}
            ]), &[("npc-1", point)]), 16, 8);
            assert!(!report.readable, "{other}");
            assert!(report.world_label_overlaps.is_empty());
            assert!(report.findings.iter().any(|finding| finding.nodes == ["name-1-text", other]), "{other}: {:?}", report.findings);
        }
    }

    #[test]
    fn a_clickable_head_hint_follows_as_art_and_clicks_through_an_input_region() {
        // The envelope's art follows the person; its click stays an ordinary,
        // paintless input region. A button in its place still collides.
        let hint = serde_json::json!({"kind":"component","id":"tale-2","component":"town.tale","follow":{"entity":"npc-2"},
            "rect":{"x":48.5,"y":49.0,"width":3.0,"height":3.0},"children":[
                {"kind":"image","id":"tale-2-art","asset":"asset://envelope","rect":{"x":48.5,"y":49.0,"width":3.0,"height":3.0}}]});
        let click = |kind: &str| {
            let mut node = serde_json::json!({"kind":kind,"id":"tale-2-open","action":"OpenTale","rect":{"x":48.5,"y":49.0,"width":3.0,"height":3.0}});
            if kind == "button" { node["text"] = serde_json::json!(""); }
            node
        };
        let points = [("npc-2", (50.0, 50.0))];
        let report = inspect(&presented(serde_json::json!([click("input_region"), hint.clone(), plate("job-2", "npc-2", "Smith")]), &points), 16, 8);
        assert!(report.readable, "{:?}", report.findings);
        assert_eq!(report.world_label_overlaps.len(), 1);
        assert_eq!(report.world_label_overlaps[0].components, ["tale-2", "job-2"]);
        let report = inspect(&presented(serde_json::json!([click("button"), hint, plate("job-2", "npc-2", "Smith")]), &points), 16, 8);
        assert!(!report.readable);
        assert!(report.findings.iter().any(|finding| finding.nodes == ["tale-2-open", "job-2-text"]));
    }

    #[test]
    fn ordinary_texts_and_leaves_inside_one_world_label_keep_the_normal_rule() {
        let report = inspect(&tree(serde_json::json!([
            {"kind":"component","id":"a","component":"ui.label","rect":{"x":10.0,"y":10.0,"width":20.0,"height":5.0},"children":[
                {"kind":"text","id":"a-text","text":"A","rect":{"x":10.0,"y":10.0,"width":20.0,"height":5.0}}]},
            {"kind":"component","id":"b","component":"ui.label","rect":{"x":15.0,"y":11.0,"width":20.0,"height":5.0},"children":[
                {"kind":"text","id":"b-text","text":"B","rect":{"x":15.0,"y":11.0,"width":20.0,"height":5.0}}]}
        ])), 16, 8);
        assert!(!report.readable);
        assert!(report.world_label_overlaps.is_empty());
        assert_eq!(report.findings[0].nodes, ["a-text", "b-text"]);
        // Two texts inside one plate are that plate's own layout.
        let crowded = presented(serde_json::json!([{"kind":"component","id":"name-1","component":"town.name","follow":{"entity":"npc-1"},
            "rect":{"x":45.0,"y":49.0,"width":10.0,"height":2.0},"children":[
                {"kind":"text","id":"given","text":"Hu","rect":{"x":45.0,"y":49.0,"width":6.0,"height":2.0}},
                {"kind":"text","id":"family","text":"Fei","rect":{"x":49.0,"y":49.0,"width":6.0,"height":2.0}}]}]),
            &[("npc-1", (50.0, 50.0))]);
        let report = inspect(&crowded, 16, 8);
        assert!(!report.readable);
        assert!(report.world_label_overlaps.is_empty());
        assert_eq!(report.findings[0].nodes, ["given", "family"]);
    }

    #[test]
    fn world_label_groups_share_the_evidence_cap() {
        // n mutually overlapping plates make n(n-1)/2 distinct component pairs.
        let limit = crate::ui::ui_contract().max_layout_findings;
        let mut count = 2;
        while count * (count - 1) / 2 <= limit { count += 1; }
        let plates = (0..count).map(|index| serde_json::json!({"kind":"component","id":format!("p{index}"),"component":"town.name",
            "follow":{"entity":format!("e{index}")},"rect":{"x":47.0,"y":49.0,"width":6.0,"height":2.0},"children":[
                {"kind":"text","id":format!("p{index}-text"),"text":"x","rect":{"x":47.0,"y":49.0,"width":6.0,"height":2.0}}]})).collect::<Vec<_>>();
        let report = inspect(&tree(serde_json::Value::Array(plates)), 16, 8);
        assert_eq!(report.world_label_overlaps.len(), limit);
        assert_eq!(report.findings.len(), 1);
        assert_eq!(report.findings[0].code, "UI_LAYOUT_WORK_LIMIT");
        assert!(report.findings[0].detail.contains(&format!("world_label_overlaps={limit}")));
        assert!(!report.readable, "an incomplete inspection never passes");

        // An external policy cannot add evidence past the same cap.
        let mut plates = (0..count - 1).map(|index| serde_json::json!({"kind":"component","id":format!("p{index}"),"component":"town.name",
            "follow":{"entity":format!("e{index}")},"rect":{"x":47.0,"y":49.0,"width":6.0,"height":2.0},"children":[
                {"kind":"text","id":format!("p{index}-text"),"text":"x","rect":{"x":47.0,"y":49.0,"width":6.0,"height":2.0}}]})).collect::<Vec<_>>();
        let groups = (count - 1) * (count - 2) / 2;
        let spare = limit - groups;
        plates.push(serde_json::json!({"kind":"image","id":"art","asset":"asset://art","rect":{"x":0.0,"y":0.0,"width":20.0,"height":20.0}}));
        plates.extend((0..=spare).map(|index| serde_json::json!({"kind":"text","id":format!("t{index}"),"text":"x",
            "rect":{"x":1.0+index as f64 * 0.5,"y":1.0,"width":0.4,"height":0.4}})));
        let mut report = inspect(&tree(serde_json::Value::Array(plates)), 16, 8);
        assert_eq!(report.world_label_overlaps.len(), groups);
        let policy = serde_json::json!({"version":1,"screens":{"test":(0..=spare).map(|index| serde_json::json!({
            "behind":"art","front":format!("t{index}"),"reason":"Reviewed artwork beneath the label"})).collect::<Vec<_>>()}});
        let before = serde_json::to_value(&report).unwrap();
        let error = super::apply_overlap_policy(&mut report, &policy).unwrap_err();
        assert!(error.starts_with("UI_LAYOUT_WORK_LIMIT:"), "{error}");
        assert_eq!(serde_json::to_value(&report).unwrap(), before);
    }

    #[test]
    fn a_policy_pair_between_two_world_labels_is_stale() {
        let tree = presented(serde_json::json!([plate("name-1", "npc-1", "Hu"), plate("job-2", "npc-2", "Smith")]),
            &[("npc-1", (50.0, 50.0)), ("npc-2", (52.0, 50.5))]);
        let mut report = inspect(&tree, 16, 8);
        let before = serde_json::to_value(&report).unwrap();
        let error = super::apply_overlap_policy(&mut report, &serde_json::json!({"version":1,"screens":{"test":[
            {"behind":"name-1-paper","front":"job-2-text","reason":"no second approval"}]}})).unwrap_err();
        assert!(error.starts_with("UI_OVERLAP_POLICY_STALE:") && error.contains("world_label_overlaps"), "{error}");
        assert_eq!(serde_json::to_value(&report).unwrap(), before);
    }

    #[test]
    fn a_clean_screen_reports_no_findings_and_draws_its_boxes() {
        let tree = tree(serde_json::json!([
            {"kind": "text", "id": "title", "rect": {"x": 10.0, "y": 80.0, "width": 80.0, "height": 8.0}, "text": "Title"},
            {"kind": "button", "id": "go", "rect": {"x": 10.0, "y": 10.0, "width": 30.0, "height": 8.0}, "text": "Go", "action": "Go"}
        ]));
        let report = inspect(&tree, DEFAULT_LAYOUT_COLS, DEFAULT_LAYOUT_ROWS);
        assert!(report.readable, "{:?}", report.findings);
        assert!(report.ascii.contains("Title"));
        assert!(report.ascii.contains("Go"));
        assert!(!report.ascii.contains('#'));
    }

    #[test]
    fn overlapping_nodes_are_reported_and_marked_in_the_picture() {
        let tree = tree(serde_json::json!([
            {"kind": "text", "id": "left", "rect": {"x": 10.0, "y": 50.0, "width": 30.0, "height": 10.0}, "text": ""},
            {"kind": "text", "id": "right", "rect": {"x": 30.0, "y": 50.0, "width": 30.0, "height": 10.0}, "text": ""}
        ]));
        let report = inspect(&tree, DEFAULT_LAYOUT_COLS, DEFAULT_LAYOUT_ROWS);
        assert!(!report.readable);
        let overlap = report
            .findings
            .iter()
            .find(|finding| finding.code == "UI_NODES_OVERLAP")
            .expect("overlap finding");
        assert_eq!(overlap.nodes, vec!["left".to_string(), "right".to_string()]);
        assert!(report.ascii.contains('#'), "{}", report.ascii);
    }

    /// Text fullness rests on guessed font metrics, so it is reported as a
    /// number and never as a verdict. A rule that guesses cannot be a gate.
    #[test]
    fn text_fullness_is_measured_but_never_becomes_a_finding() {
        let tree = tree(serde_json::json!([
            {"kind": "text", "id": "cramped", "rect": {"x": 0.0, "y": 0.0, "width": 4.0, "height": 6.0}, "text": "a very long label"},
            {"kind": "text", "id": "roomy", "rect": {"x": 0.0, "y": 50.0, "width": 60.0, "height": 6.0}, "text": "ok"}
        ]));
        let report = inspect(&tree, DEFAULT_LAYOUT_COLS, DEFAULT_LAYOUT_ROWS);
        assert!(report.readable, "{:?}", report.findings);
        let cramped = &report.nodes[0];
        let roomy = &report.nodes[1];
        assert!(cramped.text_fit > 2.0, "{}", cramped.text_fit);
        assert!(roomy.text_fit < 0.2, "{}", roomy.text_fit);
    }

    #[test]
    fn nested_components_are_inspected_by_their_visible_leaves() {
        let tree = tree(serde_json::json!([
            {"kind": "component", "id": "toolbar", "component": "ui.toolbar", "rect": {"x": 0.0, "y": 80.0, "width": 100.0, "height": 20.0}, "children": [
                {"kind": "image", "id": "logo", "asset": "asset://ui/logo", "rect": {"x": 5.0, "y": 85.0, "width": 10.0, "height": 10.0}},
                {"kind": "button", "id": "save", "text": "Save", "action": "Save", "rect": {"x": 20.0, "y": 85.0, "width": 20.0, "height": 10.0}}
            ]}
        ]));
        let report = inspect(&tree, DEFAULT_LAYOUT_COLS, DEFAULT_LAYOUT_ROWS);
        assert!(report.readable, "{:?}", report.findings);
        assert_eq!(
            report
                .nodes
                .iter()
                .map(|node| node.id.as_str())
                .collect::<Vec<_>>(),
            vec!["logo", "save"]
        );
        assert_eq!(report.nodes[0].kind, "image");
        assert_eq!(report.nodes[0].asset.as_deref(), Some("asset://ui/logo"));
        assert!(report.ascii.contains('@'));
    }
}
