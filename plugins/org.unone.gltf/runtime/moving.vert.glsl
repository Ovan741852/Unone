// Moves a vertex with the baked poses of unone-moving.luau. `poses` has a row per pose and three texels per joint, the
// rows of its matrix. `copies` has a row per drawn copy: two clips as (pose, next pose, blend, weight of the second
// clip), then the game's own four numbers.
vec4 moving_fetch(float joint,int pose,int line){return texelFetch(poses,ivec2(int(joint)*3+line,pose),0);}
vec4 moving_pose(int pose,int line){
 return moving_fetch(joints.x,pose,line)*weights.x+moving_fetch(joints.y,pose,line)*weights.y
  +moving_fetch(joints.z,pose,line)*weights.z+moving_fetch(joints.w,pose,line)*weights.w;
}
vec4 moving_line(vec4 a,vec4 b,int line){
 vec4 now=mix(moving_pose(int(a.x),line),moving_pose(int(a.y),line),a.z);
 if(b.w>0.0)now=mix(now,mix(moving_pose(int(b.x),line),moving_pose(int(b.y),line),b.z),b.w);
 return now;
}
vec4 unoneVertex(vec3 position,mat4 model){
 vec4 a=texelFetch(copies,ivec2(0,unone_copy),0),b=texelFetch(copies,ivec2(1,unone_copy),0);
 copy_extra=texelFetch(copies,ivec2(2,unone_copy),0);
 vec4 x=moving_line(a,b,0),y=moving_line(a,b,1),z=moving_line(a,b,2),p=vec4(position,1.0);
 vec4 world=model*vec4(dot(x,p),dot(y,p),dot(z,p),1.0);
 world_facing=normalize(mat3(model)*vec3(dot(x.xyz,facing),dot(y.xyz,facing),dot(z.xyz,facing)));
 world_place=world.xyz;
 return unone_projection*unone_view*world;
}
