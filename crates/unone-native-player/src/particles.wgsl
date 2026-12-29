struct Camera { position: vec4f, forward: vec4f, right: vec4f, up: vec4f };
@group(0) @binding(0) var<uniform> camera: Camera;
// The particle image for textured batches; shape batches bind a 1x1 white texture.
@group(1) @binding(0) var image: texture_2d<f32>;
@group(1) @binding(1) var image_sampler: sampler;
// x is 1 when the texture's rows are stored bottom first (a KTX2 block format), else 0.
@group(1) @binding(2) var<uniform> textureRows: vec4f;
fn stored_uv(uv: vec2f) -> vec2f { return vec2f(uv.x, mix(uv.y, 1. - uv.y, textureRows.x)); }

struct Out {
    @builtin(position) clip: vec4f,
    @location(0) uv: vec2f,
    @location(1) color: vec4f,
    @location(2) shape: f32,
    @location(3) tex: vec2f,
    @location(4) textured: f32,
    @location(5) tex_next: vec2f,
    @location(6) fx: vec4f,
};

// fx: frame blend, erosion threshold, erosion softness, erosion on. Erosion eats the alpha below the threshold,
// so a particle tears apart from its thin parts instead of fading evenly.
fn erode(alpha: f32, fx: vec4f) -> f32 {
    if fx.w > 0.5 {
        return alpha * smoothstep(fx.y, fx.y + fx.z, alpha);
    }
    return alpha;
}

// particle: position.xyz, size (height); params: rotation, shape, aspect (width/height), textured flag;
// cell: flipbook rect u, v, width, height in texture space (origin top left); fx and cell_next as in Out.
struct Instance {
    @location(0) particle: vec4f,
    @location(1) color: vec4f,
    @location(2) params: vec4f,
    @location(3) cell: vec4f,
    @location(4) fx: vec4f,
    @location(5) cell_next: vec4f,
};

@vertex fn vs(@builtin(vertex_index) vertex: u32, instance: Instance) -> Out {
    var out = quad(vertex, instance);
    let delta = out.clip.xyz - camera.position.xyz;
    let depth = dot(delta, camera.forward.xyz);
    let near = camera.right.w;
    let far = camera.up.w;
    out.clip = vec4f(
        dot(delta, camera.right.xyz) / (camera.position.w * camera.forward.w),
        dot(delta, camera.up.xyz) / camera.position.w,
        far / (far - near) * depth - far * near / (far - near),
        depth,
    );
    return out;
}

// The 2D camera: no perspective, and the depth of sprite.wgsl.
@vertex fn vs_flat(@builtin(vertex_index) vertex: u32, instance: Instance) -> Out {
    var out = quad(vertex, instance);
    let world = out.clip.xyz;
    out.clip = vec4f(
        (world.x - camera.position.x) / (camera.position.w * camera.forward.w),
        (world.y - camera.position.y) / camera.position.w,
        0.505 - clamp(world.z, -900., 900.) / 2000.,
        1.,
    );
    return out;
}

// The corner's varyings, with its place in the world where the clip position goes.
fn quad(vertex: u32, instance: Instance) -> Out {
    let particle = instance.particle;
    let params = instance.params;
    let cell = instance.cell;
    let cell_next = instance.cell_next;
    let corners = array<vec2f, 6>(
        vec2f(-0.5, -0.5), vec2f(0.5, -0.5), vec2f(0.5, 0.5),
        vec2f(-0.5, -0.5), vec2f(0.5, 0.5), vec2f(-0.5, 0.5),
    );
    let corner = corners[vertex];
    let c = cos(params.x);
    let s = sin(params.x);
    let scaled = vec2f(corner.x * params.z, corner.y);
    let rotated = vec2f(scaled.x * c - scaled.y * s, scaled.x * s + scaled.y * c);
    let world = particle.xyz + particle.w * (camera.right.xyz * rotated.x + camera.up.xyz * rotated.y);
    var out: Out;
    out.clip = vec4f(world, 1.);
    // The silhouette lives in the quad's own frame, so it turns with the particle.
    out.uv = corner * 2.0;
    out.color = instance.color;
    out.shape = params.y;
    out.tex = vec2f(cell.x + (corner.x + 0.5) * cell.z, cell.y + (0.5 - corner.y) * cell.w);
    out.tex_next = vec2f(cell_next.x + (corner.x + 0.5) * cell_next.z, cell_next.y + (0.5 - corner.y) * cell_next.w);
    out.textured = params.w;
    out.fx = instance.fx;
    return out;
}

@fragment fn fs(v: Out) -> @location(0) vec4f {
    // Sample in uniform control flow; shape batches read the white texture. A blending flipbook cross-fades
    // into the next cell.
    let texel = mix(textureSample(image, image_sampler, stored_uv(v.tex)), textureSample(image, image_sampler, stored_uv(v.tex_next)), v.fx.x);
    if v.textured > 0.5 {
        let painted = erode(texel.a, v.fx) * v.color.a;
        if painted < 0.005 { discard; }
        return vec4f(texel.rgb * v.color.rgb, painted);
    }
    let r = length(v.uv);
    var mask = 1.0 - smoothstep(0.72, 1.0, r);
    if v.shape > 0.5 && v.shape < 1.5 {
        let diamond = abs(v.uv.x) + abs(v.uv.y);
        mask = 1.0 - smoothstep(0.82, 1.0, diamond);
    } else if v.shape > 1.5 && v.shape < 2.5 {
        let ring = abs(r - 0.72);
        mask = (1.0 - smoothstep(0.10, 0.24, ring)) * (1.0 - smoothstep(0.90, 1.0, r));
    } else if v.shape > 2.5 {
        let ellipse = length(vec2f(v.uv.x * 2.6, v.uv.y));
        mask = 1.0 - smoothstep(0.72, 1.0, ellipse);
    }
    let alpha = erode(mask, v.fx) * v.color.a;
    if alpha < 0.005 { discard; }
    return vec4f(v.color.rgb, alpha);
}
