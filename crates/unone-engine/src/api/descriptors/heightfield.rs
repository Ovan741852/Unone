//! The `api.heightfield` descriptors. Their bindings are in
//! runtime/bindings/heightfield.rs.

use super::{descriptor, parameter};
use crate::api::ApiDescriptor;

/// The descriptor table for `api.heightfield`; order is catalogue order.
pub(super) fn descriptors() -> Vec<ApiDescriptor> {
    vec![
        descriptor(
            "heightfield.set",
            "presentation",
            "Create or atomically replace a regular updateable heightfield mesh.",
            "Present game-owned height samples as terrain or another regular surface.",
            "The game owns editing/spell rules and sample values. No collision, navigation, wrapping or water is created. Requires a host implementing heightfields; initially native presentation.",
            vec![
                parameter("id", "string", "1..128 UTF-8 bytes"),
                parameter(
                    "definition",
                    "HeightfieldDefinition",
                    "Exactly {width,depth,heights,cell_size,origin:Vec3,texture}; row-major X-fast local heights, dimensions 2..512",
                ),
            ],
            "nil",
            vec!["Replace validated presentation geometry"],
            "Identical content preserves revision. Effective edits allocate a deterministic world-monotonic revision. Full samples and revision participate in canonical observations. Empty worlds retain their previous JSON shape.",
            vec![
                "HEIGHTFIELD_INVALID",
                "HEIGHTFIELD_LIMIT: 16 fields / 1048576 samples per world; 262144 samples per field",
                "Unsupported render hosts must reject heightfields explicitly",
                "UI_PURE_VIEW inside renderItem",
            ],
            "api.heightfield.set('ground',{width=2,depth=2,heights={0,0,1,1},cell_size=1,origin={x=0,y=0,z=0},texture='texture://ground'})",
            vec!["heightfield.update", "heightfield.remove"],
        ),
        descriptor(
            "heightfield.update",
            "presentation",
            "Atomically replace a rectangular region of existing height samples.",
            "Publish samples after the game computes a terrain brush or simulation edit.",
            "Coordinates are zero-based sample indices. The engine does not choose edit strength, radius, topology or gameplay effects.",
            vec![
                parameter("id", "string", "Existing field ID"),
                parameter(
                    "patch",
                    "HeightfieldPatch",
                    "Exactly {x,z,width,depth,heights}; nonempty in-bounds rectangle with width*depth row-major samples",
                ),
            ],
            "nil",
            vec!["Replace sample rectangle"],
            "All fields and samples validate before mutation. No-op patches preserve revision; hosts cache geometry by ID/revision. Dimensions/origin/cell_size/texture change only through set.",
            vec!["HEIGHTFIELD_MISSING", "HEIGHTFIELD_PATCH_INVALID", "HEIGHTFIELD_INVALID", "UI_PURE_VIEW inside renderItem"],
            "api.heightfield.update('ground',{x=0,z=0,width=1,depth=1,heights={2}})",
            vec!["heightfield.set", "heightfield.remove"],
        ),
        descriptor(
            "heightfield.remove",
            "presentation",
            "Remove an existing heightfield presentation surface.",
            "Release a game-owned terrain surface at a lifecycle boundary.",
            "Does not remove entities, colliders or game-owned sample arrays.",
            vec![parameter("id", "string", "Existing field ID")],
            "nil",
            vec!["Remove presentation surface"],
            "Missing IDs fail. Recreating a removed ID receives a fresh revision. Applying a new scene clears runtime-created heightfields.",
            vec!["HEIGHTFIELD_MISSING", "UI_PURE_VIEW inside renderItem"],
            "api.heightfield.remove('ground')",
            vec!["heightfield.set"],
        ),
    ]
}
