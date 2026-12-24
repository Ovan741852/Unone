// The model's picture in a soft light from `light`; the game may replace this whole function. copy_extra is what the
// game gave this copy: here x whitens it, as when it is hit.
vec4 unoneShade(vec2 uv,vec4 color){
 float lit=0.5+0.5*dot(normalize(world_facing),normalize(light));
 return vec4(mix(color.rgb*mix(0.45,1.1,lit*lit),vec3(1.0),clamp(copy_extra.x,0.0,1.0)),color.a);
}
