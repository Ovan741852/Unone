//! The `api.instances3d`, `api.particle`, `api.animation` and `api.effect`
//! descriptors. Their bindings are in runtime/bindings/presentation.rs.

use super::{descriptor, parameter};
use crate::api::ApiDescriptor;

pub(super) fn instances3d() -> Vec<ApiDescriptor> {
    vec![
        descriptor(
            "instances3d.set",
            "presentation",
            "Replace a packed batch of 3D mesh instances.",
            "Render large populations sharing a mesh; gameplay remains in Lua.",
            "Not entities or rigid bodies; no per-instance callbacks or skeletal animation.",
            vec![
                parameter("id", "string", "Stable batch ID, 1..128 bytes"),
                parameter("asset", "string", "Mesh asset ID"),
                parameter(
                    "transforms",
                    "buffer",
                    "40-byte little-endian f32 records: position.xyz, normalized quaternion.xyzw, nonnegative scale.xyz",
                ),
            ],
            "nil",
            vec!["Replace presentation batch atomically"],
            "Copies the buffer once. Identical bytes keep the previous revision. Pose bytes stay in host packed storage and are excluded from observation digests. JSON/Web memory transports attach them only for presentation.",
            vec![
                "Invalid buffer or transform fails",
                "Maximum 262144 instances and 256 batches per world",
                "UI_PURE_VIEW inside renderItem",
            ],
            "api.instances3d.set(\"crowd\", \"mesh://soldier\", transforms)",
            vec!["instances3d.remove"],
        ),
        descriptor(
            "instances3d.remove",
            "presentation",
            "Remove a 3D instance batch.",
            "Release a game-owned presentation batch.",
            "Does not despawn entities.",
            vec![parameter("id", "string", "Existing batch ID")],
            "nil",
            vec!["Remove presentation batch"],
            "Immediate; missing IDs fail.",
            vec!["Unknown ID fails", "UI_PURE_VIEW inside renderItem"],
            "api.instances3d.remove(\"crowd\")",
            vec!["instances3d.set"],
        ),
    ]
}

pub(super) fn particle() -> Vec<ApiDescriptor> {
    vec![
        descriptor(
            "particle.play",
            "particle",
            "Play a seeded native declarative JSON particle definition in the official player.",
            "Default for explosions, thrusters, fire, sparks, smoke, trails and auras. Author scene particle_effects; see docs/native-particles.md and docs/particle.schema.json. A definition with \"layer\": \"overlay\" is drawn over the whole UI (bursts above cards, boards and buttons); options.tint colours one play of it. Preview exact frames and presets in /web/particle-lab/ (Particle Lab).",
            "Use effect.spawn only for external Effekseer assets; do not replace the renderer to implement ordinary particle effects.",
            vec![
                parameter("effect", "string", "Scene particle_effects key."),
                parameter(
                    "position",
                    "Vec3",
                    "World-space emission origin. Of an overlay effect: 1 unit is 1 % of the stage's height on both axes, from its bottom left corner; z is ignored.",
                ),
                parameter("seed", "number?", "Seed; defaults to zero."),
                parameter(
                    "options",
                    "ParticlePlayOptions?",
                    "{scale = n, rotation = r, tint = {r = , g = , b = }}: uniform size of this play (0.001..1000, default 1), so one definition serves any radius; its turn in radians about +Z (default 0): birth offsets, launch velocities and particle rotation turn together while gravity stays in world space, so one cone sprays any way; and a colour (0..1 each, default white) that multiplies every particle's, so one definition serves every element.",
                ),
            ],
            "string: stoppable instance handle.",
            vec!["Create a runtime particle instance"],
            "Births and motion use fixed 60 Hz frame age; active instances retain their definition after an authoring replacement. A definition with \"loop\": true keeps emitting until particle.finish or particle.stop.",
            vec![
                "Unknown effect",
                "Disabled particle system",
                "PARTICLE_CAPACITY, a Luau error naming the full limit (pcall it, or read particle.stats first)",
                "PARTICLE_SCALE_INVALID",
                "PARTICLE_ROTATION_INVALID",
                "PARTICLE_TINT_INVALID",
            ],
            "local handle = api.particle.play(\"spark\", {x=0,y=0,z=0}, 42, {scale = 1.5})",
            vec!["particle.move", "particle.finish", "particle.play_batch", "particle.stats", "particle.stop", "effect.spawn"],
        ),
        descriptor(
            "particle.move",
            "particle",
            "Move an emitter origin while preserving already-emitted particles in world space.",
            "For flame trails, following a moving troop, or drifting aura emitters.",
            "Does not move existing particles; use particle.stop to cancel immediately.",
            vec![
                parameter("handle", "string", "Handle from particle.play."),
                parameter("position", "Vec3", "New world-space emission origin."),
            ],
            "boolean: false when the handle is unknown or belongs to a static batch.",
            vec!["Record one deterministic emission-origin sample"],
            "Samples are keyed to the current fixed simulation frame. Multiple moves in one frame replace that frame's sample.",
            vec!["Invalid or non-finite position", "Disabled particle system"],
            "api.particle.move(handle, troopPosition)",
            vec!["particle.play", "particle.finish"],
        ),
        descriptor(
            "particle.finish",
            "particle",
            "Stop future births and let existing particles finish their authored lifetime.",
            "For the end of a cast/channel or a trail that should taper out.",
            "Use particle.stop for immediate cancellation.",
            vec![parameter("handle", "string", "Handle from particle.play.")],
            "boolean: whether the handle existed.",
            vec!["Truncate the emitter schedule"],
            "Emission ends on the current frame. Existing particles continue analytically until their individual lifetimes expire.",
            vec!["Disabled particle system"],
            "api.particle.finish(handle)",
            vec!["particle.play", "particle.stop"],
        ),
        descriptor(
            "particle.play_batch",
            "particle",
            "Emit one effect at packed positions using one handle.",
            "For projectile trails and many small bursts.",
            "Gameplay selects positions and visual budgets.",
            vec![
                parameter("effect", "string", "Scene particle_effects key."),
                parameter("positions", "buffer", "Packed f32le xyz positions, 12 bytes each, at least one; copied."),
                parameter("seed", "number?", "Each position uses seed plus its zero-based index, wrapping u64."),
                parameter(
                    "options",
                    "ParticlePlayOptions?",
                    "{scale = n, rotation = r, tint = {r = , g = , b = }}: size, turn and colour of every origin's play, as for particle.play.",
                ),
            ],
            "string: handle stopping every origin in the batch.",
            vec!["Create a bounded particle batch"],
            "Same fixed-frame lifetime as particle.play. One handle, and every position reserves the effect's particles within the project's limits (particle.stats). Invalid calls leave the world unchanged.",
            vec![
                "Unknown effect",
                "Invalid positions",
                "PARTICLE_CAPACITY, a Luau error naming the full limit (pcall it, or read particle.stats first)",
            ],
            "local h = api.particle.play_batch(\"trail\", positions, 42)",
            vec!["particle.stats", "particle.stop"],
        ),
        descriptor(
            "particle.stats",
            "particle",
            "Read the particle limits and how much of them is in use.",
            "For AI diagnostics and game-owned effect budgeting.",
            "Does not reserve capacity or change simulation.",
            vec![],
            "table: active_handles, max_handles, reserved_particles, max_particles, live_particles.",
            vec![],
            "max_handles and max_particles are the project's: declare {\"particles\": {\"max_handles\": 128, \"max_particles\": 4096}} in project.unone.json; undeclared they are 64 and 4096. Counts include active batches; live_particles are the ones drawn this frame.",
            vec!["Disabled particle system"],
            "local usage = api.particle.stats()",
            vec!["particle.play_batch"],
        ),
        descriptor(
            "particle.stop",
            "particle",
            "Stop a native particle instance.",
            "To cancel a running effect.",
            "Not for Effekseer handles.",
            vec![parameter("handle", "string", "Handle from particle.play.")],
            "boolean: whether the instance existed.",
            vec!["Remove the runtime instance"],
            "Immediate; a second stop returns false.",
            vec!["Disabled particle system"],
            "api.particle.stop(handle)",
            vec!["particle.play"],
        ),
    ]
}

pub(super) fn animation() -> Vec<ApiDescriptor> {
    vec![
        descriptor(
            "animation.play",
            "presentation",
            "Select the skeletal animation clip to play for an Entity.",
            "When a character or object needs skeletal animation; the engine stores only semantic state and the host's Spine runtime performs playback.",
            "Do not use it for game-rule timing; the engine does not evaluate bones, meshes, or blending, and does not report whether playback has finished. For sprite sheet frame animation use entity.playSpriteAnimation.",
            vec![
                parameter("id", "string", "The target Entity id."),
                parameter("name", "string", "The animation clip name defined by the Spine asset."),
                parameter(
                    "options",
                    "table?",
                    "Optional asset, loop, and speed; if asset is omitted, use the animation asset declared by the scene.",
                ),
            ],
            "(): no additional data on success.",
            vec!["Modify Rust-owned Entity animation state"],
            "Repeating the same asset/name/loop/speed does not restart playback; started_frame changes only when the clip changes.",
            vec![
                "The Entity does not exist",
                "The animation name is empty",
                "speed is not a finite number greater than 0",
                "No scene-declared asset exists and the call did not provide an asset",
                "system 'spine' is not enabled",
            ],
            "api.animation.play(\"reel-1\", \"spin\", {loop = true, speed = 1.5})",
            vec!["animation.stop", "effect.spawn"],
        ),
        descriptor(
            "animation.stop",
            "presentation",
            "Clear an Entity's skeletal animation state.",
            "When the host should stop playback and remove the Entity's animation.",
            "It does not delete the Entity or restore the default animation declared by the scene.",
            vec![parameter("id", "string", "The target Entity id.")],
            "(): no additional data on success.",
            vec!["Modify Rust-owned Entity animation state"],
            "The Entity's animation field is absent from the next observation.",
            vec!["The Entity does not exist", "system 'spine' is not enabled"],
            "api.animation.stop(\"reel-1\")",
            vec!["animation.play"],
        ),
    ]
}

pub(super) fn effect() -> Vec<ApiDescriptor> {
    vec![
        descriptor(
            "effect.spawn",
            "presentation",
            "Create an external Effekseer effect instance in world coordinates and return its handle.",
            "For existing Effekseer assets; the engine stores the semantic event while the official player's Effekseer runtime simulates and renders it. For native declarative JSON explosions, fire, sparks and trails, prefer particle.play; see docs/native-particles.md and Particle Lab at /web/particle-lab/.",
            "Do not use it to carry game-rule results. This Effekseer API does not simulate its external particles or determine completion; the separate native particle APIs do simulate deterministic particles.",
            vec![
                parameter("asset", "string", "The effect asset id."),
                parameter("options", "table?", "Optional x, y, scale, and rotation; defaults are the origin, scale 1, and rotation 0."),
            ],
            "string: the handle for this effect instance, usable with effect.stop.",
            vec!["Modify Rust-owned effect list"],
            "The handle is assigned by creation order within a run, so identical inputs produce the same handle.",
            vec![
                "asset is empty",
                "scale is not a finite number greater than 0",
                "position or rotation is not finite",
                "More than 256 effects are live at once",
                "system 'effekseer' is not enabled",
            ],
            "local handle = api.effect.spawn(\"effekseer://win\", {x = 0.0, y = 1.0})",
            vec!["effect.stop", "particle.play", "particle.play_batch", "animation.play"],
        ),
        descriptor(
            "effect.stop",
            "presentation",
            "Remove an external Effekseer effect instance.",
            "When a looping Effekseer effect must end early or presentation must be cleared during a scene change.",
            "Effekseer instances are not removed automatically; the game decides when to stop them. For native particles use particle.finish or particle.stop, which have authored lifetime semantics.",
            vec![parameter("handle", "string", "The handle returned by effect.spawn.")],
            "boolean: whether an instance was actually removed.",
            vec!["Modify Rust-owned effect list"],
            "The effects in the next observation no longer include this handle.",
            vec!["system 'effekseer' is not enabled"],
            "api.effect.stop(handle)",
            vec!["effect.spawn", "particle.finish", "particle.stop"],
        ),
    ]
}
