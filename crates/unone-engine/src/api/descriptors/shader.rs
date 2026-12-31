//! The `api.shader` descriptors. Their bindings are in
//! runtime/bindings/shader.rs.

use super::{descriptor, parameter};
use crate::api::ApiDescriptor;

pub(super) fn descriptors() -> Vec<ApiDescriptor> {
    vec![
        descriptor(
            "shader.setMaterial",
            "shader",
            "Assign a declared custom fragment material to a 2D sprite through the official renderer.",
            "For shader effects, shields, hit flashes, glow, distortion, and custom sprite shading without accessing WebGL. Declare scene.shader_materials first; see docs/shader-materials.md and game schema shader.",
            "WebGL and native players; int samplers are Web only, and WebGPU reports SHADER_BACKEND_UNSUPPORTED. Use particle APIs for trails, sparks and explosions. Custom shader source is trusted author content, not a security sandbox.",
            vec![
                parameter("entityId", "string", "Entity with a 2D sprite."),
                parameter("materialId", "string", "Key in scene.shader_materials."),
            ],
            "nil",
            vec!["Update the entity material selection"],
            "Selection is deterministic snapshot state; the engine renderer owns GPU compilation and resource lifetime.",
            vec!["SHADER_MATERIAL_UNKNOWN", "SHADER_TARGET_UNSUPPORTED", "SHADER_COMPILE_FAILED (host)", "UI_PURE_VIEW inside renderItem"],
            "api.shader.setMaterial(\"ship\", \"shield\")",
            vec!["shader.setUniform", "shader.clearMaterial", "particle.play"],
        ),
        descriptor(
            "shader.setUniform",
            "shader",
            "Update a declared float or vector uniform on a shared shader material.",
            "For game-controlled shader parameters; see docs/shader-materials.md. The material definition declares uniform names, types and initial values.",
            "Does not create resources, change shader source, expose a GPU context or alter gameplay collision. A shared material uniform affects all assigned sprites.",
            vec![
                parameter("materialId", "string", "Declared shader material ID."),
                parameter("name", "string", "Declared uniform name; unone_ and gl_ prefixes are reserved."),
                parameter(
                    "value",
                    "number | {number}",
                    "Finite f32-compatible scalar or array of 2, 3 or 4 numbers, retaining its declared width.",
                ),
            ],
            "nil",
            vec!["Update shader material uniform state"],
            "Updates are fixed-tick snapshot state. Built-in unone_time and unone_frame derive from simulation time, not wall time.",
            vec![
                "SHADER_MATERIAL_UNKNOWN",
                "SHADER_UNIFORM_UNKNOWN",
                "SHADER_UNIFORM_INVALID",
                "SHADER_UNIFORM_TYPE",
                "UI_PURE_VIEW inside renderItem",
            ],
            "api.shader.setUniform(\"shield\", \"strength\", 0.75)",
            vec!["shader.setMaterial", "shader.clearMaterial"],
        ),
        descriptor(
            "shader.clearMaterial",
            "shader",
            "Restore a sprite's standard engine material.",
            "When a temporary custom sprite shader should end.",
            "Does not remove the material definition or change its shared uniforms.",
            vec![parameter("entityId", "string", "Entity ID.")],
            "nil",
            vec!["Clear the entity material selection"],
            "The official renderer releases unused custom material resources on its next draw.",
            vec!["ENTITY_UNKNOWN", "UI_PURE_VIEW inside renderItem"],
            "api.shader.clearMaterial(\"ship\")",
            vec!["shader.setMaterial"],
        ),
    ]
}

pub(super) fn set_texture() -> Vec<ApiDescriptor> {
    vec![descriptor(
        "shader.setTexture",
        "shader",
        "Bind what a declared mesh material sampler reads.",
        "Point a sampler at a runtime data texture ({data=id}), a texture2d asset ({asset=id}) or the picture drawn so far ({scene='color'} or {scene='depth'}: water, glass, heat, soft edges); nil unbinds it.",
        "Samplers are declared in scene.shader_materials with type float or int; only geometry3d meshes use them.",
        vec![
            parameter("materialId", "string", "Declared shader material ID."),
            parameter("sampler", "string", "Declared sampler name."),
            parameter(
                "source",
                "ShaderTextureSource?",
                "{asset=id} for a float sampler, {data=id} for a data texture of the sampler's type (int: r32i/rgba32i), {scene='color'|'depth'} for a float sampler of a mesh the 3D camera sees, or nil",
            ),
        ],
        "nil",
        vec!["Update shader material texture state"],
        "Bindings are snapshot state of the shared material; every mesh using it reads the texture from the next frame.",
        vec![
            "SHADER_MATERIAL_UNKNOWN",
            "SHADER_SAMPLER_UNKNOWN",
            "SHADER_TEXTURE_TYPE",
            "DATA_TEXTURE_MISSING",
            "UI_PURE_VIEW inside renderItem",
        ],
        "api.shader.setTexture('land','heights',{data='heights'})",
        vec!["texture.set", "shader.setUniform", "geometry3d.set"],
    )]
}
