// What a surface without a graphics card reads of a published world: its camera, and each mesh with its copies.
import {visibleHeightOf} from '../shared/webgpu-snapshot.js';

const BILLBOARD='f32le-p3-o2-uv2-rgba4-u32-v1',NEAR=.1;
const ALONE=new Float32Array([1,0,0,0,1,0,0,0,1,0,0,0,1,1,1,1]);
/** How many numbers a copy has: its x, y and z axes, its place, its tint and its opacity. */
export const COPY=16;

/**
 * The camera of a picture of W x H pixels. A flat one puts a point at (x0+x*k, y0-y*k). One with depth has its eye e, the
 * directions f (ahead), r (right) and u (up), and `focal` pixels at depth 1; its middle is at (cx, cy), and (x, y) is where
 * the picture begins on what it is drawn on.
 */
export function viewOf(world,W,H,x=0,y=0){
  const c=world.camera3d;
  if(!c){
    const k=H/visibleHeightOf(world.camera),at=world.camera?.position;
    return {W,H,flat:true,k,x0:W/2-(at?.x??0)*k,y0:H/2+(at?.y??0)*k};
  }
  const e=c.position,up=c.up??{x:0,y:1,z:0},f=unit(c.target.x-e.x,c.target.y-e.y,c.target.z-e.z);
  const side=cross(f,[up.x??0,up.y??1,up.z??0]),r=Math.hypot(...side)<1e-6?[1,0,0]:unit(...side),u=cross(r,f);
  // The host mirrors a left-handed world and its camera together: what was right is left, and the front stays the front.
  const facing=c.handedness==='left'?-1:1;
  return {W,H,cx:x+W/2,cy:y+H/2,flat:false,ex:e.x,ey:e.y,ez:e.z,fx:f[0],fy:f[1],fz:f[2],rx:r[0]*facing,ry:r[1]*facing,rz:r[2]*facing,ux:u[0],uy:u[1],uz:u[2],
    focal:H*.5/Math.tan(c.fov_degrees*Math.PI/360),near:NEAR,facing};
}
const cross=(a,b)=>[a[1]*b[2]-a[2]*b[1],a[2]*b[0]-a[0]*b[2],a[0]*b[1]-a[1]*b[0]];
function unit(x,y,z){const n=Math.hypot(x,y,z)||1;return [x/n,y/n,z/n];}

/** Where a view shows a point: `[x, y, pixels per unit there]`; the last is 0 for one behind the camera. */
export function spot(view,x,y,z,out=[0,0,0]){
  if(view.flat){out[0]=view.x0+x*view.k;out[1]=view.y0-y*view.k;out[2]=view.k;return out;}
  x-=view.ex;y-=view.ey;z-=view.ez;
  const depth=x*view.fx+y*view.fy+z*view.fz,k=depth<view.near?0:view.focal/depth;
  out[0]=view.cx+k*(x*view.rx+y*view.ry+z*view.rz);out[1]=view.cy-k*(x*view.ux+y*view.uy+z*view.uz);out[2]=k;
  return out;
}

/** `memory` is the host's `options.instanceMemory`: the buffer a published view points into, valid while a frame is drawn. */
export function createMeshReader(memory){
  const decoded=new WeakMap(),posed=new WeakMap();
  function numbers(Type,view){
    const buffer=memory?.({memory:view}),size=Type.BYTES_PER_ELEMENT;
    if(!(buffer instanceof ArrayBuffer)||view.offset+view.byte_length>buffer.byteLength)throw Error('GEOMETRY3D_INVALID: memory view');
    return view.offset%size?new Type(buffer.slice(view.offset,view.offset+view.byte_length)):new Type(buffer,view.offset,view.byte_length/size);
  }
  const text=(Type,data)=>new Type(Uint8Array.from(atob(data),c=>c.charCodeAt(0)).buffer);
  function shape(mesh){
    if(mesh.memory)return {vertices:numbers(Float32Array,mesh.memory.vertices),indices:numbers(Uint32Array,mesh.memory.indices)};
    let own=decoded.get(mesh);
    if(own?.revision!==mesh.revision)decoded.set(mesh,own={revision:mesh.revision,vertices:text(Float32Array,mesh.vertices),indices:text(Uint32Array,mesh.indices)});
    return own;
  }
  function copies(id,world){
    const packed=world.geometry3d_instances?.[id],placed=world.geometry3d_placements?.[id];
    if(packed)return packed.memory?numbers(Float32Array,packed.memory):text(Float32Array,packed.data??'');
    if(!placed?.transforms)return ALONE;
    // A published placement never changes; what a test or an editor hands in may.
    const kept=Object.isFrozen(placed)?posed.get(placed):null,out=kept??pack(placed);
    if(!kept)posed.set(placed,out);
    return out;
  }
  // The numbers of the copies the core found in sight, those in full detail first, then each simpler level's.
  function seen(row,count){
    if(!row||!row.memory&&row.counts.length<2)return null;
    return {counts:row.counts,numbers:row.memory?numbers(Uint16Array,row.memory):Uint16Array.from({length:count},(_,i)=>i)};
  }
  return {
    /** One mesh as numbers. `uv` and `color` say where in a vertex these begin, `normal` where its `normal3` does, or -1. */
    read(id,world){
      const mesh=world.geometry3d[id],billboard=mesh.format===BILLBOARD,{vertices,indices}=shape(mesh),poses=copies(id,world);
      let normal=-1,at=9;
      for(const {name,size} of world.shader_materials?.[mesh.material?.shader]?.attributes??[]){if(name==='normal3')normal=at;at+=size;}
      return {id,vertices,indices,billboard,normal,poses,count:mesh.vertex_count,stride:vertices.length/mesh.vertex_count,uv:billboard?5:3,color:billboard?7:5,
        copies:poses.length/COPY,own:mesh.index_count,levels:mesh.levels??[],shown:seen(world.geometry3d_shown?.[id],poses.length/COPY)};
    },
    /** The texels of a data texture, in its own kind of number. */
    texels(entry){
      const Type=entry.format==='rgba8'?Uint8Array:entry.format.endsWith('32i')?Int32Array:Float32Array;
      return entry.memory?numbers(Type,entry.memory):text(Type,entry.data);
    },
  };
}
// Transforms as api.geometry3d.setInstances packs its copies. The rotation is three.js's Euler XYZ.
function pack({transforms,colors}){
  const out=new Float32Array(transforms.length*COPY);
  transforms.forEach(({position:p,rotation:q,scale:s},i)=>{
    const a=Math.cos(q.x),b=Math.sin(q.x),c=Math.cos(q.y),d=Math.sin(q.y),e=Math.cos(q.z),f=Math.sin(q.z);
    out.set([c*e*s.x,(a*f+b*e*d)*s.x,(b*f-a*e*d)*s.x,-c*f*s.y,(a*e-b*f*d)*s.y,(b*e+a*f*d)*s.y,d*s.z,-b*c*s.z,a*c*s.z,p.x,p.y,p.z,...colors?.[i]??[1,1,1,1]],i*COPY);
  });
  return out;
}

/** Calls `each(b, start, end)` for every copy to draw: where its numbers begin, and which indices are its triangles. */
export function eachCopy(mesh,each){
  const {shown}=mesh;
  if(!shown){for(let i=0;i<mesh.copies;i++)each(i*COPY,0,mesh.own);return;}
  let start=0,at=0;
  shown.counts.forEach((count,level)=>{
    const end=start+(level?mesh.levels[level-1].index_count:mesh.own);
    for(let i=0;i<count;i++)each(shown.numbers[at+i]*COPY,start,end);
    at+=count;start=end;
  });
}

const boxes=new WeakMap();
/** The middle of a mesh and half its size along each axis, found once per revision. `entry` is the published mesh. */
export function boxOf(entry,{vertices,stride,count}){
  let box=boxes.get(entry);
  if(box&&box.revision===entry.revision)return box;
  const low=[Infinity,Infinity,Infinity],high=[-Infinity,-Infinity,-Infinity];
  for(let i=0;i<count;i++)for(let n=0;n<3;n++){const v=vertices[i*stride+n];if(v<low[n])low[n]=v;if(v>high[n])high[n]=v;}
  boxes.set(entry,box={revision:entry.revision,middle:low.map((v,n)=>(v+high[n])/2),half:low.map((v,n)=>(high[n]-v)/2)});
  return box;
}

/** How near a mesh is, by the middle of all its copies: the higher, the nearer. As the core tells it of blended ones. */
export function nearness(entry,mesh,view){
  const {middle:[x,y,z]}=boxOf(entry,mesh),{poses:M}=mesh,low=[Infinity,Infinity,Infinity],high=[-Infinity,-Infinity,-Infinity];
  for(let b=0;b<M.length;b+=COPY)for(let n=0;n<3;n++){
    const v=x*M[b+n]+y*M[b+3+n]+z*M[b+6+n]+M[b+9+n];
    if(v<low[n])low[n]=v;if(v>high[n])high[n]=v;
  }
  const [X,Y,Z]=low.map((v,n)=>(v+high[n])/2);
  return view.flat?Z:-((X-view.ex)*view.fx+(Y-view.ey)*view.fy+(Z-view.ez)*view.fz);
}
