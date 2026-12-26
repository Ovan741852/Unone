//! The `api.geometry3d` descriptors. Their bindings are in
//! runtime/bindings/geometry3d.rs.

use super::{descriptor, parameter};
use crate::api::ApiDescriptor;

/// The descriptor table for `api.geometry3d`; order is catalogue order.
pub(super) fn descriptors() -> Vec<ApiDescriptor> {
    vec![
        descriptor(
            "geometry3d.set",
            "presentation",
            "Create or replace a retained world-space mesh drawn by the camera on the GPU.",
            "Submit terrain, buildings or other generated geometry once, then move the camera or the mesh without rebuilding vertices in Luau.",
            "Not for an effect whose picture follows its age (a ring that grows, a slash that fades, a trail behind a moving head): declare an fx kind and emit it once (api.fx, docs/timed-fx.md); rebuilt here every tick it costs Luau, a copy and an upload each frame, and game perf reports it (PERF_MESH_REWRITTEN_EVERY_FRAME). Unlit: texture times vertex RGBA, unless material.shader names a scene shader material, whose optional vertex stage replaces the camera placement and whose declared attributes extend each vertex. material.blend 'additive' adds light for glow. A mesh whose size changes every tick can keep one large buffer and pass vertex_count and index_count: only that first part is read, checked and sent, so no new buffer is made per tick. Load an authored mesh from a data asset (api.assets.load returns its bytes as a buffer) instead of a long string in a script, which check refuses. A textured mesh draws once its image arrives; set it early with visible=false to have the image ready. The engine owns transport and GPU resources, not the meaning or generation of the mesh.",
            vec![
                parameter("id", "string", "1..128 UTF-8 bytes"),
                parameter(
                    "geometry",
                    "Geometry3D",
                    "{vertices,indices,vertex_count?,index_count?,texture?,transform?,material?,visible?}; vertex_count/index_count use only the first part of each buffer; 36-byte f32LE vertices position.xyz, uv, RGBA, then the shader material's declared attribute floats (44-byte anchor, pixel offset, uv, RGBA for screen billboards); u32LE triangle indices",
                ),
            ],
            "nil",
            vec!["Replace validated presentation geometry"],
            "Identical mesh content keeps its revision and resends no vertices; transform and visible are placement. Content changes allocate a deterministic world-monotonic revision. Canonical observations identify the mesh by format, counts, material and revision without its bytes; official hosts receive memory views. Applying a new scene clears runtime meshes.",
            vec![
                "GEOMETRY3D_INVALID names the first vertex, field and value out of range: positions +/-1000000, uv +/-65536, colors 0..1",
                "GEOMETRY3D_LIMIT: 1024 meshes / 2097152 vertices per world; 262144 vertices and 1572864 indices per mesh",
                "GEOMETRY3D_INVALID when vertex_count or index_count is not a whole number or needs more bytes than its buffer holds",
                "SHADER_MATERIAL_UNKNOWN",
                "Unsupported render hosts must reject geometry3d explicitly",
                "UI_PURE_VIEW inside renderItem",
            ],
            "api.geometry3d.set('ground',{vertices=vertices,indices=indices,texture='texture://ground'})",
            vec!["geometry3d.setTransform", "geometry3d.setVisible", "geometry3d.remove", "camera.setTransform", "fx.emit"],
        ),
        descriptor(
            "geometry3d.setTransform",
            "presentation",
            "Move, rotate or scale an existing retained mesh.",
            "Animate a placed object every tick without resending its vertices.",
            "Euler rotation in radians, like entity transform3d. The engine does not interpret the motion.",
            vec![
                parameter("id", "string", "Existing mesh ID"),
                parameter("transform", "Transform3D", "Finite position/rotation within +/-1000000, nonnegative scale"),
            ],
            "nil",
            vec!["Change mesh placement"],
            "Keeps the mesh revision; hosts update only the object transform.",
            vec!["GEOMETRY3D_MISSING", "GEOMETRY3D_INVALID", "UI_PURE_VIEW inside renderItem"],
            "api.geometry3d.setTransform('ship',{position={x=1,y=0,z=2},rotation={x=0,y=math.pi,z=0},scale={x=1,y=1,z=1}})",
            vec!["geometry3d.set", "geometry3d.setTransforms"],
        ),
        descriptor(
            "geometry3d.setTransforms",
            "presentation",
            "Draw one retained mesh at several transforms as GPU instances, each with its own tint and opacity.",
            "Repeat a mesh, such as wrapping terrain tiles, identical props or a swarm of blades that fade on their own, \
             without duplicating its vertices.",
            "Replaces every placement of the mesh and its colours; an empty list draws nothing. Without colors every \
             instance is white and opaque. The engine does not choose the placements.",
            vec![
                parameter("id", "string", "Existing mesh ID"),
                parameter("transforms", "{Transform3D}", "Dense array of at most 4096 transforms"),
                parameter(
                    "colors",
                    "{Geometry3DInstanceColor}?",
                    "One per transform: tint {r,g,b} and opacity, each in 0..1 (default white, 1), multiplying the \
                     instance's vertex colours",
                ),
            ],
            "nil",
            vec!["Change mesh placements"],
            "Keeps the mesh revision; hosts update only instance matrices and colours.",
            vec!["GEOMETRY3D_MISSING", "GEOMETRY3D_INVALID", "GEOMETRY3D_LIMIT", "UI_PURE_VIEW inside renderItem"],
            "api.geometry3d.setTransforms('terrain',{{position={x=-128,y=0,z=0}},{position={x=0,y=0,z=0}},{position={x=128,y=0,z=0}}},{{},{opacity=.5},{tint={1,.8,.3}}})",
            vec!["geometry3d.set", "geometry3d.setTransform", "geometry3d.setInstances"],
        ),
        descriptor(
            "geometry3d.setInstances",
            "presentation",
            "Draw one retained mesh once per packed record of a buffer: any affine pose plus a tint and opacity per copy.",
            "Move, stretch, shear or mirror many copies of one fixed mesh every tick (blades, shards, glyphs, hands) by \
             writing 64 bytes per copy instead of rewriting their vertices or building a table per copy. A vertex \
             (x, y, z) of the mesh draws at position + x*xAxis + y*yAxis + z*zAxis, so vertex code of that form \
             converts exactly: the axes may be any length and need not be square to each other.",
            "Not for a piece whose vertices move relative to each other (a bending trail, a part pressed onto the \
             ground): only the whole copy's pose changes. Not for an effect whose picture follows only its age: \
             declare an fx kind (api.fx). A mirrored copy of a single-sided mesh shows its back; give mirrored copies a \
             double_sided material.",
            vec![
                parameter("id", "string", "Existing mesh ID"),
                parameter(
                    "instances",
                    "buffer",
                    "16 little-endian f32 per copy (format f32le-axes3-p3-rgba4-v1): x axis xyz, y axis xyz, z axis \
                     xyz, position xyz, then tint r, g, b and opacity, each 0..1, multiplying the vertex colours; longer \
                     buffers are fine",
                ),
                parameter("count", "number", "Whole number of copies to read from the start of the buffer, 0..4096; 0 draws nothing"),
            ],
            "nil",
            vec!["Change mesh placements"],
            "Replaces the placements of setTransform and setTransforms, which in turn replace these. Keeps the mesh \
             revision; identical bytes keep their own revision, and hosts receive the records as bytes.",
            vec!["GEOMETRY3D_MISSING", "GEOMETRY3D_INVALID", "GEOMETRY3D_LIMIT", "UI_PURE_VIEW inside renderItem"],
            "local b=buffer.create(64)\n-- x axis twice as long, y axis leaning along x (a shear), z axis up, at (3,0,0), half faded\n\
             for i,v in {2,0,0, .5,1,0, 0,0,1, 3,0,0, 1,1,1,.5} do buffer.writef32(b,(i-1)*4,v) end\n\
             api.geometry3d.setInstances('blade',b,1)",
            vec!["geometry3d.set", "geometry3d.setTransforms"],
        ),
        descriptor(
            "geometry3d.setVisible",
            "presentation",
            "Show or hide an existing retained mesh without releasing it.",
            "Toggle a prepared mesh cheaply instead of removing and recreating it.",
            "Hidden meshes keep their GPU resources.",
            vec![parameter("id", "string", "Existing mesh ID"), parameter("visible", "boolean", "Whether it draws")],
            "nil",
            vec!["Change mesh visibility"],
            "Keeps the mesh revision.",
            vec!["GEOMETRY3D_MISSING", "UI_PURE_VIEW inside renderItem"],
            "api.geometry3d.setVisible('ship',false)",
            vec!["geometry3d.set"],
        ),
        descriptor(
            "geometry3d.setBounds",
            "presentation",
            "Say where the copies of a mesh stay, so that players skip those out of the camera's sight (frustum culling).",
            "Players leave out by themselves the copies of a mesh that the 3D camera does not see. A material with a \
             vertex stage of its own may put vertices anywhere, so its meshes are always drawn until their bounds are \
             known: 'vertices' when the stage only places them and passes values on, or a ball around everything it can \
             reach (a baked walk, a flag, a shadow laid on the ground).",
            "Not a way to hide a mesh: use setVisible. Not needed without a vertex stage. A ball that is too small makes \
             copies vanish at the edge of the picture; make it large enough for every pose.",
            vec![
                parameter("id", "string", "Existing mesh ID"),
                parameter(
                    "bounds",
                    "Geometry3DBounds?",
                    "'vertices', or {radius=number,center={x,y,z}?} in the mesh's own coordinates (each copy's pose applies \
                     to it); nil draws every copy again",
                ),
            ],
            "nil",
            vec!["Change what players draw"],
            "Keeps the mesh revision. set replaces it, like a placement. The simulation never sees which copies were drawn.",
            vec!["GEOMETRY3D_MISSING", "GEOMETRY3D_INVALID", "UI_PURE_VIEW inside renderItem"],
            "api.geometry3d.setBounds('house','vertices')\napi.geometry3d.setBounds('flag',{radius=2.5,center={x=0,y=1,z=0}})",
            vec!["geometry3d.set", "geometry3d.setInstances", "geometry3d.setVisible", "geometry3d.setLevels"],
        ),
        descriptor(
            "geometry3d.setBatch",
            "presentation",
            "Draw a mesh together with the others of its batch that share its texture and material, as one mesh in one \
             draw call (static batching, dynamic batching).",
            "Many different small meshes with the same picture and material each cost a draw call: walls, props, plants, \
             the parts of a town. Give those that stand still, one batch per area the camera sees at once. For many \
             copies of one mesh use setInstances instead: it stores and moves its vertices once.",
            "Not a free win, and off unless you ask: a batch's vertices are stored once per copy, it is in sight or out \
             of sight as a whole, its members are drawn in full detail (no levels), and every tick in which a member \
             moves writes and sends the joined vertices again. Measure both ways; see docs/geometry3d.md, 'Batches'. Not \
             for screen billboards or for a vertex stage that reads unone_copy.",
            vec![
                parameter("id", "string", "Existing mesh ID"),
                parameter("batch", "string?", "The batch's name, 1..128 bytes, new or used before; nil draws the mesh by itself again"),
            ],
            "nil",
            vec!["Change what players draw"],
            "Keeps the mesh, its revision and everything a game reads back; set takes the mesh out of its batch. Blended \
             members are painted in the order of their ids. A vertex stage gets positions that are already in the world \
             and the identity as model.",
            vec!["GEOMETRY3D_MISSING", "GEOMETRY3D_INVALID", "UI_PURE_VIEW inside renderItem"],
            "for _,id in {'house','fence','well'} do api.geometry3d.setBatch(id,'square') end",
            vec!["geometry3d.set", "geometry3d.setInstances", "geometry3d.setBounds"],
        ),
        descriptor(
            "geometry3d.setLevels",
            "presentation",
            "Give a mesh simpler versions of itself for copies that are small in the picture (level of detail).",
            "A crowd or a forest drawn in full costs the same per copy near and far. With levels, players draw each copy \
             with as few triangles as its size in the picture allows. The glTF plugin makes the levels of its moving \
             models and sets them itself.",
            "Not for a mesh whose vertices change: set drops the levels. Not needed for a mesh of a few hundred \
             triangles, or for one that is always as large in the picture. A level that is too rough for its size shows \
             as a jump when a copy comes nearer.",
            vec![
                parameter("id", "string", "Existing mesh ID"),
                parameter(
                    "levels",
                    "{Geometry3DLevel}?",
                    "At most 3, each {indices=buffer,size=number,index_count=number?}: u32LE triangle indices into the \
                     mesh's own vertices, fewer than the level before, drawn while the copy's ball (geometry3d.setBounds) \
                     covers no more than size of the picture's height (0.1 is a tenth); sizes fall from level to level; nil \
                     or an empty list draws every copy in full again",
                ),
            ],
            "nil",
            vec!["Change mesh content"],
            "Issues a new mesh revision, once: the same levels again keep it, and so does set with the same content. A \
             mesh whose material has a vertex stage needs setBounds, or its copies have no known size and stay in full. \
             The simulation never sees which level was drawn.",
            vec!["GEOMETRY3D_MISSING", "GEOMETRY3D_INVALID", "GEOMETRY3D_LIMIT", "UI_PURE_VIEW inside renderItem"],
            "api.geometry3d.setLevels('tree',{{indices=half,size=.25},{indices=quarter,size=.1}})",
            vec!["geometry3d.set", "geometry3d.setBounds", "geometry3d.setInstances"],
        ),
        descriptor(
            "geometry3d.remove",
            "presentation",
            "Release a retained mesh.",
            "Free a mesh at a lifecycle boundary.",
            "Does not affect entities or other meshes.",
            vec![parameter("id", "string", "Existing mesh ID")],
            "nil",
            vec!["Remove presentation mesh"],
            "Missing IDs fail. Recreating a removed ID receives a fresh revision.",
            vec!["GEOMETRY3D_MISSING", "UI_PURE_VIEW inside renderItem"],
            "api.geometry3d.remove('ship')",
            vec!["geometry3d.set"],
        ),
    ]
}
