//! The `api.observation` descriptors. Their bindings are in
//! runtime/bindings/observation.rs.

use super::{descriptor, parameter};
use crate::api::ApiDescriptor;

pub(super) fn descriptors() -> Vec<ApiDescriptor> {
    vec![
        descriptor(
            "observation.set",
            "observation",
            "Publish the game's current serializable semantic state for observation by AI, tests, and the host.",
            "When dialogue ViewModels, combat results, random results, or other game state must be readable by headless, Web, or mobile hosts.",
            "Do not treat it as a second copy of gameplay state, and do not publish large unchanged assets or telemetry every frame.",
            vec![
                parameter("key", "string", "A non-empty stable observation name, such as view_model."),
                parameter("value", "ObservationValue", "A serializable string, number, boolean, null, object, or array."),
            ],
            "(): no additional data on success.",
            vec!["Replace the latest game observation for the specified key"],
            "The value updates immediately within the same update; the next observe, run report, and test assertion see the latest value. Only the last publication for each key is retained.",
            vec![
                "An empty key returns LUAU_RUNTIME_ERROR",
                "A value containing a function, userdata, cyclic table, non-finite number, or non-contiguous array key returns LUAU_RUNTIME_ERROR",
            ],
            "api.observation.set(\"view_model\", { screen = \"dialogue\", node = \"intro\" })",
            vec!["log", "input.isDown"],
        ),
        descriptor(
            "observation.wanted",
            "observation",
            "Whether the host reads every observation, or the named one.",
            "Skip building observations nobody reads: the official Web player can declare the only keys its page reads (player.presentation.json observation_keys).",
            "Never for rules: native runs, tests, replays and digested publications always say true, so state must not depend on it.",
            vec![parameter("key", "string?", "Omitted: whether every observation is read. Given: whether that key is read.")],
            "boolean",
            vec![],
            "Available from start/update. Changes only when the host declares or clears its keys; publications then carry only the declared keys.",
            vec![],
            "if not api.observation.wanted() then api.observation.set('screen', screen); return end",
            vec!["observation.set", "application.presenting"],
        ),
        descriptor(
            "observation.array",
            "observation",
            "Preserve a generic JSON array, including an empty array, in published observations.",
            "For empty arrays, typed numeric arrays and engine JSON round trips. Engine-produced spatial results already preserve array identity automatically. Read docs/spatial-batches.md#observation-json-arrays, bundled with the SDK.",
            "Plain {} remains a JSON object. This is a serialization hint, not gameplay state or a collection framework.",
            vec![parameter(
                "values",
                "{T}?",
                "Optional contiguous serializable array table; omitted creates an empty array. Returns the same supplied table and retains its element types.",
            )],
            "{T}; no-argument call returns {ObservationValue}",
            vec!["Mark only this table's JSON array identity; no element copy or metatable changes"],
            "The mark survives clearing and refilling this table. Serialization revalidates shape; nested plain empty tables remain objects unless separately marked. Invalid input fails before marking.",
            vec![
                "Mixed or sparse keys, callbacks, nonfinite values, buffers and cyclic values fail explicitly; marking does not bypass observation validation.",
            ],
            "api.observation.set(\"empty\", api.observation.array()); local numbers: {number} = {1,2}; api.observation.setArray(\"numbers\", api.observation.array(numbers))",
            vec!["observation.set", "observation.setArray", "spatial.take"],
        ),
        descriptor(
            "observation.setArray",
            "observation",
            "Publish a typed generic array as JSON, including an empty array, with runtime serialization validation.",
            "For direct publication of typed number/record arrays without casts or element adapters. Read docs/spatial-batches.md#observation-json-arrays in the SDK.",
            "Does not weaken observation.set's recursive value type. Serializability and contiguous keys are runtime constraints on the generic element type.",
            vec![
                parameter("key", "string", "Nonempty observation key"),
                parameter("values", "{T}?", "Contiguous serializable array; omitted publishes []"),
            ],
            "nil",
            vec!["Validate, mark array identity and replace only the named observation after success"],
            "The supplied table is not copied by the marker; publication stores a JSON snapshot. Invalid input preserves the previous observation. Numeric element typing remains intact.",
            vec![
                "Invalid key, holes/mixed keys, functions, nonfinite values, buffers or cycles fail explicitly without publishing a replacement.",
            ],
            "local points: {number} = {1,2,3}; api.observation.setArray(\"points\", points); api.observation.setArray(\"empty\")",
            vec!["observation.set", "observation.array", "spatial.take"],
        ),
    ]
}
