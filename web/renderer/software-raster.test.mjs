import test from 'node:test';
import assert from 'node:assert/strict';
import {ADD,OVER,createRaster} from './software-raster.js';
import {createMeshReader,viewOf} from './software-view.js';
import {at,mesh} from './fixtures/canvas2d.mjs';

const W=64,H=48,context={createImageData:(width,height)=>({width,height,data:new Uint8ClampedArray(width*height*4)})};
const camera=(position,target,rest={})=>({position,target,up:{x:0,y:1,z:0},fov_degrees:60,...rest});
const job=rest=>({texture:null,data:null,cut:0,wrap:false,blend:0,side:0,colors:'srgb',sun:null,pixel:null,vertex:null,fades:true,...rest});
const rgba=pixel=>[pixel&255,(pixel>>>8)&255,(pixel>>>16)&255];
function scene(world,view){
 const raster=createRaster(),meshes=createMeshReader();raster.resize(context,W,H);raster.begin(0xff000000);
 return {raster,draw:(id,how={})=>raster.draw(meshes.read(id,world),job(how),view),pixel:(x,y)=>rgba(raster.pixels[y*W+x])};
}
// A picture whose pixels are all different, one number a pixel.
const texture={width:8,height:8},data=Uint32Array.from({length:64},(_,i)=>(0xff000000|(i%8*30+20)|(Math.floor(i/8)*30+20)<<8|(i*3)<<16)>>>0);
let seed=7;const random=()=>(seed=seed*16807%2147483647)/2147483647,between=(a,b)=>a+(b-a)*random();

// Every pixel of its own: a ray from the eye through it, against every triangle, in full numbers.
function slow(view,triangles,x,y){
 const {W,H,focal}=view,px=(x+.50137-W/2)/focal,py=(H/2-y-.50071)/focal;
 const ray=[0,1,2].map(n=>[view.fx,view.fy,view.fz][n]+[view.rx,view.ry,view.rz][n]*px+[view.ux,view.uy,view.uz][n]*py),eye=[view.ex,view.ey,view.ez];
 const sub=(a,b)=>a.map((v,n)=>v-b[n]),dot=(a,b)=>a[0]*b[0]+a[1]*b[1]+a[2]*b[2],cross=(a,b)=>[a[1]*b[2]-a[2]*b[1],a[2]*b[0]-a[0]*b[2],a[0]*b[1]-a[1]*b[0]];
 let best=null,close=false;
 for(const [a,b,c] of triangles){
  const e=sub(b,a),f=sub(c,a),p=cross(ray,f),det=dot(e,p);if(Math.abs(det)<1e-9)continue;
  const s=sub(eye,a),v=dot(s,p)/det,q=cross(s,e),w=dot(ray,q)/det,depth=dot(f,q)/det,edge=Math.min(v,w,1-v-w);
  if(Math.abs(edge)<.01||Math.abs(depth-view.near)<.01){if(edge>-.01&&depth>view.near-.01)close=true;}
  if(edge<0||depth<view.near)continue;
  if(best&&Math.abs(best.depth-depth)<.01)close=true;
  if(!best||depth<best.depth)best={depth,u:a[3]+v*(b[3]-a[3])+w*(c[3]-a[3]),v:a[4]+v*(b[4]-a[4])+w*(c[4]-a[4])};
 }
 return {best,close};
}
const side=u=>Math.abs(u*8-Math.round(u*8))<.05;

for(const [name,handedness] of [['right-handed','right'],['left-handed','left']])test(`triangles, some of them through the near plane, are where a slow ${name} reference has them`,()=>{
 let compared=0,cut=0;
 for(let round=0;round<12;round++){
  const world={camera3d:camera({x:between(-1,1),y:between(-1,1),z:4},{x:between(-1,1),y:0,z:0},{handedness})},view=viewOf(world,W,H),corners=[];
  for(let i=0;i<30;i++)corners.push([between(-5,5),between(-4,4),between(-4,7),random(),random(),1,1,1,1]);
  world.geometry3d={m:mesh(corners,[...corners.keys()])};
  const {draw,raster}=scene(world,view);draw('m',{texture,data});
  // What the mesh reader read is what was drawn: 32-bit numbers.
  const single=corners.map(c=>c.map(Math.fround)),triangles=Array.from({length:10},(_,i)=>single.slice(i*3,i*3+3));
  cut+=triangles.filter(t=>{const behind=t.filter(p=>(p[0]-view.ex)*view.fx+(p[1]-view.ey)*view.fy+(p[2]-view.ez)*view.fz<view.near).length;return behind===1||behind===2;}).length;
  for(let y=0;y<H;y++)for(let x=0;x<W;x++){
   const {best,close}=slow(view,triangles,x,y);
   if(close||best&&(side(best.u)||side(1-best.v)))continue;
   const wanted=best?data[Math.floor((1-best.v)*8)*8+Math.floor(best.u*8)]:0xff000000;
   assert.deepEqual(rgba(raster.pixels[y*W+x]),rgba(wanted),`round ${round}, pixel ${x},${y}`);compared++;
  }
 }
 assert.ok(compared>12*W*H*.6,'most pixels are far from every edge: '+compared);assert.ok(cut>20,'the near plane cuts: '+cut);
});

const ahead={camera3d:camera({x:0,y:0,z:4},{x:0,y:0,z:0})};
const wall=(z,colour,size=20,uv=[[0,0],[1,0],[1,1],[0,1]])=>mesh([[-1,-1],[1,-1],[1,1],[-1,1]].map(([x,y],i)=>[x*size/2,y*size/2,z,...uv[i],...colour]),[0,1,2,0,2,3]);

test('light adds to what is under it, glass covers it, and neither hides what comes later',()=>{
 const world={...ahead,geometry3d:{back:wall(-1,[.2,.4,.6,1]),light:wall(0,[.5,.1,.1,.5]),glass:wall(1,[1,1,1,.25])}},view=viewOf(world,W,H),{draw,pixel}=scene(world,view);
 draw('back');assert.deepEqual(pixel(30,20),[51,102,153]);
 draw('light',{blend:ADD});assert.deepEqual(pixel(30,20),[114,114,165].map((v,n)=>[51+63.75,102+12.75,153+12.75][n]|0));
 const under=pixel(30,20);draw('glass',{blend:OVER});assert.deepEqual(pixel(30,20),under.map(v=>v*.75+63.75|0));
 // The light is behind the glass, and glass wrote no depth.
 draw('light',{blend:ADD});assert.ok(pixel(30,20)[0]>under[0]*.75+63.75);
});

test('what is behind something solid does not show, whichever is drawn first',()=>{
 const world={...ahead,geometry3d:{near:wall(1,[1,0,0,1],1),far:wall(-1,[0,1,0,1])}},view=viewOf(world,W,H);
 for(const order of [['near','far'],['far','near']]){
  const {draw,pixel}=scene(world,view);order.forEach(id=>draw(id));
  assert.deepEqual([pixel(32,24),pixel(2,2)],[[255,0,0],[0,255,0]]);
 }
 const {draw,pixel}=scene(world,view);draw('near');draw('far',{blend:ADD});assert.deepEqual(pixel(32,24),[255,0,0],'a glow too');
});

test('a cut-out picture has holes, through which the wall behind it shows and is not hidden',()=>{
 const half={width:2,height:1},pixels=Uint32Array.of(0xff0000ff,0x7000ff00),world={...ahead,geometry3d:{leaf:wall(1,[1,1,1,1]),back:wall(-1,[0,0,1,1])}};
 const {draw,pixel}=scene(world,viewOf(world,W,H));
 draw('leaf',{texture:half,data:pixels,cut:128});draw('back');
 assert.deepEqual([pixel(10,24),pixel(50,24)],[[255,0,0],[0,0,255]]);
});

test('colours go from corner to corner in correct perspective, alone, over a picture and into a game\'s own pixels',()=>{
 // A wall that leans away: 1 at its left edge, 0 at its right.
 const lean=mesh([[-1,-1,1],[1,-1,-3],[1,1,-3],[-1,1,1]].map(([x,y,z])=>[x*4,y*4,z,(1-x)/2,.5,(1-x)/2,1,1,1]),[0,1,2,0,2,3]),world={...ahead,geometry3d:{lean}},view=viewOf(world,W,H);
 const white={width:1,height:1},seen=[];
 const ways=[{},{texture:white,data:Uint32Array.of(0xffffffff)},{pixel:(u,v,r,g,b,a)=>{seen.push(Math.abs(u-r));return (0xff<<24|255<<16|255<<8|r*255)>>>0;}}];
 const rows=ways.map(how=>{const {draw,raster}=scene(world,view);draw('lean',how);return Array.from({length:W},(_,x)=>raster.pixels[20*W+x]&255);});
 assert.deepEqual(rows[1].map((v,n)=>Math.abs(v-rows[0][n])<2),Array(W).fill(true));assert.deepEqual(rows[2].map((v,n)=>Math.abs(v-rows[0][n])<2),Array(W).fill(true));
 assert.ok(new Set(rows[0]).size>20,'it changes along the wall');assert.ok(seen.length>100&&Math.max(...seen)<1e-3,'the colour is where the picture is: '+Math.max(...seen));
});

test('a copy past the edge of the screen shows nothing; one that is larger than the screen does, with every corner outside',()=>{
 const poses=[[1,30],[1,-30],[40,0]].map(([size,x])=>[size,0,0,0,size,0,0,0,size,x,0,0,1,1,1,1]);
 for(const [n,pose] of poses.entries()){
  const world={...ahead,geometry3d:{m:mesh([[-1,-1,0,0,0,0,1,0,1],[1,-1,0,0,0,0,1,0,1],[0,1,0,0,0,0,1,0,1]],[0,1,2])}},view=viewOf(world,W,H),raster=createRaster(),read=createMeshReader().read('m',world);
  raster.resize(context,W,H);raster.begin(0xff000000);raster.draw({...read,poses:Float32Array.from(pose),count:read.count},job(),view);
  assert.equal(raster.triangles,n===2?1:0);assert.deepEqual(rgba(raster.pixels[24*W+32]),n===2?[0,255,0]:[0,0,0]);
 }
});

test('two triangles of a square share no pixel and leave none out',()=>{
 const world={...ahead,geometry3d:{m:wall(0,[.2,.2,.2,1],2)}},{draw,raster}=scene(world,viewOf(world,W,H));
 draw('m',{blend:ADD});
 const values=new Set([...raster.pixels].map(p=>rgba(p).join()));assert.deepEqual([...values].sort(),['0,0,0','51,51,51']);
});

test('a back is only drawn when the mesh has two sides',()=>{
 const world={...ahead,geometry3d:{m:wall(0,[1,0,0,1])},geometry3d_placements:{m:{transforms:[{...at(0,0),rotation:{x:0,y:Math.PI,z:0}}]}}},view=viewOf(world,W,H);
 for(const [side,seen] of [[0,true],[1,false]]){const {draw,pixel}=scene(world,view);draw('m',{side});assert.equal(pixel(32,24)[0]>0,seen);}
 const left={...world,camera3d:{...world.camera3d,handedness:'left'},geometry3d_placements:{}},mirrored=viewOf(left,W,H),{draw,pixel}=scene(left,mirrored);
 draw('m',{side:mirrored.facing});assert.deepEqual(pixel(32,24),[255,0,0],'the front stays the front in a left-handed world');
});

test('a floor without an end meets the triangles that stand on it, also under a camera that leans',()=>{
 for(const up of [{x:0,y:1,z:0},{x:.4,y:1,z:.1}]){
  const world={camera3d:{...camera({x:1,y:3,z:6},{x:0,y:0,z:0}),up},geometry3d:{floor:mesh([[-60,0,-60],[60,0,-60],[60,0,60],[-60,0,60]].map(p=>[...p,0,0,1,1,1,1]),[0,2,1,0,3,2])}},view=viewOf(world,W,H);
  const {raster}=scene(world,view),slowly=scene(world,view);
  const checks=(x,z)=>(Math.floor(x)+Math.floor(z))%2?0xff2040ff:0xff10ff20;
  raster.plane(0,checks,view);
  let same=0,all=0;
  slowly.draw('floor',{pixel:null});
  for(let i=0;i<W*H;i++)if(slowly.raster.pixels[i]!==0xff000000>>>0&&rgba(slowly.raster.pixels[i])[0]===255){all++;if(raster.pixels[i]!==0xff000000>>>0)same++;}
  assert.ok(all>1000&&same===all,`${same} of ${all}`);
  // Something a little over the floor is in front of it, something under it is not.
  world.geometry3d.box=mesh([[-1,.1,-1],[1,.1,-1],[1,.1,1],[-1,.1,1],[-1,-.1,-1],[1,-.1,-1],[1,-.1,1],[-1,-.1,1]].map((p,i)=>[...p,0,0,i<4?1:0,0,i<4?0:1,1]),[4,6,5,4,7,6,0,2,1,0,3,2]);
  const meshes=createMeshReader();raster.draw(meshes.read('box',world),job(),view);
  assert.deepEqual(rgba(raster.pixels[24*W+32]),[255,0,0]);assert.ok(![...raster.pixels].some(p=>rgba(p).join()==='0,0,255'));
 }
});
