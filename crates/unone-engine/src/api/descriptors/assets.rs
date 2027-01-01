//! The `api.assets` descriptors. Their bindings are in
//! runtime/bindings/assets.rs.

use super::{descriptor, parameter};
use crate::api::ApiDescriptor;

pub(super) fn descriptors() -> Vec<ApiDescriptor> {
    vec![
        descriptor(
            "assets.load",
            "assets",
            "Load a data asset (game data, level, table, binary blob; 讀取資料資產) as a frozen value decoded by the loader its manifest entry names.",
            "When game data lives in files: level layouts, balance tables, dialogue, original game binaries. Declare them with kind \"data\" instead of inlining tables in Luau.",
            "The asset must be declared in the asset manifest with kind \"data\"; encoding.decoder selects the loader (\"bytes\" when absent). Textures, meshes and audio are not data assets.",
            vec![parameter("id", "string", "The data asset id from the asset manifest")],
            "any: a frozen buffer (bytes), a string (text), deep-frozen tables (json), or whatever a registered loader returns, deep-frozen.",
            vec!["Decode once per runtime and cache the value"],
            "The first call decodes; later calls return the same value, so it is free to call every update. JSON numbers become doubles and null becomes nil. A shipped player releases the source bytes after decoding.",
            vec![
                "ASSET_ID_NOT_DECLARED when the id is not a data asset",
                "ASSET_LOADER_UNKNOWN when the manifest names a loader nobody registered",
                "ASSET_JSON_INVALID or ASSET_TEXT_INVALID for malformed content",
                "ASSET_LOAD_FAILED when a registered loader errors",
                "ASSET_LOADER_RESULT_NIL when a registered loader returns nil",
                "UI_PURE_VIEW inside renderItem for a first load or an on-demand asset; a value already decoded may be read there",
            ],
            "local level = api.assets.load(\"data://levels/1\")",
            vec!["assets.request", "assets.status", "assets.release", "assets.registerLoader", "bytes.freeze"],
        ),
        descriptor(
            "assets.fetchBundle",
            "assets",
            "Download a scene bundle in the background without decoding or holding it.",
            "Prefer scenes.fetch({bundles={...}}) after warming the next scenes. See docs/scenes.md.",
            "Use groups.load or assets.request when the game needs a receipt.",
            vec![parameter("name", "string", "Declared bundle name")],
            "()",
            vec!["Hint to the Web player when packs are enabled"],
            "No status, receipt or change to World. Local players ignore the hint.",
            vec!["IMAGE_GROUP_UNKNOWN", "UI_PURE_VIEW"],
            "api.assets.fetchBundle(\"cars\")",
            vec!["assets.request", "assets.groups.load"],
        ),
        descriptor(
            "assets.request",
            "assets",
            "Request an on-demand binary data asset.",
            "Start streaming declared data when entering a scene.",
            "Only kind data with encoding.on_demand=true and decoder bytes supports explicit requests.",
            vec![parameter("id", "string", "Declared on-demand asset id")],
            "()",
            vec!["Queue a read for the host"],
            "Loading and ready requests are idempotent. Request again after failure to retry with a fresh token.",
            vec!["ASSET_NOT_DEFERRED", "UI_PURE_VIEW"],
            "api.assets.request(\"data://intro\")",
            vec!["assets.status", "assets.load", "assets.release"],
        ),
        descriptor(
            "assets.status",
            "assets",
            "Read the state of an on-demand data asset.",
            "Poll before loading game data.",
            "Use only for declared on-demand data assets.",
            vec![parameter("id", "string", "Declared on-demand asset id")],
            "{state: idle | loading | ready | failed, error: string?}",
            vec![],
            "Only recorded input receipts publish a completion.",
            vec!["ASSET_NOT_DEFERRED"],
            "if api.assets.status(id).state == \"ready\" then play(api.assets.load(id)) end",
            vec!["assets.request", "assets.load", "assets.release"],
        ),
        descriptor(
            "assets.release",
            "assets",
            "Release the engine's reference to an on-demand data asset.",
            "Drop a scene's data, or cancel an in-flight request.",
            "Only on-demand data supports release.",
            vec![parameter("id", "string", "Declared on-demand asset id")],
            "()",
            vec!["Drop staged bytes and cached decoded value; return the asset to idle"],
            "Existing buffer references keep their immutable bytes. A future request creates a fresh generation.",
            vec!["ASSET_NOT_DEFERRED", "UI_PURE_VIEW"],
            "api.assets.release(\"data://intro\")",
            vec!["assets.request", "assets.status"],
        ),
        descriptor(
            "assets.registerLoader",
            "assets",
            "Add a data asset loader at runtime (custom format, 自訂格式), named by encoding.decoder in the asset manifest.",
            "When data uses a format the built-in bytes, text and json loaders do not decode: CSV, a packed level format, an original game's file layout.",
            "Register before the first api.assets.load of an asset that names it. The loader runs synchronously in the game VM, so keep it deterministic. Built-in names are reserved.",
            vec![
                parameter("name", "string", "Loader name, 1-64 characters of a-z, 0-9, '.', '_' or '-'"),
                parameter(
                    "loader",
                    "AssetLoader",
                    "function(data: buffer, id: string) -> any; data is a frozen buffer of the asset's bytes",
                ),
            ],
            "(): no additional data on success.",
            vec!["Change how data assets naming this loader decode"],
            "The result is cached per asset and deep-frozen (tables and buffers). Replacing a loader drops values it decoded, so the next load decodes again; a shipped player can only do that before the first decode, since it releases the bytes.",
            vec![
                "ASSET_LOADER_RESERVED for bytes, text or json",
                "ASSET_LOADER_INVALID for a malformed name",
                "UI_PURE_VIEW inside renderItem",
            ],
            "api.assets.registerLoader(\"csv\", function(data, id) return parseCsv(buffer.tostring(data)) end)",
            vec!["assets.load"],
        ),
        descriptor(
            "assets.imageGroups.retry",
            "assets",
            "Retry a failed held image selector while preserving every owner's demand.",
            "Respond to an explicit retry after status reports an error.",
            "The selector must be a named group or an individual texture ID listed in streamable.",
            vec![parameter("name", "string", "Failed group name or streamable texture ID")],
            "()",
            vec!["Starts another host attempt for a held group with an error receipt"],
            "Idle, released, ready or loading groups have no work to retry. Poll status for the new receipt.",
            vec!["IMAGE_GROUP_UNKNOWN", "UI_PURE_VIEW"],
            "api.assets.imageGroups.retry(\"town\")",
            vec!["assets.imageGroups.status", "assets.imageGroups.setOwner"],
        ),
        descriptor(
            "assets.imageGroups.setOwner",
            "assets",
            "Atomically replace a screen or feature's working set of named groups of pictures and sounds, and individual streamable textures (asset groups, shared image leases, 素材分組載入, 音效與圖片預載與釋放).",
            "Declare the images an approaching or visible scene needs when another scene, overlay or dialogue can use the same group.",
            "player.image-assets.json declares groups and streamable texture IDs. Up to 128 stable owners can hold 4096 distinct selectors across owners and direct holds.",
            vec![
                parameter("owner", "string", "Stable screen or subsystem name (1..128 UTF-8 bytes)"),
                parameter(
                    "desired",
                    "{[string]: \"preload\" | \"load\"}",
                    "Complete set for this owner; omit a previous selector to release it",
                ),
            ],
            "(): the host sees the effective set after this tick.",
            vec!["A load outranks a preload; other owners and the direct preload/load API keep their holds"],
            "Validates the entire set first. An unchanged effective set issues no new host plan. The host reports actual readiness through status.",
            vec![
                "IMAGE_GROUP_UNKNOWN for an undeclared selector",
                "IMAGE_GROUP_OWNER_INVALID for an invalid name or mode",
                "IMAGE_GROUP_OWNER_LIMIT for too many live owners",
                "IMAGE_PRELOAD_ACTIVE_LIMIT above 4096 held selectors",
                "UI_PURE_VIEW inside renderItem",
            ],
            "api.assets.imageGroups.setOwner(\"dialogue\", {[\"dialogue-base\"]=\"load\", [\"next-speaker\"]=\"preload\"})",
            vec!["assets.imageGroups.releaseOwner", "assets.imageGroups.owners", "assets.imageGroups.status"],
        ),
        descriptor(
            "assets.imageGroups.releaseOwner",
            "assets",
            "Release all image group holds belonging to one screen or subsystem.",
            "Call when a scene, UI overlay, character or session is no longer using its declared groups.",
            "Direct requests and other owners continue to hold their requested groups.",
            vec![parameter("owner", "string", "The stable owner name passed to setOwner")],
            "(): releasing an absent owner is an idempotent no-op.",
            vec!["The host drops a group only after its final demand is gone; rendered image leases have their own lifetime"],
            "Equivalent to setOwner(owner, {}). Can be called from the same tick as another owner's acquisition.",
            vec!["IMAGE_GROUP_OWNER_INVALID for an invalid owner name", "UI_PURE_VIEW inside renderItem"],
            "api.assets.imageGroups.releaseOwner(\"dialogue\")",
            vec!["assets.imageGroups.setOwner", "assets.imageGroups.owners"],
        ),
        descriptor(
            "assets.imageGroups.owners",
            "assets",
            "Inspect which named scenes or subsystems still hold a named image group or streamable texture ID and at what priority.",
            "Diagnose a shared group that stays resident after a transition, or verify the outgoing owner has released its leases.",
            "Returns named owner demand. Check status and host diagnostics separately for actual decoded readiness and direct/manual consumers.",
            vec![parameter("group", "string", "A named group or individual texture ID declared in streamable")],
            "{[string]: \"preload\" | \"load\"}: detached owner-to-demand table, empty if no named owner holds this group.",
            vec![],
            "Read-only query with no host request and no World snapshot change.",
            vec!["IMAGE_GROUP_UNKNOWN for an undeclared selector"],
            "local owners = api.assets.imageGroups.owners(\"dialogue-base\")",
            vec!["assets.imageGroups.setOwner", "assets.imageGroups.releaseOwner", "assets.imageGroups.status"],
        ),
        descriptor(
            "assets.imageGroups.preload",
            "assets",
            "Ask the player to preload and decode a named group or individual streamable texture ID in the background and hold it (warm the next screen, 預載圖片群組).",
            "When the player approaches a place whose large art (town ground, buildings) should be ready before it is shown, so entering does not pop in.",
            "Declare selectors in player.image-assets.json using groups or streamable. Do not preload the whole catalog: the plan's budget (default 64 MiB / 128 images) bounds what is got ready ahead, and a preloaded group gives way when a loaded one needs its room (status error, IMAGE_ASSET_GROUP_BUDGET). A group may list sounds too. Not a way to load data.",
            vec![parameter("name", "string", "A named group or texture ID listed in streamable in player.image-assets.json")],
            "(): the request is recorded; it never waits for decoding.",
            vec!["Asks the host to hold the group's pictures and sounds until unload; nothing in World changes"],
            "Idempotent: calling it every update is free. The host sees the request after this tick and reports progress through status from a later tick. Where no host holds groups (CLI, headless runs, previews, a game without an image plan) it is validated and does nothing; status reads unsupported.",
            vec![
                "IMAGE_GROUP_UNKNOWN for a selector absent from the plan",
                "IMAGE_GROUP_NAME_INVALID for an invalid selector length (group 1..128, texture ID 1..2048 UTF-8 bytes)",
                "UI_PURE_VIEW inside renderItem",
            ],
            "if nearTown then api.assets.imageGroups.preload(\"town-\" .. town.id) end",
            vec!["assets.imageGroups.load", "assets.imageGroups.unload", "assets.imageGroups.status"],
        ),
        descriptor(
            "assets.imageGroups.load",
            "assets",
            "Ask the player to hold a named group or individual streamable texture as the current working set (載入圖片群組).",
            "When the screen that draws the group is entered. A group already preloaded is promoted without decoding again.",
            "Loading is asynchronous and never pauses the simulation; read status to show a loading cue. A loaded group is never refused for the budget. Unload groups the game no longer needs: they keep their memory, and nothing can be got ready ahead.",
            vec![parameter("name", "string", "A named group or texture ID listed in streamable in player.image-assets.json")],
            "(): the request is recorded; it never waits for decoding.",
            vec!["Asks the host to hold the group's pictures and sounds until unload; nothing in World changes"],
            "Idempotent; the host applies it after this tick. Direct calls replace the previous direct demand. Shared owners keep the strongest demand. Where no host holds groups it is validated and does nothing.",
            vec![
                "IMAGE_GROUP_UNKNOWN for a selector absent from the plan",
                "IMAGE_GROUP_NAME_INVALID for an invalid selector length (group 1..128, texture ID 1..2048 UTF-8 bytes)",
                "UI_PURE_VIEW inside renderItem",
            ],
            "api.assets.imageGroups.load(\"town-\" .. town.id)",
            vec!["assets.imageGroups.preload", "assets.imageGroups.unload", "assets.imageGroups.status"],
        ),
        descriptor(
            "assets.imageGroups.unload",
            "assets",
            "Release a named group or a held streamable texture so the player can free what it decoded (卸載圖片群組).",
            "When the player is far from the place, or a screen will not come back soon.",
            "Unload never breaks what is on screen: an image still used by another held group, the scene or a drawn sprite or UI stays. Unloading a group that was never requested does nothing.",
            vec![parameter("name", "string", "A named group or texture ID listed in streamable in player.image-assets.json")],
            "(): the request is recorded.",
            vec!["Asks the host to cancel the group's pending work and drop its hold; nothing in World changes"],
            "Idempotent; the host applies it after this tick. A load in the same tick replaces it, so the host never sees the pair. Where no host holds groups it is validated and does nothing.",
            vec![
                "IMAGE_GROUP_UNKNOWN for a selector absent from the plan",
                "IMAGE_GROUP_NAME_INVALID for an invalid selector length (group 1..128, texture ID 1..2048 UTF-8 bytes)",
                "UI_PURE_VIEW inside renderItem",
            ],
            "if farFromTown then api.assets.imageGroups.unload(\"town-\" .. town.id) end",
            vec!["assets.imageGroups.preload", "assets.imageGroups.load", "assets.imageGroups.status"],
        ),
        descriptor(
            "assets.imageGroups.status",
            "assets",
            "Read the state the host last reported for a named group or individual streamable texture (idle, loading, ready, error, unloaded) and the game's latest request.",
            "To show a loading cue, or to wait for a group before revealing a screen when the art must not pop in.",
            "Do not make game rules depend on it: it describes presentation, and it reads unsupported wherever no host holds groups, so treat unsupported like ready.",
            vec![parameter("name", "string", "A named group or texture ID listed in streamable in player.image-assets.json")],
            "ImageGroupStatus: {name, state, requested?, total, ready, bytes, error?}. state is unsupported unless a Web or native player with a published image plan runs the game.",
            vec!["Read-only"],
            "Reports arrive as recorded presentation input at the start of a tick, so state lags a new request by at least one tick and a replay reproduces it. A sound counts in total and ready like a picture. bytes is what the group holds in memory: width * height * 4 for a picture, and for a sound its decoded samples (its file in a native player). Members shared with another held group count in both.",
            vec![
                "IMAGE_GROUP_UNKNOWN for a selector absent from the plan",
                "IMAGE_GROUP_NAME_INVALID for an invalid selector length (group 1..128, texture ID 1..2048 UTF-8 bytes)",
            ],
            "local s = api.assets.imageGroups.status(\"town-3\"); local shown = s.state == \"ready\" or s.state == \"unsupported\"",
            vec!["assets.imageGroups.preload", "assets.imageGroups.load", "assets.imageGroups.unload"],
        ),
    ]
}

/// `assets.groups` and `assets.imagePreloads` are the `assets.imageGroups` table
/// under other names: every imageGroups entry in `catalogue` again, renamed. All
/// Luau names expose the same table, so their descriptions and examples stay
/// in sync.
pub(super) fn image_preload_aliases(catalogue: &[ApiDescriptor]) -> Vec<ApiDescriptor> {
    let entries = || catalogue.iter().filter(|entry| entry.name.starts_with("assets.imageGroups.")).cloned();
    ["groups.", "imagePreloads."]
        .into_iter()
        .flat_map(|alias| entries().map(move |entry| (alias, entry)))
        .map(|(alias, mut entry)| {
            entry.name = entry.name.replace("imageGroups.", alias);
            entry.purpose.push_str(" The same function as under assets.imageGroups.");
            entry.example = entry.example.replace("imageGroups.", alias);
            for name in &mut entry.related_apis {
                *name = name.replace("imageGroups.", alias);
            }
            entry
        })
        .collect()
}
