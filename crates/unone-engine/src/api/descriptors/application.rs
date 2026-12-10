//! The `api.application` descriptors. Their bindings are in
//! runtime/bindings/application.rs.

use super::{descriptor, parameter};
use crate::api::ApiDescriptor;

pub(super) fn escape_and_presenting() -> Vec<ApiDescriptor> {
    vec![
        descriptor(
            "application.setEscapeBehavior",
            "application",
            "Choose whether native Escape quits or publishes a neutral input action.",
            "Let the game handle pause menus and confirmation in Luau.",
            "Does not implement pause, menus, saving or confirmation. Other host close controls keep their host policy.",
            vec![parameter("behavior", "EscapeBehavior", "Exactly 'action' or 'quit'; default 'quit'")],
            "nil",
            vec!["Change application escape_behavior in the canonical snapshot"],
            "Available from start/update; persists across scene transitions. Action mode routes Escape through the normal key transition queue, including release and focus reset.",
            vec!["APPLICATION_ESCAPE_BEHAVIOR_INVALID", "UI_PURE_VIEW inside renderItem"],
            "api.application.setEscapeBehavior('action')",
            vec!["application.requestQuit", "input.wasPressed"],
        ),
        descriptor(
            "application.presenting",
            "application",
            "Whether this tick's output can reach the screen.",
            "Skip building what is only shown (scene, UI, observations for a viewer) on a tick the host runs to catch up.",
            "Never for rules: a replay and a native run always say true, so state must not depend on it. It is a hint, not a promise of a frame.",
            vec![],
            "boolean",
            vec![],
            "Available from start/update. False only between a Web host's catch-up ticks of one frame; the last tick of each frame says true.",
            vec![],
            "if not api.application.presenting() then return end",
            vec!["application.requestQuit"],
        ),
    ]
}

pub(super) fn request_quit() -> Vec<ApiDescriptor> {
    vec![descriptor(
        "application.requestQuit",
        "application",
        "Latch a host-neutral application quit request after game-owned confirmation.",
        "Confirm an explicit exit action in game Luau, then let the native host finish presentation and reporting.",
        "Does not ask for confirmation, save game data or claim a headless GPU frame. Browser hosts retain their own close policy.",
        vec![],
        "nil",
        vec!["Set canonical application.quit_requested to true; cannot be reset"],
        "Idempotent latch. Native stops further ticks, retries unsuccessful surface presentation, and exits only after the requested snapshot is successfully presented and captured. Headless only records the state.",
        vec!["UI_PURE_VIEW inside renderItem"],
        "api.application.requestQuit()",
        vec!["application.setEscapeBehavior"],
    )]
}
