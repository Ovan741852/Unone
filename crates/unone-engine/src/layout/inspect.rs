//! The structural inspection of one UI tree. Every pair of overlapping leaves
//! is declared overlay art, a declared background, two world labels crossing,
//! or else a finding.
use std::{collections::BTreeMap, ops::ControlFlow};

use super::*;

/// Inspect one UI tree: draw it, and report what is structurally wrong.
pub fn inspect(tree: &UiTree, cols: usize, rows: usize) -> LayoutReport {
    let cols = cols.clamp(16, 400);
    let rows = rows.clamp(8, 200);
    let mut leaves = Vec::new();
    inspection_leaves(&tree.children, &mut Vec::new(), &mut leaves);
    let nodes = leaves.iter().map(|leaf| layout_node(leaf, tree.viewport_aspect)).collect();
    let mut overlaps = Overlaps::default();
    overlaps.compare_pairs(&leaves, tree.viewport_aspect);
    let Overlaps { findings, backgrounds, overlays, world_labels, .. } = overlaps;
    LayoutReport {
        usage: tree.usage(),
        declared_backgrounds: backgrounds,
        declared_overlays: overlays,
        world_label_overlaps: world_labels,
        allowed_overlaps: Vec::new(),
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

/// The report's record of one leaf, with how full its text is.
fn layout_node(leaf: &InspectionLeaf<'_>, aspect: f64) -> LayoutNode {
    let node = leaf.node;
    let (kind, id, rect, text, action, asset) = node_parts(node);
    // Out-of-bounds rects cannot reach here: UiTree::from_json already
    // rejects anything outside the 0..100 design space.
    let text_fit = if text.is_empty() || rect.width <= 0.0 {
        0.0
    } else {
        let padding = node.style().and_then(|style| style.padding).unwrap_or_default();
        let content_width = (rect.width - (padding.left + padding.right) / aspect).max(f64::EPSILON);
        (needed_width(text, rect, node.style(), aspect) / content_width * 100.0).round() / 100.0
    };
    LayoutNode {
        id: id.to_string(),
        kind: kind.to_string(),
        rect: *rect,
        paint_rect: if kind == "input_region" {
            None
        } else {
            Some(node.style().and_then(|s| s.text_shadow).map_or(*rect, |s| s.paint_rect(*rect, aspect)))
        },
        text: text.to_string(),
        action: action.map(str::to_string),
        asset: asset.map(str::to_string),
        text_fit,
        world_label: following_component(leaf).map(|component| component.id().to_string()),
    }
}

/// What comparing the leaf pairs found. Findings have their own budget, and
/// every evidence group shares one (`max_layout_findings` each).
#[derive(Default)]
struct Overlaps {
    comparisons: usize,
    findings: Vec<LayoutFinding>,
    backgrounds: Vec<LayoutBackgroundEvidence>,
    /// Leaf ordinal and actual owner instance (lookup only) to its group.
    background_groups: BTreeMap<(usize, Option<usize>), usize>,
    overlays: Vec<LayoutOverlayEvidence>,
    /// Overlay leaf ordinal to its group.
    overlay_groups: BTreeMap<usize, usize>,
    world_labels: Vec<LayoutWorldLabelEvidence>,
    /// The two actual component instances (lookup only) to their group.
    world_label_groups: BTreeMap<(usize, usize), usize>,
}

impl Overlaps {
    /// Compares every earlier leaf with every later one, and stops with a
    /// work-limit finding once a budget runs out.
    fn compare_pairs(&mut self, leaves: &[InspectionLeaf<'_>], aspect: f64) {
        for (index, left) in leaves.iter().enumerate() {
            for (right_index, right) in leaves.iter().enumerate().skip(index + 1) {
                self.comparisons += 1;
                if self.comparisons > crate::ui::ui_contract().max_layout_comparisons
                    || self.findings.len() >= crate::ui::ui_contract().max_layout_findings
                {
                    self.stop();
                    return;
                }
                let Some((left_bounds, right_bounds)) = collision_bounds(left.node, right.node, aspect) else {
                    continue;
                };
                if let Some((x, y)) = overlap(&left_bounds, &right_bounds)
                    && self.record((index, left), (right_index, right), x, y).is_break()
                {
                    return;
                }
            }
        }
    }

    /// Files one overlapping pair as evidence or as a finding. Breaks when a
    /// new evidence group does not fit the shared budget.
    fn record(
        &mut self,
        (index, left): (usize, &InspectionLeaf<'_>),
        (right_index, right): (usize, &InspectionLeaf<'_>),
        x: f64,
        y: f64,
    ) -> ControlFlow<()> {
        let (_, left_id, left_rect, _, _, _) = node_parts(left.node);
        let (_, right_id, right_rect, _, _, _) = node_parts(right.node);
        // The author explicitly permits transient image-only artwork to
        // cross ordinary UI and a later transition curtain. It never
        // exempts interactive/text pairs, reorders paint or captures input.
        let overlay = if right.node.decorative_overlay() {
            Some((right_index, right.node, left_id))
        } else if left.node.decorative_overlay() {
            Some((index, left.node, right_id))
        } else {
            None
        };
        if let Some((ordinal, node, other)) = overlay {
            return self.add_overlay(ordinal, node, other);
        }
        // Classify explicit ownership before accumulating collision
        // findings. Art beneath a whole component is declared once.
        if let Some((scope, owner)) = declared_background_scope(left, right) {
            return self.add_background((index, left_id), scope, owner, right_id);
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
            return self.add_world_label(earlier, later, [left_id, right_id]);
        }
        self.findings.push(overlap_finding((left_id, left_rect), (right_id, right_rect), x, y));
        ControlFlow::Continue(())
    }

    fn add_overlay(&mut self, ordinal: usize, node: &UiNode, other: &str) -> ControlFlow<()> {
        let group = if let Some(&group) = self.overlay_groups.get(&ordinal) {
            group
        } else {
            if !self.group_fits() {
                return ControlFlow::Break(());
            }
            let group = self.overlays.len();
            self.overlay_groups.insert(ordinal, group);
            self.overlays.push(LayoutOverlayEvidence {
                overlay: node.id().to_string(),
                overlay_node_index: ordinal,
                pair_count: 0,
                examples: Vec::new(),
            });
            group
        };
        let evidence = &mut self.overlays[group];
        evidence.pair_count += 1;
        if evidence.examples.len() < 2 {
            evidence.examples.push(other.to_string());
        }
        ControlFlow::Continue(())
    }

    fn add_background(
        &mut self,
        (index, background): (usize, &str),
        scope: &UiBackgroundScope,
        owner: Option<&UiNode>,
        front: &str,
    ) -> ControlFlow<()> {
        // Ordinal + actual owner identity, never an authored ID,
        // component type or retained resource ID. Pointer identity
        // is lookup-only; output order follows the pair traversal.
        let key = (index, owner.map(|node| node as *const UiNode as usize));
        let group_index = if let Some(&group_index) = self.background_groups.get(&key) {
            group_index
        } else {
            if !self.group_fits() {
                return ControlFlow::Break(());
            }
            let group_index = self.backgrounds.len();
            self.backgrounds.push(LayoutBackgroundEvidence {
                background: background.to_string(),
                background_node_index: index,
                scope: scope.clone(),
                pair_count: 0,
                examples: Vec::new(),
            });
            self.background_groups.insert(key, group_index);
            group_index
        };
        let group = &mut self.backgrounds[group_index];
        group.pair_count += 1;
        if group.examples.len() < 2 {
            group.examples.push(front.to_string());
        }
        ControlFlow::Continue(())
    }

    fn add_world_label(&mut self, earlier: &UiNode, later: &UiNode, [left_id, right_id]: [&str; 2]) -> ControlFlow<()> {
        let key = (earlier as *const UiNode as usize, later as *const UiNode as usize);
        let group_index = if let Some(&group_index) = self.world_label_groups.get(&key) {
            group_index
        } else {
            if !self.group_fits() {
                return ControlFlow::Break(());
            }
            let group_index = self.world_labels.len();
            self.world_labels.push(LayoutWorldLabelEvidence {
                code: "UI_WORLD_LABEL_OVERLAP".into(),
                components: [earlier.id().to_string(), later.id().to_string()],
                entities: [followed_entity(earlier).to_string(), followed_entity(later).to_string()],
                pair_count: 0,
                examples: Vec::new(),
            });
            self.world_label_groups.insert(key, group_index);
            group_index
        };
        let group = &mut self.world_labels[group_index];
        group.pair_count += 1;
        if group.examples.len() < 2 {
            group.examples.push([left_id.to_string(), right_id.to_string()]);
        }
        ControlFlow::Continue(())
    }

    /// Whether one more evidence group fits the shared budget. If not, the
    /// inspection stops with the work-limit finding.
    fn group_fits(&mut self) -> bool {
        let evidence = self.backgrounds.len() + self.overlays.len() + self.world_labels.len();
        if evidence >= crate::ui::ui_contract().max_layout_findings {
            self.stop();
            return false;
        }
        true
    }

    /// Ends the inspection with the work-limit finding. Inspection allows no
    /// exact pairs; apply_overlap_policy adds those later.
    fn stop(&mut self) {
        let finding = work_limit_finding(
            self.comparisons,
            self.findings.len(),
            self.backgrounds.len(),
            self.overlays.len(),
            self.world_labels.len(),
            0,
        );
        self.findings.push(finding);
    }
}

/// The finding for two overlapping nodes, with the smaller move that would
/// part them.
fn overlap_finding((left_id, left_rect): (&str, &UiRect), (right_id, right_rect): (&str, &UiRect), x: f64, y: f64) -> LayoutFinding {
    // Move along whichever axis needs the smaller change, and say
    // which way: y grows upward in this design space. The node further
    // right moves right.
    let resolution = if x <= y {
        let mover = if left_rect.x <= right_rect.x { right_id } else { left_id };
        format!("Increase '{mover}' x by {x:.1} (to the right), or reduce one of the widths.")
    } else {
        let mover = if left_rect.y <= right_rect.y { right_id } else { left_id };
        format!("Increase '{mover}' y by {y:.1} (upward; the design-space y axis points upward), or reduce one of the heights.")
    };
    LayoutFinding {
        code: "UI_NODES_OVERLAP".to_string(),
        detail: format!("'{left_id}' and '{right_id}' overlap by {x:.1} x {y:.1} (design-space units)."),
        nodes: vec![left_id.to_string(), right_id.to_string()],
        resolution,
    }
}

/// Character advance as a fraction of font height, for a typical UI face.
const CHARACTER_ADVANCE: f64 = 0.5;

/// Inspection needs the actual component instances, not merely matching names:
/// component wrappers share stage coordinates but define explicit ownership.
struct InspectionLeaf<'a> {
    node: &'a UiNode,
    components: Vec<&'a UiNode>,
}

fn inspection_leaves<'a>(children: &'a [UiNode], components: &mut Vec<&'a UiNode>, output: &mut Vec<InspectionLeaf<'a>>) {
    for node in children {
        if let UiNode::Component { children, .. } = node {
            components.push(node);
            inspection_leaves(children, components, output);
            components.pop();
        } else {
            // A scroll viewport is a stage leaf. Its local content belongs to
            // the clipped host projection, just as in UiNode::leaf_nodes.
            output.push(InspectionLeaf { node, components: components.clone() });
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
        [rect.x, rect.y, rect.width, rect.height].iter().all(|value| value.is_finite()) && rect.width > 0.0 && rect.height > 0.0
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
            if !contains_rect(owner.rect(), behind.node.rect()) || !front.components.iter().any(|node| std::ptr::eq(*node, *owner)) {
                return None;
            }
            Some(*owner)
        }
        UiBackgroundScope::Screen { screen: false } => return None,
    };
    Some((background, owner))
}

fn work_limit_finding(
    comparisons: usize,
    findings: usize,
    background_groups: usize,
    overlay_groups: usize,
    world_label_groups: usize,
    allowed_overlaps: usize,
) -> LayoutFinding {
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
