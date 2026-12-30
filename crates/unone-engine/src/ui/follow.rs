//! Components that follow an entity, moved by the hosts every frame.
use std::sync::Arc;

use super::{UI_DESIGN_HEIGHT, UI_DESIGN_WIDTH, UiFollow, UiNode};

/// `children` with every following component moved to where `point` projects its
/// followed point (stage units, y up), or left out when `point` returns None.
pub(super) fn resolve(children: &[UiNode], point: impl Fn(&UiFollow) -> Option<(f64, f64)>) -> Vec<UiNode> {
    fn walk(nodes: &[UiNode], point: &dyn Fn(&UiFollow) -> Option<(f64, f64)>) -> Vec<UiNode> {
        let mut out = Vec::with_capacity(nodes.len());
        for node in nodes {
            match node {
                UiNode::Component { follow: Some(follow), .. } => {
                    if let Some((x, y)) = point(follow) {
                        let mut moved = node.clone();
                        moved.translate(x - UI_DESIGN_WIDTH / 2.0, y - UI_DESIGN_HEIGHT / 2.0);
                        out.push(moved);
                    }
                }
                UiNode::Component { id, rect, component, children, follow: None } => out.push(UiNode::Component {
                    id: id.clone(),
                    rect: *rect,
                    component: component.clone(),
                    // A subtree with no following component is shared as it is.
                    children: if any_follow(children) { Arc::new(walk(children, point)) } else { Arc::clone(children) },
                    follow: None,
                }),
                other => out.push(other.clone()),
            }
        }
        out
    }
    walk(children, &point)
}

pub(super) fn any_follow(nodes: &[UiNode]) -> bool {
    nodes.iter().any(|node| match node {
        UiNode::Component { follow: Some(_), .. } => true,
        UiNode::Component { children, .. } => any_follow(children),
        _ => false,
    })
}

/// Refuses what a following component cannot hold: hosts move a following
/// subtree after hit testing would have placed it, so nothing interactive,
/// and no second following component.
pub(super) fn check_following_children(nodes: &[UiNode], id: &str) -> Result<(), String> {
    for node in nodes {
        match node {
            UiNode::InputRegion { .. }
            | UiNode::TextInput { .. }
            | UiNode::Button { .. }
            | UiNode::Slider { .. }
            | UiNode::ComboBox { .. }
            | UiNode::ScrollView { .. } => {
                return Err(format!(
                    "UI_FOLLOW_INTERACTIVE: '{id}' follows an entity and cannot hold the interactive node '{}'",
                    node.id()
                ));
            }
            UiNode::Component { follow: Some(_), .. } => {
                return Err(format!(
                    "UI_FOLLOW_NESTED: '{id}' follows an entity and cannot hold another following component '{}'",
                    node.id()
                ));
            }
            UiNode::Component { children, .. } => check_following_children(children, id)?,
            UiNode::Text { .. } | UiNode::Image { .. } | UiNode::ImageBatch { .. } | UiNode::Panel { .. } => {}
        }
    }
    Ok(())
}
