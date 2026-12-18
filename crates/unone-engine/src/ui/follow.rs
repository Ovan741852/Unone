//! Components that follow an entity, moved by the hosts every frame.
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::{UI_DESIGN_HEIGHT, UI_DESIGN_WIDTH, UiNode, UiTree};

/// A component that follows an entity, such as a name plate over a walking person.
/// The component and its descendants are authored as if the followed point (the
/// entity's position plus `x`, `y` world units) were at the stage centre (50, 50);
/// hosts move the whole subtree by the point's projected offset from the centre
/// each frame, so the game republishes nothing while the entity or camera moves.
/// A missing entity hides the subtree. It cannot hold interactive nodes or another
/// follow. Previews and checks inspect it where it is drawn
/// (`WorldSnapshot::presented_ui`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct UiFollow {
    pub entity: String,
    #[serde(default)]
    pub x: f64,
    #[serde(default)]
    pub y: f64,
}

impl UiFollow {
    pub(super) fn validate(&self, id: &str) -> Result<(), String> {
        if self.entity.is_empty() || self.entity.len() > 256 {
            return Err(format!("UI_FOLLOW_ENTITY: '{id}' needs an entity id of 1..256 bytes"));
        }
        if !self.x.is_finite() || !self.y.is_finite() {
            return Err(format!("UI_FOLLOW_OFFSET: '{id}' needs finite x and y"));
        }
        Ok(())
    }
}

impl crate::world::WorldSnapshot {
    /// The published UI as the hosts draw it this frame: every following component
    /// where its entity projects through the 2D camera at the UI's viewport aspect.
    /// Previews, strict checks and verification inspect this tree.
    ///
    /// That aspect is the tree's own: the runtime's viewport when the tree was
    /// validated, which is the host-reported shape, else the project's `display`,
    /// else 16:9. Every `UiTree` is built with a positive finite one.
    pub fn presented_ui(&self) -> Option<UiTree> {
        let tree = self.ui.as_deref()?;
        if !tree.has_follow() {
            return Some(tree.clone());
        }
        let height = (self.camera.view_height / self.camera.zoom).max(0.0001);
        let width = height * tree.viewport_aspect;
        Some(tree.resolve_follow(|follow| {
            self.entities.get(&follow.entity).map(|entity| {
                (
                    UI_DESIGN_WIDTH / 2.0 + (entity.transform.x + follow.x - self.camera.position.x) / width * UI_DESIGN_WIDTH,
                    UI_DESIGN_HEIGHT / 2.0 + (entity.transform.y + follow.y - self.camera.position.y) / height * UI_DESIGN_HEIGHT,
                )
            })
        }))
    }
}

impl UiTree {
    /// The tree with every following component moved to where `point` projects its
    /// followed point (stage units, y up), or left out when `point` returns None.
    pub fn resolve_follow(&self, point: impl Fn(&UiFollow) -> Option<(f64, f64)>) -> Self {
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
        let mut tree = self.clone();
        tree.children = walk(&self.children, &point);
        tree
    }
    /// Whether any component follows an entity.
    pub fn has_follow(&self) -> bool {
        any_follow(&self.children)
    }
}

fn any_follow(nodes: &[UiNode]) -> bool {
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
