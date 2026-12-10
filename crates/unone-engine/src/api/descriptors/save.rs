//! The `api.save` descriptors. Their bindings are in
//! runtime/bindings/save.rs.

use super::{descriptor, parameter};
use crate::api::ApiDescriptor;

pub(super) fn descriptors() -> Vec<ApiDescriptor> {
    vec![
        descriptor(
            "save.set",
            "save",
            "Publish the game's current serializable save payload for the host to persist.",
            "When the game schema must be saved at an explicit checkpoint.",
            "Do not write every frame, and do not use an observation or platform file path as a save API.",
            vec![parameter(
                "value",
                "SaveValue",
                "A game-defined serializable save payload; the engine does not interpret its schema.",
            )],
            "(): no additional data on success.",
            vec!["Replace the save payload currently pending host persistence"],
            "After the call, the host can read the latest payload through the runtime/platform adapter; the payload survives a script reload.",
            vec![
                "A value containing a function, userdata, cyclic table, non-finite number, or non-contiguous array key returns LUAU_RUNTIME_ERROR",
            ],
            "api.save.set({ version = 1, node = \"kind\" })",
            vec!["save.get"],
        ),
        descriptor(
            "save.get",
            "save",
            "Read the save payload injected by the host or most recently saved by the game.",
            "When the game schema must be restored after game startup.",
            "Do not treat the save payload as per-frame gameplay state; after loading, the game decides its version and migration.",
            vec![],
            "SaveValue or nil: returns nil when no payload is present.",
            vec!["Read the current save payload"],
            "Readable immediately within the same runtime; the host can inject a JSON payload before the first tick. The engine does not perform schema migration for the game.",
            vec!["The adapter reports a diagnostic when the host payload is not valid JSON"],
            "local payload = api.save.get()",
            vec!["save.set"],
        ),
    ]
}
