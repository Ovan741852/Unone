//! The `api.projected` descriptors. Their bindings are in
//! runtime/bindings/projected.rs.

use super::{descriptor, parameter};
use crate::api::ApiDescriptor;

pub(super) fn descriptors() -> Vec<ApiDescriptor> {
    [
        ("setFrame", "Atomically publish a complete ordered encoded-RGB reference Frame.",
         vec![parameter("frame","ProjectedFrame","Explicit rgb8_encoded_rebuild_v1 retains constant triangle RGBA; rgb8_encoded_gouraud_v1 allows affine per-vertex RGB/alpha interpolation. Initial encoded rgb8/depth; ordered draws with independent alpha source/test, RGB ADD blend, depth compare/write, min/mag/U/V. 40B/u32 transport; W1,normalizedZ/RGBA. Matching official WebGL2 checked AAfalse worldhidden profile required; Native/WebGPU/custom unsupported. Original GPU precision/backdrop not implied.")],
         "nil", "api.projected.setFrame({profile='rgb8_encoded_rebuild_v1',initial={rgb8={0,0,0},depth=1},draws={}})"),
        ("set", "Atomically publish preprojected indexed geometry.",
         vec![parameter("id","string","1..128 UTF8 bytes"),parameter("geometry","ProjectedGeometry","texture;40B f32LE clip4/uv2/RGBA4 vertices;u32LE triangle indices;optional signed integer order,depth_test=true,depth_write=true,scissor={x,y,width,height} top-left pixels (physical, or design pixels with display.pixels \"design\"); color_mode=linear|encoded(defaultlinear),filter=nearest|linear(defaultnearest),sampling_space=linear|encoded(defaultlinear),address_mode=clamp|repeat(defaultclamp),alpha_cutoff=0..1(default0.05),alpha_compare=greater_equal(default)|greater; compares sampled alpha times vertex alpha without quantization. blend=opaque(default)|source_over|add: source_over blends straight alpha over the destination, add adds rgb times alpha to it (an additive pass such as a specular highlight); both keep the batch's depth_test and depth_write and use sampled alpha times vertex alpha. Official WebGL host-raster only; Native/checked-raster unsupported. Set alpha_cutoff=0 for full-alpha2D artwork; paint order remains signed order then UTF8 ID; no texture/opacity sorting.")],
         "nil", "api.projected.set('batch',{texture='texture://atlas',vertices=v,indices=i})"),
        ("remove", "Remove one existing projected batch.",vec![parameter("id","string","Existing batch ID")],"nil","api.projected.remove('batch')"),
        ("setWorldVisible", "Show or suppress normal world3D presentation without changing simulation or UI.",vec![parameter("visible","boolean","Default true; scene load resets true")],"nil","api.projected.setWorldVisible(false)"),
        ("getViewport", "Read the render target in the game's pixels and its revision: physical pixels, or with display.pixels \"design\" the design size scaled to fit the window (scale = physical pixels per pixel; the longer side extends).",vec![],"{width:number,height:number,aspect:number,scale:number,revision:number}","local view=api.projected.getViewport()"),
    ].into_iter().map(|(name,summary,args,result,example)|descriptor(
        &format!("projected.{name}"),"presentation",summary,
        "Transport a game-owned projector's output through official renderers; read docs/projected-geometry.md.",
        "No camera/world transform, culling, lighting, fog, picking or projection formula is inferred. Legacy opaque set supports native/Three WebGL; source_over and add require official WebGL host raster. setFrame requires the explicit official WebGL2 reference profile; Native/WebGPU/custom reject it.",
        args,result,vec!["Bounded presentation state only"],
        "Same canonical payload preserves revision; updates validate before mutation. Scene load clears presentation. Legacy set retains opaque/cutout defaults and omits default blend from canonical snapshots; explicit source_over is revision-bearing. Canvas sampling/crop/pixel equivalence requires actual GPU evidence. setFrame atomically replaces ordered draws and rebuilds caller-known encoded RGB/depth each redraw, with explicit alpha/test/RGB blend/depth/sampler. New Frame indexed W1/Z0..1 and constant triangle RGBA; no original GPU equivalence. Viewport defaults1280x720 headless and hosts report physical size.",
        [vec!["PROJECTED_INVALID","PROJECTED_LIMIT","PROJECTED_MISSING","PROJECTED_BACKEND_UNSUPPORTED","PROJECTED_BLEND_UNSUPPORTED"],
            if name=="getViewport" {vec![]} else {vec!["UI_PURE_VIEW inside renderItem"]}].concat(),example,vec!["camera.setTransform"])).collect()
}
