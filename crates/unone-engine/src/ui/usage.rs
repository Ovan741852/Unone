//! Inspectable resource usage of a built tree.
use serde::Serialize;

use super::{UiNode, UiTree, ui_contract};

/// Inspectable resource usage, not a claim about GPU draw calls or frame time.
#[derive(Debug, Clone, Serialize)]
pub struct UiUsage {
    pub logical_nodes: usize,
    pub leaf_nodes: usize,
    pub render_regions_upper_bound: usize,
    pub image_batches: usize,
    pub image_quads: usize,
    pub max_nodes: usize,
    pub host_max_nodes: usize,
    pub limit_source: &'static str,
    pub subtrees: Vec<(String, usize)>,
}

impl UiTree {
    pub fn usage(&self) -> UiUsage {
        fn count(node: &UiNode, out: &mut UiUsage) -> usize {
            out.logical_nodes += 1;
            match node {
                UiNode::InputRegion { .. } => { out.leaf_nodes += 1; 1 }
                UiNode::Component { children, .. } | UiNode::ScrollView { children, .. } => {
                    1 + children.iter().map(|n| count(n, out)).sum::<usize>()
                }
                UiNode::ImageBatch { quads, content, resource_quad_count, .. } => {
                    let count=if content.is_some() { *resource_quad_count } else { quads.len() };
                    out.logical_nodes += count;
                    out.leaf_nodes += 1;
                    out.render_regions_upper_bound += count;
                    out.image_batches += 1;
                    out.image_quads += count;
                    1 + count
                }
                _ => {
                    out.leaf_nodes += 1;
                    out.render_regions_upper_bound +=
                        if matches!(node, UiNode::Image { slice: Some(_), .. }) {
                            9
                        } else {
                            1
                        };
                    if let Some(style) = node.style() {
                        out.render_regions_upper_bound += usize::from(style.text_shadow.is_some());
                        out.render_regions_upper_bound += usize::from(style.background.is_some());
                        out.render_regions_upper_bound += usize::from(style.border_color.is_some()
                            && style.border_width.is_some_and(|width| width > 0.0));
                    }
                    1
                }
            }
        }
        let mut out = UiUsage {
            logical_nodes: 0,
            leaf_nodes: 0,
            render_regions_upper_bound: 0,
            image_batches: 0,
            image_quads: 0,
            max_nodes: self
                .budget
                .map_or(ui_contract().default_max_nodes, |b| b.max_nodes),
            host_max_nodes: ui_contract().host_max_nodes,
            limit_source: if self.budget.is_some() {
                "screen.budget"
            } else {
                "contract.default"
            },
            subtrees: Vec::new(),
        };
        for n in &self.children {
            let size = count(n, &mut out);
            out.subtrees.push((n.id().into(), size));
        }
        out
    }
}
