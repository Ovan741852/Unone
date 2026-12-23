struct Camera2D { position: vec2f, view_height: f32, aspect: f32 };
@group(0) @binding(0) var<uniform> camera: Camera2D;
@group(1) @binding(0) var texture: texture_2d<f32>;
@group(1) @binding(1) var textureSampler: sampler;
// x is 1 when the texture's rows are stored bottom first (a KTX2 block format), else 0.
@group(1) @binding(2) var<uniform> textureRows: vec4f;
fn stored_uv(uv: vec2f) -> vec2f { return vec2f(uv.x, mix(uv.y, 1. - uv.y, textureRows.x)); }

struct Out { @builtin(position) clip: vec4f, @location(0) uv: vec2f, @location(1) opacity: f32 };

@vertex fn vs(
  @location(0) p: vec2f,
  @location(1) uv: vec2f,
  @location(2) center: vec2f,
  @location(3) size: vec2f,
  @location(4) rotation: f32,
  @location(5) layer: f32,
  // Sheet cell in image space: origin and extent, v pointing down. A
  // negative width samples the cell right to left (a mirrored sprite).
  @location(6) uv_rect: vec4f,
  @location(7) opacity: f32,
) -> Out {
  let c = cos(rotation);
  let s = sin(rotation);
  let local = p * size;
  let world = center + vec2f(local.x * c - local.y * s, local.x * s + local.y * c);
  // Camera2D's view_height is the vertical world span.  The horizontal span
  // grows with the surface aspect, matching the engine's pointer mapping.
  let half_width = max(camera.view_height * max(camera.aspect, 0.0001) * 0.5, 0.0001);
  let half_height = max(camera.view_height * 0.5, 0.0001);
  var out: Out;
  out.clip = vec4f(
    (world.x - camera.position.x) / half_width,
    (world.y - camera.position.y) / half_height,
    // A sprite stands layer / 1000 above the picture, 10 below the camera, which sees 1000 both ways: the depth
    // that api.geometry3d meshes and api.fx effects are tested against (render/programs.rs camera_2d).
    0.505 - clamp(layer / 1000., -900., 900.) / 2000.,
    1.0,
  );
  out.uv = uv_rect.xy + uv * uv_rect.zw;
  out.opacity = opacity;
  return out;
}

@fragment fn fs(v: Out) -> @location(0) vec4f {
  let color = textureSample(texture, textureSampler, stored_uv(v.uv));
  return vec4f(color.rgb, color.a * v.opacity);
}
