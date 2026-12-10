//! The `api.network` descriptors. Their bindings are in
//! runtime/bindings/network.rs.

use super::{descriptor, parameter};
use crate::api::ApiDescriptor;

pub(super) fn descriptors() -> Vec<ApiDescriptor> {
    vec![
        descriptor(
            "network.open",
            "network",
            "Join a room of sessions of this game through the host.",
            "Multiplayer: lockstep orders, lobbies and chat between browser sessions.",
            "Carries ordered text only: the game owns the session, turns, owners, timeouts and any resend. The official Web player uses a WebSocket to a relay (docs/network.md); Native and tests carry nothing, fixtures may supply the rows.",
            vec![parameter(
                "options",
                "{room: string, url: string?}",
                "room: 1..128 bytes; url: the relay, default the player page's ?relay= or its host at port 8433",
            )],
            "nil",
            vec!["The next snapshot carries the command; the state comes back as network rows of input.getPhysicalBatch"],
            "A session is in one room at a time. Rows: open (peer is mine), peer_join, peer_leave, message (peer, data), closed, error.",
            vec!["NETWORK_ROOM_INVALID", "OPTION_UNKNOWN_FIELD for options other than room and url", "UI_PURE_VIEW inside renderItem"],
            "api.network.open({room = 'game-1'})",
            vec!["network.send", "network.close", "input.getPhysicalBatch"],
        ),
        descriptor(
            "network.send",
            "network",
            "Send text to the other sessions of the room, in order.",
            "Lockstep orders, lobby state, chat.",
            "Text up to 65536 bytes; encode binary yourself. Delivery is the transport's: in order and whole while the connection lives.",
            vec![parameter("data", "string", "Up to 65536 bytes")],
            "nil",
            vec!["The next snapshot carries the command"],
            "Sent after the tick, before the next. Nothing is sent before the open row arrives.",
            vec!["NETWORK_TEXT_TOO_LONG", "NETWORK_TOO_MANY", "UI_PURE_VIEW inside renderItem"],
            "api.network.send('order 12')",
            vec!["network.open"],
        ),
        descriptor(
            "network.close",
            "network",
            "Leave the room.",
            "Back to the menu from a lobby or a game.",
            "Others see peer_leave.",
            vec![],
            "nil",
            vec!["The next snapshot carries the command"],
            "A closed row follows.",
            vec!["UI_PURE_VIEW inside renderItem"],
            "api.network.close()",
            vec!["network.open"],
        ),
    ]
}
