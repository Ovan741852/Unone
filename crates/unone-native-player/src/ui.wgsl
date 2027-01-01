// UI instances: a clip-space rectangle (left, top, right, bottom) and its
// texture window (u0, v0, u1, v1). A tile holds a leaf as it was rastered; a
// picture is read directly, clipped to its leaf's rounded box and tinted. slant turns the rectangle into the
// parallelogram of a turned picture: how far y moves along its top edge and x along its left one.
@group(0) @binding(0) var picture:texture_2d<f32>;
@group(0) @binding(1) var filtering:sampler;
struct I { @location(0) rect:vec4<f32>, @location(1) window:vec4<f32>, @location(2) limits:vec4<f32>,
 @location(3) box:vec4<f32>, @location(4) params:vec4<f32>, @location(5) tint:vec4<f32>, @location(6) slant:vec2<f32> };
struct V { @builtin(position) position:vec4<f32>, @location(0) uv:vec2<f32>, @location(1) @interpolate(flat) limits:vec4<f32>,
 @location(2) @interpolate(flat) box:vec4<f32>, @location(3) @interpolate(flat) params:vec4<f32>, @location(4) @interpolate(flat) tint:vec4<f32> };
fn corner_of(i:u32)->vec2<f32>{return array<vec2<f32>,6>(vec2(0.,0.),vec2(0.,1.),vec2(1.,0.),vec2(1.,0.),vec2(0.,1.),vec2(1.,1.))[i];}
fn place(in:I,corner:vec2<f32>)->vec4<f32>{
 return vec4(mix(in.rect.x,in.rect.z,corner.x)+in.slant.y*corner.y,mix(in.rect.y,in.rect.w,corner.y)+in.slant.x*corner.x,0.,1.);
}
@vertex fn vs(@builtin(vertex_index) i:u32,in:I)->V {
 let corner=corner_of(i);
 var o:V;o.position=place(in,corner);
 o.uv=mix(in.window.xy,in.window.zw,corner);o.limits=in.limits;o.box=in.box;o.params=in.params;o.tint=in.tint;return o;
}
fn linear(c:vec3<f32>)->vec3<f32>{return select(pow((c+.055)/1.055,vec3(2.4)),c/12.92,c<=vec3(.04045));}
// params: corner radius in pixels, opacity, then what is drawn: 1 a picture; 2 a coloured box, whose fill is tint and
// whose border is limits (colour) and params.w (pixels); 3 a letter, whose picture says how much of a pixel it covers.
@fragment fn fs(v:V)->@location(0) vec4<f32>{
 let picked=textureSampleBias(picture,filtering,select(v.uv,clamp(v.uv,v.limits.xy,v.limits.zw),v.params.z>.5&&v.params.z<1.5),-.5);
 if(v.params.z<.5){return vec4(picked.rgb,picked.a*v.params.y);}
 let half=v.box.zw*.5;
 let q=abs(v.position.xy-v.box.xy-half)-half+v.params.x;
 let outside=length(max(q,vec2(0.)))+min(max(q.x,q.y),0.)-v.params.x;
 let mask=v.params.y*clamp(.5-outside,0.,1.);
 if(v.params.z>2.5){return vec4(linear(v.tint.rgb),v.tint.a*picked.r*mask);}
 if(v.params.z>1.5){
  let edge=v.limits.a*clamp(outside+v.params.w+.5,0.,1.)*step(.001,v.params.w);
  let under=v.tint.a*(1.-edge);let a=edge+under;
  return vec4(linear((v.limits.rgb*edge+v.tint.rgb*under)/max(a,.0001)),a*mask);
 }
 let colour=clamp(picked.rgb/max(picked.a,.0001),vec3(0.),vec3(1.))*v.tint.rgb;
 return vec4(linear(colour),picked.a*mask);
}

// The rest draws the same with less, where paints.rs says that it can: each number a pixel takes from the corners costs it time,
// and a phone's GPU has millions of pixels to do. tint has the opacity in it.
struct P { @builtin(position) position:vec4<f32>, @location(0) uv:vec2<f32>, @location(1) @interpolate(flat) tint:vec4<f32>,
 @location(2) @interpolate(flat) limits:vec4<f32> };
@vertex fn vs_picture(@builtin(vertex_index) i:u32,in:I)->P {
 let corner=corner_of(i);
 return P(place(in,corner),mix(in.window.xy,in.window.zw,corner),vec4(in.tint.rgb,in.params.y),in.limits);
}
@vertex fn vs_ink(@builtin(vertex_index) i:u32,in:I)->P {
 let corner=corner_of(i);
 return P(place(in,corner),mix(in.window.xy,in.window.zw,corner),vec4(linear(in.tint.rgb),in.tint.a*in.params.y),in.limits);
}
fn tinted(picked:vec4<f32>,tint:vec4<f32>)->vec4<f32>{
 return vec4(linear(clamp(picked.rgb/max(picked.a,.0001),vec3(0.),vec3(1.))*tint.rgb),picked.a*tint.a);
}
@fragment fn fs_part(p:P)->@location(0) vec4<f32>{
 return tinted(textureSampleBias(picture,filtering,clamp(p.uv,p.limits.xy,p.limits.zw),-.5),p.tint);
}
@fragment fn fs_whole(p:P)->@location(0) vec4<f32>{return tinted(textureSampleBias(picture,filtering,p.uv,-.5),p.tint);}
@fragment fn fs_letter(p:P)->@location(0) vec4<f32>{return vec4(p.tint.rgb,p.tint.a*textureSampleBias(picture,filtering,p.uv,-.5).r);}
@fragment fn fs_fill(p:P)->@location(0) vec4<f32>{return p.tint;}
